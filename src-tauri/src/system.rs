//! Operating-system integration: the token in the OS keychain, keeping the
//! computer awake during long runs, and the settings file (no secrets).

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const KEYCHAIN_SERVICE: &str = "app.bigma.figma-archiver";
const KEYCHAIN_ACCOUNT: &str = "figma-personal-access-token";

/// The Figma token lives only in the macOS Keychain / Windows Credential
/// Manager — never in a file.
pub mod keychain {
    use super::*;

    fn entry() -> Result<keyring::Entry, String> {
        keyring::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT).map_err(|e| e.to_string())
    }

    pub fn load() -> Option<String> {
        entry().ok()?.get_password().ok().filter(|t| !t.trim().is_empty())
    }

    pub fn store(token: &str) -> Result<(), String> {
        entry()?.set_password(token).map_err(|e| format!("Couldn't save the token in your keychain: {e}"))
    }

    pub fn delete() {
        if let Ok(e) = entry() {
            let _ = e.delete_credential();
        }
    }
}

/// Prevent idle sleep while an archive runs (the screen may still turn off).
pub struct KeepAwake {
    #[cfg(target_os = "macos")]
    child: Option<std::process::Child>,
}

impl KeepAwake {
    pub fn start() -> KeepAwake {
        #[cfg(target_os = "macos")]
        {
            let child = std::process::Command::new("/usr/bin/caffeinate")
                .args(["-i", "-m", "-s", "-w", &std::process::id().to_string()])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .ok();
            KeepAwake { child }
        }
        #[cfg(target_os = "windows")]
        {
            use windows_sys::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED};
            unsafe {
                SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
            }
            KeepAwake {}
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            KeepAwake {}
        }
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        #[cfg(target_os = "windows")]
        {
            use windows_sys::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS};
            unsafe {
                SetThreadExecutionState(ES_CONTINUOUS);
            }
        }
    }
}

/// Everything Bigma remembers between launches (no secrets in here).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    #[serde(default)]
    pub destination: Option<String>,
    #[serde(default)]
    pub sources: Vec<bigma_core::store::SourceRecord>,
    #[serde(default)]
    pub deep: bool,
    #[serde(default)]
    pub excluded: Vec<String>,
}

impl Settings {
    pub fn load(dir: &Path) -> Settings {
        std::fs::read(dir.join("settings.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) {
        let _ = bigma_core::util::atomic_write_json(&dir.join("settings.json"), self);
    }
}

pub fn default_destination() -> PathBuf {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_default();
    home.join("Documents").join("Figma Archive")
}

pub fn expand_home(p: &str) -> String {
    if let Some(rest) = p.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            return PathBuf::from(home).join(rest).to_string_lossy().into_owned();
        }
    }
    p.to_string()
}

/// Show a path the way people read it: `~/Documents/Figma Archive`.
pub fn pretty_path(p: &str) -> String {
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        if let Ok(rest) = Path::new(p).strip_prefix(&home) {
            return format!("~/{}", rest.to_string_lossy());
        }
    }
    p.to_string()
}
