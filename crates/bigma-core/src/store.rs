//! On-disk state of an archive.
//!
//! ```text
//! Figma Archive/
//!   index.html              ← the archive browser
//!   manifest.json           ← machine-readable index of everything (public format)
//!   README.txt
//!   _browser/               ← data + thumbnails for index.html
//!   <Team>/<Project>/<File>/…
//!   .bigma/                 ← private working state (resume, plans, inventories, logs)
//!     archive.json
//!     files/<key>/state.json, plan.json
//! ```
//!
//! Paths inside a file's state are relative to that file's folder, so a file
//! (or a whole team) can be renamed/moved without rewriting its inventory.

use crate::figma::api::{FileMeta, User};
use crate::plan::FilePlan;
use crate::urls::FigmaRef;
use crate::util::{atomic_write_json, now_iso, read_json};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

pub const STATE_DIR: &str = ".bigma";
pub const BROWSER_DIR: &str = "_browser";
pub const FORMAT_VERSION: u32 = 1;
pub const OTHER_FILES_FOLDER: &str = "Drafts & Other Files";
pub const OTHER_FOLDERS_FOLDER: &str = "Other Folders";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Default)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    #[default]
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Issue {
    pub step: String,
    pub severity: Severity,
    pub code: String,
    pub title: String,
    pub detail: String,
    pub at: String,
    #[serde(default)]
    pub retryable: bool,
}

impl Issue {
    pub fn new(step: &str, severity: Severity, code: &str, title: impl Into<String>, detail: impl Into<String>, retryable: bool) -> Self {
        Issue { step: step.into(), severity, code: code.into(), title: title.into(), detail: detail.into(), at: now_iso(), retryable }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum StepStatus {
    #[default]
    Done,
    Partial,
    Failed,
    Skipped,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct StepRecord {
    pub status: StepStatus,
    /// The Figma file version this step was completed for.
    #[serde(default)]
    pub version: Option<String>,
    pub at: String,
    #[serde(default)]
    pub note: Option<String>,
}

/// One file written into the archive, for verification.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct FileRecord {
    pub bytes: u64,
    pub sha256: String,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct RenderRecord {
    #[serde(default)]
    pub png: Option<String>,
    #[serde(default)]
    pub svg: Option<String>,
    /// Browse thumbnail, relative to the archive root.
    #[serde(default)]
    pub thumb: Option<String>,
    #[serde(default)]
    pub thumb_w: u32,
    #[serde(default)]
    pub thumb_h: u32,
    /// Why this node has no render (after retries), if so.
    #[serde(default)]
    pub failed: Option<String>,
    /// Figma rendered nothing for it (empty/invisible) — not retried.
    #[serde(default)]
    pub empty: bool,
    #[serde(default)]
    pub version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ImageRecord {
    pub path: String,
    pub ext: String,
    pub bytes: u64,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub pages: usize,
    pub screens: usize,
    pub screens_rendered: usize,
    pub svgs: usize,
    pub pdfs: usize,
    pub images: usize,
    pub components: usize,
    pub comments: usize,
    pub versions: usize,
    pub named_versions: usize,
    pub branches: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct BranchRecord {
    pub key: String,
    pub name: String,
    /// Relative to the file folder.
    pub folder: String,
    #[serde(default)]
    pub last_modified: Option<String>,
    #[serde(default)]
    pub archived_version: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub cover: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct NativeRecord {
    /// "missing" or "saved"
    pub status: String,
    pub ext: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub saved_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct DocInfo {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub last_modified: Option<String>,
    #[serde(default)]
    pub editor_type: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub link_access: Option<String>,
    #[serde(default)]
    pub main_file_key: Option<String>,
    #[serde(default)]
    pub schema_version: Option<u32>,
    #[serde(default)]
    pub thumbnail_url: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum FileStatus {
    #[default]
    Pending,
    Complete,
    Partial,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct FileState {
    pub key: String,
    pub name: String,
    /// Folder relative to the archive root, with forward slashes.
    pub folder: String,
    #[serde(default)]
    pub team_id: Option<String>,
    #[serde(default)]
    pub team_name: Option<String>,
    #[serde(default)]
    pub folder_id: Option<String>,
    /// Figma folder names from the team's top level down to this file's folder.
    #[serde(default)]
    pub folder_path: Vec<String>,
    #[serde(default)]
    pub editor_type: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub thumbnail_url: Option<String>,
    /// last_modified reported by Figma when this archive was taken.
    #[serde(default)]
    pub last_modified: Option<String>,
    /// Figma version id of the archived document.
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub meta: Option<FileMeta>,
    /// The raw GET /v1/files/:key/meta response, kept verbatim.
    #[serde(default)]
    pub meta_raw: Option<serde_json::Value>,
    /// Top-level facts from the archived document.
    #[serde(default)]
    pub doc: Option<DocInfo>,
    #[serde(default)]
    pub status: FileStatus,
    #[serde(default)]
    pub steps: BTreeMap<String, StepRecord>,
    /// Inventory: path relative to the file folder → record.
    #[serde(default)]
    pub files: BTreeMap<String, FileRecord>,
    #[serde(default)]
    pub renders: BTreeMap<String, RenderRecord>,
    #[serde(default)]
    pub images: BTreeMap<String, ImageRecord>,
    #[serde(default)]
    pub branches: Vec<BranchRecord>,
    #[serde(default)]
    pub issues: Vec<Issue>,
    #[serde(default)]
    pub counts: Counts,
    #[serde(default)]
    pub doc_mode: Option<String>,
    #[serde(default)]
    pub first_archived_at: Option<String>,
    #[serde(default)]
    pub archived_at: Option<String>,
    #[serde(default)]
    pub removed_from_figma: bool,
    #[serde(default)]
    pub native: Option<NativeRecord>,
    /// Cover thumbnail for the browser, relative to the archive root.
    #[serde(default)]
    pub cover: Option<String>,
}

impl FileState {
    pub fn step_done_for(&self, step: &str, version: Option<&str>) -> bool {
        match self.steps.get(step) {
            Some(r) => r.status == StepStatus::Done && (version.is_none() || r.version.as_deref() == version),
            None => false,
        }
    }

    pub fn set_step(&mut self, step: &str, status: StepStatus, version: Option<&str>, note: Option<String>) {
        self.steps.insert(step.to_string(), StepRecord { status, version: version.map(str::to_string), at: now_iso(), note });
    }

    pub fn clear_issues_for(&mut self, step: &str) {
        self.issues.retain(|i| i.step != step);
    }

    pub fn add_issue(&mut self, issue: Issue) {
        // Keep one issue per (step, code): the newest explanation wins.
        self.issues.retain(|i| !(i.step == issue.step && i.code == issue.code));
        self.issues.push(issue);
    }

    pub fn record_file(&mut self, rel: &str, bytes: u64, sha256: &str, kind: &str) {
        self.files.insert(rel.to_string(), FileRecord { bytes, sha256: sha256.to_string(), kind: kind.to_string() });
    }

    pub fn forget_file(&mut self, rel: &str) {
        self.files.remove(rel);
    }

    pub fn total_bytes(&self) -> u64 {
        self.files.values().map(|f| f.bytes).sum()
    }

    pub fn worst_severity(&self) -> Option<Severity> {
        self.issues.iter().map(|i| i.severity).max()
    }

    pub fn has_document(&self) -> bool {
        self.files.contains_key("document.json") || self.files.keys().any(|k| k.starts_with("document-pages/"))
    }

    /// Complete: design data saved and nothing went wrong. Partial: some of it
    /// saved (even if only comments, versions or images). Failed: nothing.
    pub fn compute_status(&self) -> FileStatus {
        if !self.has_document() {
            let saved_something = self.files.keys().any(|k| k.starts_with("comments/") || k.starts_with("versions/") || k.starts_with("assets/"));
            return if saved_something { FileStatus::Partial } else { FileStatus::Failed };
        }
        if self.issues.iter().any(|i| i.severity >= Severity::Warning) {
            FileStatus::Partial
        } else {
            FileStatus::Complete
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct TeamRecord {
    pub id: String,
    pub name: String,
    pub folder: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct FolderRecord {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub team_id: Option<String>,
    #[serde(default)]
    pub parent_id: Option<String>,
    /// Figma folder names from the team's top level down to this folder.
    #[serde(default)]
    pub path: Vec<String>,
    /// Folder on disk, relative to the archive root.
    pub folder: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SourceRecord {
    pub link: FigmaRef,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub added_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct VerificationRecord {
    /// "verified" or "problems"
    pub status: String,
    pub at: String,
    pub files_checked: usize,
    pub items_checked: usize,
    pub problems: usize,
    #[serde(default)]
    pub details: Vec<VerificationProblem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct VerificationProblem {
    pub file_key: String,
    pub file_name: String,
    pub path: String,
    pub problem: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct RunRecord {
    pub started_at: String,
    #[serde(default)]
    pub finished_at: Option<String>,
    pub outcome: String,
    #[serde(default)]
    pub files_total: usize,
    #[serde(default)]
    pub files_complete: usize,
    #[serde(default)]
    pub files_partial: usize,
    #[serde(default)]
    pub files_failed: usize,
    #[serde(default)]
    pub files_unchanged: usize,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct RunInProgress {
    pub started_at: String,
    #[serde(default)]
    pub deep: bool,
    #[serde(default)]
    pub paused_by_user: bool,
    #[serde(default)]
    pub excluded: Vec<String>,
}

/// `.bigma/archive.json` — everything about the archive that isn't per-file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveState {
    pub format_version: u32,
    pub created_at: String,
    #[serde(default)]
    pub account: Option<User>,
    #[serde(default)]
    pub sources: Vec<SourceRecord>,
    #[serde(default)]
    pub teams: BTreeMap<String, TeamRecord>,
    #[serde(default)]
    pub folders: BTreeMap<String, FolderRecord>,
    #[serde(default)]
    pub last_scan_at: Option<String>,
    #[serde(default)]
    pub last_run: Option<RunRecord>,
    #[serde(default)]
    pub last_successful_archive_at: Option<String>,
    #[serde(default)]
    pub verification: Option<VerificationRecord>,
    #[serde(default)]
    pub run_in_progress: Option<RunInProgress>,
    /// Keys the user chose not to archive (advanced selection).
    #[serde(default)]
    pub excluded: Vec<String>,
    #[serde(default)]
    pub deep_archive: bool,
    /// Account-wide notes, e.g. "token lacks the comments permission".
    #[serde(default)]
    pub notes: Vec<Issue>,
}

/// Handle to an archive folder.
#[derive(Debug, Clone)]
pub struct Archive {
    pub root: PathBuf,
}

impl Archive {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Archive { root: root.into() }
    }

    pub fn state_dir(&self) -> PathBuf {
        self.root.join(STATE_DIR)
    }
    pub fn browser_dir(&self) -> PathBuf {
        self.root.join(BROWSER_DIR)
    }
    pub fn file_state_dir(&self, key: &str) -> PathBuf {
        self.state_dir().join("files").join(safe_key(key))
    }
    pub fn tmp_dir(&self) -> PathBuf {
        self.state_dir().join("tmp")
    }
    pub fn file_tmp_dir(&self, key: &str) -> PathBuf {
        self.tmp_dir().join(safe_key(key))
    }
    pub fn thumbs_rel(&self, key: &str) -> String {
        format!("{BROWSER_DIR}/thumbs/{}", safe_key(key))
    }

    pub fn exists(&self) -> bool {
        self.state_dir().join("archive.json").exists()
    }

    pub fn load_state(&self) -> io::Result<ArchiveState> {
        let p = self.state_dir().join("archive.json");
        if p.exists() {
            read_json(&p)
        } else {
            Ok(ArchiveState { format_version: FORMAT_VERSION, created_at: now_iso(), ..Default::default() })
        }
    }

    pub fn save_state(&self, st: &ArchiveState) -> io::Result<()> {
        atomic_write_json(&self.state_dir().join("archive.json"), st)
    }

    pub fn load_file_state(&self, key: &str) -> Option<FileState> {
        read_json(&self.file_state_dir(key).join("state.json")).ok()
    }

    pub fn save_file_state(&self, st: &FileState) -> io::Result<()> {
        atomic_write_json(&self.file_state_dir(&st.key).join("state.json"), st)
    }

    pub fn load_plan(&self, key: &str) -> Option<FilePlan> {
        read_json(&self.file_state_dir(key).join("plan.json")).ok()
    }

    pub fn save_plan(&self, key: &str, plan: &FilePlan) -> io::Result<()> {
        atomic_write_json(&self.file_state_dir(key).join("plan.json"), plan)
    }

    /// Every file state in the archive.
    pub fn all_file_states(&self) -> Vec<FileState> {
        let dir = self.state_dir().join("files");
        let mut out = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for e in entries.flatten() {
                if let Ok(st) = read_json::<FileState>(&e.path().join("state.json")) {
                    out.push(st);
                }
            }
        }
        out.sort_by(|a, b| a.folder.cmp(&b.folder));
        out
    }

    pub fn file_dir(&self, st: &FileState) -> PathBuf {
        crate::util::join_rel(&self.root, &st.folder)
    }
}

/// File keys are alphanumeric, but never trust input when building paths.
pub fn safe_key(key: &str) -> String {
    key.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect()
}

/// Node ids like `1:23` or `I5:6;7:8` as safe file names.
pub fn safe_node_id(id: &str) -> String {
    id.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// A simple lock so two Bigma processes never write the same archive at once.
/// The holder refreshes it; a lock not refreshed for 3 minutes is stale.
pub struct ArchiveLock {
    path: PathBuf,
}

impl ArchiveLock {
    pub fn acquire(archive: &Archive) -> io::Result<ArchiveLock> {
        let path = archive.state_dir().join("lock");
        std::fs::create_dir_all(archive.state_dir())?;
        if let Ok(meta) = std::fs::metadata(&path) {
            let fresh = meta.modified().ok().and_then(|m| m.elapsed().ok()).map(|age| age.as_secs() < 180).unwrap_or(false);
            if fresh {
                return Err(io::Error::new(io::ErrorKind::WouldBlock, "Another Bigma window is already archiving into this folder."));
            }
        }
        std::fs::write(&path, format!("{}\n{}\n", std::process::id(), now_iso()))?;
        Ok(ArchiveLock { path })
    }

    pub fn refresh(&self) {
        let _ = std::fs::write(&self.path, format!("{}\n{}\n", std::process::id(), now_iso()));
    }
}

impl Drop for ArchiveLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

pub fn path_in(root: &Path, folder: &str, rel: &str) -> PathBuf {
    crate::util::join_rel(&crate::util::join_rel(root, folder), rel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let a = Archive::new(dir.path());
        assert!(!a.exists());
        let mut st = a.load_state().unwrap();
        st.teams.insert("1".into(), TeamRecord { id: "1".into(), name: "Acme".into(), folder: "Acme".into() });
        a.save_state(&st).unwrap();
        assert!(a.exists());
        assert_eq!(a.load_state().unwrap(), st);

        let mut fs = FileState { key: "abc".into(), name: "Main".into(), folder: "Acme/Product/Main".into(), ..Default::default() };
        fs.set_step("document", StepStatus::Done, Some("v1"), None);
        fs.record_file("document.json", 10, "ff", "document");
        fs.add_issue(Issue::new("renders", Severity::Warning, "render_failed", "a", "b", true));
        fs.add_issue(Issue::new("renders", Severity::Warning, "render_failed", "c", "d", true));
        assert_eq!(fs.issues.len(), 1);
        a.save_file_state(&fs).unwrap();
        let back = a.load_file_state("abc").unwrap();
        assert!(back.step_done_for("document", Some("v1")));
        assert!(!back.step_done_for("document", Some("v2")));
        assert_eq!(a.all_file_states().len(), 1);
    }

    #[test]
    fn lock_is_exclusive() {
        let dir = tempfile::tempdir().unwrap();
        let a = Archive::new(dir.path());
        let l = ArchiveLock::acquire(&a).unwrap();
        assert!(ArchiveLock::acquire(&a).is_err());
        drop(l);
        assert!(ArchiveLock::acquire(&a).is_ok());
    }

    #[test]
    fn safe_ids() {
        assert_eq!(safe_node_id("I5:6;7:8"), "I5-6-7-8");
        assert_eq!(safe_key("../x"), "___x");
    }
}
