#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Bigma desktop app: a thin shell around `bigma-core`. The UI calls these
//! commands; long work runs in the background and streams progress events.

mod system;

use bigma_core::archive::{Engine, EngineOptions, RunOutcome};
use bigma_core::figma::api::{self, User};
use bigma_core::figma::{ApiError, ClientEvent, FigmaClient, RateConfig, DEFAULT_API_BASE};
use bigma_core::native::ImportResult;
use bigma_core::progress::{Progress, ProgressTracker, Waiting};
use bigma_core::report::{self, Totals};
use bigma_core::scan::{self, ScanProblem, ScanProgress, ScanResult};
use bigma_core::store::{Archive, FileState, FileStatus, Issue, Severity, SourceRecord, VerificationRecord};
use bigma_core::urls::{parse_links, FigmaRef};
use bigma_core::util::now_iso;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use system::{keychain, KeepAwake, Settings};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use tokio_util::sync::CancellationToken;

// ----------------------------------------------------------------- state

#[derive(Default)]
struct Inner {
    settings: Settings,
    token: Option<String>,
    user: Option<User>,
    last_scan: Option<ScanResult>,
    scan_progress: Option<ScanProgress>,
    running: Option<&'static str>,
    cancel: Option<CancellationToken>,
    progress: Option<Arc<ProgressTracker>>,
    outcome: Option<RunOutcome>,
}

struct AppState {
    inner: Mutex<Inner>,
    config_dir: PathBuf,
}

impl AppState {
    fn with<R>(&self, f: impl FnOnce(&mut Inner) -> R) -> R {
        f(&mut self.inner.lock().unwrap())
    }
    fn save_settings(&self) {
        let s = self.with(|i| i.settings.clone());
        s.save(&self.config_dir);
    }
    fn destination(&self) -> PathBuf {
        self.with(|i| i.settings.destination.clone()).map(PathBuf::from).unwrap_or_else(system::default_destination)
    }
}

fn client_for(token: &str) -> FigmaClient {
    FigmaClient::with_options(token.to_string(), DEFAULT_API_BASE, RateConfig::default())
}

fn friendly_api_error(e: &ApiError) -> String {
    match e {
        ApiError::Unauthorized { .. } => "Figma didn't accept this token. It may have been mistyped, revoked or expired — create a new one and paste it here.".into(),
        ApiError::MissingScope { .. } => "This token is missing a permission Bigma needs. Create a new token with the permissions listed above.".into(),
        ApiError::Network { .. } | ApiError::Timeout => "Couldn't reach Figma. Check your internet connection and try again.".into(),
        ApiError::RateLimited { .. } => "Figma is asking Bigma to slow down. Wait a minute and try again.".into(),
        other => other.to_string(),
    }
}

// ------------------------------------------------------------ view models

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct SourceView {
    id: String,
    kind: &'static str,
    name: String,
    url: String,
}

fn source_view(s: &SourceRecord) -> SourceView {
    let (kind, url, fallback) = match &s.link {
        FigmaRef::Team { id, name_hint } => ("team", format!("https://www.figma.com/files/team/{id}"), name_hint.clone().unwrap_or_else(|| "Team".into())),
        FigmaRef::Folder { id, name_hint, .. } => ("folder", format!("https://www.figma.com/files/project/{id}"), name_hint.clone().unwrap_or_else(|| "Folder".into())),
        FigmaRef::File { key, name_hint, .. } => ("file", format!("https://www.figma.com/design/{key}"), name_hint.clone().unwrap_or_else(|| "File".into())),
    };
    SourceView { id: s.link.identity(), kind, name: s.name.clone().unwrap_or(fallback), url }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct TreeFile {
    key: String,
    name: String,
    last_modified: Option<String>,
    thumbnail_url: Option<String>,
    state: &'static str,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct TreeGroup {
    id: String,
    title: String,
    subtitle: String,
    files: Vec<TreeFile>,
    archived_bytes: u64,
    complete_files: usize,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ScanView {
    scanned_at: String,
    teams: usize,
    folders: usize,
    files: usize,
    branches: usize,
    new_files: usize,
    changed_files: usize,
    unchanged_files: usize,
    estimate_minutes: u64,
    problems: Vec<ScanProblem>,
    groups: Vec<TreeGroup>,
    thumbnails: Vec<String>,
}

fn scan_view(scan: &ScanResult, archived_files: Option<&[FileState]>) -> ScanView {
    let prev: HashMap<&str, (&FileStatus, &Option<String>, u64)> = archived_files
        .map(|files| files.iter().map(|s| (s.key.as_str(), (&s.status, &s.last_modified, s.total_bytes()))).collect())
        .unwrap_or_default();
    let classify = |key: &str, lm: &Option<String>| -> &'static str {
        match prev.get(key) {
            None => "new",
            Some((FileStatus::Complete, plm, _)) if *plm == lm && lm.is_some() => "unchanged",
            Some(_) => "changed",
        }
    };
    let mut groups = Vec::new();
    let mut counts = (0, 0, 0);
    let mut push_group = |id: String, title: String, subtitle: String, files: &[scan::ScanFile], groups: &mut Vec<TreeGroup>| {
        if files.is_empty() {
            return;
        }
        let archived_bytes = files.iter().filter_map(|f| prev.get(f.key.as_str()).map(|s| s.2)).sum();
        let complete_files = files.iter().filter(|f| matches!(prev.get(f.key.as_str()), Some((FileStatus::Complete, _, _)))).count();
        let files: Vec<TreeFile> = files
            .iter()
            .map(|f| {
                let state = classify(&f.key, &f.last_modified);
                match state {
                    "new" => counts.0 += 1,
                    "changed" => counts.1 += 1,
                    _ => counts.2 += 1,
                }
                TreeFile { key: f.key.clone(), name: f.name.clone(), last_modified: f.last_modified.clone(), thumbnail_url: f.thumbnail_url.clone(), state }
            })
            .collect();
        groups.push(TreeGroup { id, title, subtitle, files, archived_bytes, complete_files });
    };
    for t in &scan.teams {
        for f in &t.folders {
            push_group(f.id.clone(), f.path.join(" / "), t.name.clone(), &f.files, &mut groups);
        }
    }
    for f in &scan.other_folders {
        push_group(f.id.clone(), f.path.join(" / "), "Folder".into(), &f.files, &mut groups);
    }
    push_group("_links".into(), "Drafts & other files".into(), "Added by link".into(), &scan.loose_files, &mut groups);
    let summary = scan::summarize(scan);
    let work = counts.0 + counts.1;
    // Figma allows ~10 full downloads a minute on paid plans; a file needs ~3.
    let estimate_minutes = if work == 0 { 1 } else { ((work as f64 * 3.2) / 10.0).ceil() as u64 + 1 };
    let thumbnails = scan.files().iter().filter_map(|f| f.thumbnail_url.clone()).take(60).collect();
    ScanView {
        scanned_at: scan.scanned_at.clone(),
        teams: summary.teams,
        folders: summary.folders,
        files: summary.files,
        branches: summary.branches,
        new_files: counts.0,
        changed_files: counts.1,
        unchanged_files: counts.2,
        estimate_minutes,
        problems: scan.problems.clone(),
        groups,
        thumbnails,
    }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct FileIssues {
    key: String,
    name: String,
    path: String,
    status: FileStatus,
    url: Option<String>,
    issues: Vec<Issue>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct NativeItem {
    key: String,
    name: String,
    path: String,
    url: Option<String>,
    ext: String,
    saved: bool,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ArchiveView {
    root: String,
    pretty_root: String,
    last_successful_archive_at: Option<String>,
    verification: Option<VerificationRecord>,
    totals: Totals,
    problems: Vec<FileIssues>,
    notes: Vec<Issue>,
    native: Vec<NativeItem>,
    recent_covers: Vec<String>,
    run_interrupted: bool,
    paused_by_user: bool,
}

fn archive_view(root: &PathBuf, files: &[FileState]) -> Option<ArchiveView> {
    let archive = Archive::new(root);
    if !archive.exists() {
        return None;
    }
    let ast = archive.load_state().ok()?;
    let problems = files
        .iter()
        .filter(|f| matches!(f.status, FileStatus::Partial | FileStatus::Failed))
        .map(|f| FileIssues {
            key: f.key.clone(),
            name: f.name.clone(),
            path: f.team_name.iter().cloned().chain(f.folder_path.iter().cloned()).collect::<Vec<_>>().join(" / "),
            status: f.status,
            url: f.url.clone(),
            issues: f.issues.iter().filter(|i| i.severity >= Severity::Warning).cloned().collect(),
        })
        .collect();
    let native = files
        .iter()
        .filter(|f| f.has_document() || f.native.is_some())
        .map(|f| NativeItem {
            key: f.key.clone(),
            name: f.name.clone(),
            path: f.folder.clone(),
            url: f.url.clone(),
            ext: report::native_ext(f.editor_type.as_deref()).into(),
            saved: f.native.as_ref().map(|n| n.status == "saved").unwrap_or(false),
        })
        .collect();
    let mut covered: Vec<&bigma_core::store::FileState> = files.iter().filter(|f| f.cover.is_some()).collect();
    covered.sort_by(|a, b| b.last_modified.cmp(&a.last_modified));
    let recent_covers = covered.iter().take(24).filter_map(|f| f.cover.as_ref().map(|c| root.join(c).to_string_lossy().into_owned())).collect();
    let root_s = root.to_string_lossy().into_owned();
    Some(ArchiveView {
        pretty_root: system::pretty_path(&root_s),
        root: root_s,
        last_successful_archive_at: ast.last_successful_archive_at.clone(),
        verification: ast.verification.clone().map(|mut v| {
            v.details.truncate(30);
            v
        }),
        totals: report::totals(&files),
        problems,
        notes: ast.notes.clone(),
        native,
        recent_covers,
        run_interrupted: ast.run_in_progress.as_ref().map(|r| !r.paused_by_user).unwrap_or(false),
        paused_by_user: ast.run_in_progress.as_ref().map(|r| r.paused_by_user).unwrap_or(false),
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppSnapshot {
    version: String,
    connected: bool,
    user: Option<User>,
    destination: String,
    pretty_destination: String,
    default_destination: String,
    has_chosen_destination: bool,
    sources: Vec<SourceView>,
    deep: bool,
    excluded: Vec<String>,
    running: Option<&'static str>,
    progress: Option<Progress>,
    scan_progress: Option<ScanProgress>,
    scan: Option<ScanView>,
    archive: Option<ArchiveView>,
    outcome: Option<RunOutcome>,
}

fn snapshot(state: &AppState) -> AppSnapshot {
    let dest = state.destination();
    let a = Archive::new(&dest);
    let archived_files = a.exists().then(|| a.all_file_states());
    let archive = archived_files.as_deref().and_then(|files| archive_view(&dest, files));
    state.with(|i| AppSnapshot {
        version: bigma_core::version().into(),
        connected: i.token.is_some(),
        user: i.user.clone(),
        destination: dest.to_string_lossy().into_owned(),
        pretty_destination: system::pretty_path(&dest.to_string_lossy()),
        default_destination: system::pretty_path(&system::default_destination().to_string_lossy()),
        has_chosen_destination: i.settings.destination.is_some(),
        sources: i.settings.sources.iter().map(source_view).collect(),
        deep: i.settings.deep,
        excluded: i.settings.excluded.clone(),
        running: i.running,
        progress: i.progress.as_ref().map(|p| p.snapshot()),
        scan_progress: i.scan_progress.clone(),
        scan: i.last_scan.as_ref().map(|s| scan_view(s, archived_files.as_deref())),
        archive,
        outcome: i.outcome.clone(),
    })
}

// ---------------------------------------------------------------- commands

#[tauri::command]
fn get_state(state: State<'_, AppState>) -> AppSnapshot {
    snapshot(&state)
}

#[tauri::command]
async fn connect(token: String, state: State<'_, AppState>) -> Result<User, String> {
    let token = token.trim().to_string();
    if token.len() < 20 || token.contains(char::is_whitespace) {
        return Err("That doesn't look like a Figma token. Copy the whole token Figma shows you (it starts with “figd_”).".into());
    }
    let client = client_for(&token);
    let user = api::me(&client, &CancellationToken::new()).await.map_err(|e| friendly_api_error(&e))?;
    keychain::store(&token)?;
    state.with(|i| {
        i.token = Some(token);
        i.user = Some(user.clone());
    });
    Ok(user)
}

#[tauri::command]
fn disconnect(state: State<'_, AppState>) {
    keychain::delete();
    state.with(|i| {
        i.token = None;
        i.user = None;
    });
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LinkResult {
    input: String,
    ok: bool,
    kind: Option<&'static str>,
    name: Option<String>,
    message: String,
}

/// Parse whatever the user pasted, confirm each link with Figma, remember the good ones.
#[tauri::command]
async fn add_links(text: String, state: State<'_, AppState>) -> Result<Vec<LinkResult>, String> {
    let token = state.with(|i| i.token.clone()).ok_or("Connect Figma first.")?;
    let client = client_for(&token);
    let cancel = CancellationToken::new();
    let parsed = parse_links(&text);
    let mut out: Vec<LinkResult> = parsed
        .unrecognized
        .iter()
        .map(|u| LinkResult { input: u.input.clone(), ok: false, kind: None, name: None, message: u.reason.clone() })
        .collect();
    // A bulk Drafts import can contain hundreds of links. Checking each one
    // here would consume the same rate-limited metadata call the scan makes
    // later, before Bigma has even saved the sources. The scan validates and
    // reports each file, so keep bulk imports fast and durable.
    let defer_file_checks = parsed.refs.iter().filter(|r| matches!(r, FigmaRef::File { .. })).count() > 1;
    let known: HashSet<String> = state.with(|i| i.settings.sources.iter().map(|s| s.link.identity()).collect());
    for r in parsed.refs {
        let (kind, check) = match &r {
            FigmaRef::Team { id, .. } => ("team", {
                match api::team_folders(&client, id, &cancel).await {
                    Ok((name, folders)) => Ok((name, format!("{} folder{}", folders.len(), if folders.len() == 1 { "" } else { "s" }))),
                    Err(_) => api::team_projects(&client, id, &cancel).await.map(|(n, p)| (n, format!("{} folders", p.len()))),
                }
            }),
            FigmaRef::Folder { id, .. } => ("folder", {
                match api::folder_files(&client, id, &cancel).await {
                    Ok((name, files)) => Ok((name, format!("{} files", files.len()))),
                    Err(_) => api::project_files(&client, id, &cancel).await.map(|(n, f)| (n, format!("{} files", f.len()))),
                }
            }),
            FigmaRef::File { name_hint, .. } if defer_file_checks => ("file", Ok((name_hint.clone(), "Will check during scan".to_string()))),
            FigmaRef::File { key, .. } => ("file", api::file_meta(&client, key, &cancel).await.map(|(_, m)| (m.name, "file".to_string()))),
        };
        let input = match &r {
            FigmaRef::Team { id, .. } => format!("team {id}"),
            FigmaRef::Folder { id, .. } => format!("folder {id}"),
            FigmaRef::File { key, .. } => format!("file {key}"),
        };
        match check {
            Ok((name, detail)) => {
                let name = name.or_else(|| match &r {
                    FigmaRef::Team { name_hint, .. } | FigmaRef::Folder { name_hint, .. } | FigmaRef::File { name_hint, .. } => name_hint.clone(),
                });
                if !known.contains(&r.identity()) {
                    state.with(|i| i.settings.sources.push(SourceRecord { link: r.clone(), name: name.clone(), added_at: Some(now_iso()) }));
                }
                out.push(LinkResult { input, ok: true, kind: Some(kind), name, message: detail });
            }
            Err(ApiError::Unauthorized { .. }) => return Err("Figma didn't accept your token any more. Reconnect Figma and try again.".into()),
            Err(ApiError::MissingScope { message }) => out.push(LinkResult {
                input,
                ok: false,
                kind: Some(kind),
                name: None,
                message: format!("Your token is missing a permission ({message}). Create a token with the permissions Bigma lists."),
            }),
            Err(ApiError::NotFound { .. }) | Err(ApiError::Forbidden { .. }) => out.push(LinkResult {
                input,
                ok: false,
                kind: Some(kind),
                name: None,
                message: format!("Figma says this {kind} doesn't exist or you can't open it with this account."),
            }),
            Err(e) => out.push(LinkResult { input, ok: false, kind: Some(kind), name: None, message: friendly_api_error(&e) }),
        }
    }
    state.save_settings();
    Ok(out)
}

#[tauri::command]
fn remove_source(id: String, state: State<'_, AppState>) {
    state.with(|i| i.settings.sources.retain(|s| s.link.identity() != id));
    state.save_settings();
}

#[tauri::command]
async fn choose_destination(app: AppHandle, state: State<'_, AppState>) -> Result<Option<String>, String> {
    let start = state.destination();
    let start_dir = start.parent().map(PathBuf::from).unwrap_or_else(|| start.clone());
    let picked = tauri::async_runtime::spawn_blocking(move || app.dialog().file().set_title("Choose where to save your archive").set_directory(start_dir).blocking_pick_folder())
        .await
        .map_err(|e| e.to_string())?;
    let Some(p) = picked.and_then(|p| p.into_path().ok()) else { return Ok(None) };
    Ok(Some(p.to_string_lossy().into_owned()))
}

#[tauri::command]
fn set_destination(path: String, app: AppHandle, state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    let mut p = PathBuf::from(system::expand_home(&path));
    // Picking an existing, non-archive folder with other things in it: archive into a subfolder.
    if p.exists() && !Archive::new(&p).exists() {
        let busy = std::fs::read_dir(&p).map(|d| d.flatten().any(|e| !e.file_name().to_string_lossy().starts_with('.'))).unwrap_or(false);
        if busy && p.file_name().map(|n| n != "Figma Archive").unwrap_or(true) {
            p = p.join("Figma Archive");
        }
    }
    std::fs::create_dir_all(&p).map_err(|e| format!("Couldn't create that folder: {e}"))?;
    let _ = app.asset_protocol_scope().allow_directory(&p, true);
    state.with(|i| i.settings.destination = Some(p.to_string_lossy().into_owned()));
    // An existing archive remembers its own sources: merge them in.
    if let Ok(ast) = Archive::new(&p).load_state() {
        state.with(|i| {
            let mut known: HashSet<String> = i.settings.sources.iter().map(|s| s.link.identity()).collect();
            for s in ast.sources {
                if known.insert(s.link.identity()) {
                    i.settings.sources.push(s);
                }
            }
        });
    }
    state.save_settings();
    Ok(snapshot(&state))
}

#[tauri::command]
fn set_options(deep: Option<bool>, excluded: Option<Vec<String>>, state: State<'_, AppState>) {
    state.with(|i| {
        if let Some(d) = deep {
            i.settings.deep = d;
        }
        if let Some(e) = excluded {
            i.settings.excluded = e;
        }
    });
    state.save_settings();
}

fn sources_of(state: &AppState) -> Vec<FigmaRef> {
    state.with(|i| i.settings.sources.iter().map(|s| s.link.clone()).collect())
}

async fn do_scan(app: &AppHandle, token: &str, cancel: &CancellationToken) -> Result<ScanResult, ApiError> {
    let state = app.state::<AppState>();
    let sources = sources_of(&state);
    let client = client_for(token);
    let emit_app = app.clone();
    let sink = move |p: &ScanProgress| {
        let st = emit_app.state::<AppState>();
        st.with(|i| i.scan_progress = Some(p.clone()));
        let _ = emit_app.emit("bigma://scan-progress", p);
    };
    // Raw folder/file listings (never the token), for diagnosing missing files.
    api::set_debug_log(Some(state.config_dir.join("scan-debug.log")));
    let result = scan::scan(&client, &sources, &sink, cancel).await;
    api::set_debug_log(None);
    let result = result?;
    // Names learned during the scan make nicer source labels.
    state.with(|i| {
        for s in i.settings.sources.iter_mut() {
            if let FigmaRef::Team { id, .. } = &s.link {
                if let Some(t) = result.teams.iter().find(|t| &t.id == id) {
                    s.name = Some(t.name.clone());
                }
            }
        }
        i.last_scan = Some(result.clone());
    });
    state.save_settings();
    let _ = std::fs::create_dir_all(&state.config_dir);
    let _ = bigma_core::util::atomic_write_json(&state.config_dir.join("last-scan.json"), &result);
    Ok(result)
}

fn begin_run(state: &AppState, kind: &'static str) -> Result<(String, CancellationToken), String> {
    state.with(|i| {
        if i.running.is_some() {
            return Err("Bigma is already working. Pause it first.".to_string());
        }
        let token = i.token.clone().ok_or_else(|| "Connect Figma first.".to_string())?;
        let cancel = CancellationToken::new();
        i.running = Some(kind);
        i.cancel = Some(cancel.clone());
        i.outcome = None;
        i.scan_progress = None;
        Ok((token, cancel))
    })
}

fn end_run(app: &AppHandle) {
    let state = app.state::<AppState>();
    state.with(|i| {
        i.running = None;
        i.cancel = None;
    });
    let _ = app.emit("bigma://state", ());
}

#[tauri::command]
fn start_scan(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let (token, cancel) = begin_run(&state, "scan")?;
    tauri::async_runtime::spawn(async move {
        let r = do_scan(&app, &token, &cancel).await;
        if let Err(e) = &r {
            let outcome = match e {
                ApiError::Unauthorized { message } => RunOutcome::NeedsReconnect { message: message.clone() },
                ApiError::Cancelled => RunOutcome::Paused,
                other => RunOutcome::Failed { message: friendly_api_error(other) },
            };
            app.state::<AppState>().with(|i| i.outcome = Some(outcome));
        }
        end_run(&app);
        let _ = app.emit("bigma://scan-done", r.is_ok());
    });
    Ok(())
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ArchiveRequest {
    /// Scan first (Update Archive / resume). Otherwise reuse the last scan.
    #[serde(default)]
    rescan: bool,
    /// Only these files (Retry).
    #[serde(default)]
    only: Option<Vec<String>>,
}

#[tauri::command]
fn start_archive(request: Option<ArchiveRequest>, app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let req = request.unwrap_or_default();
    let (token, cancel) = begin_run(&state, "archive")?;
    let dest = state.destination();
    std::fs::create_dir_all(&dest).map_err(|e| format!("Couldn't create the archive folder: {e}"))?;
    let _ = app.asset_protocol_scope().allow_directory(&dest, true);

    // Remember sources inside the archive too, so it's self-describing.
    let archive = Archive::new(&dest);
    if let Ok(mut ast) = archive.load_state() {
        let sources = state.with(|i| i.settings.sources.clone());
        let mut known: HashSet<String> = ast.sources.iter().map(|s| s.link.identity()).collect();
        for s in sources {
            if known.insert(s.link.identity()) {
                ast.sources.push(s);
            }
        }
        let _ = archive.save_state(&ast);
    }

    let emit_app = app.clone();
    let tracker = ProgressTracker::new(Some(Arc::new(move |p: &Progress| {
        let _ = emit_app.emit("bigma://archive-progress", p);
    })));
    state.with(|i| i.progress = Some(tracker.clone()));

    tauri::async_runtime::spawn(async move {
        let _awake = KeepAwake::start();
        let state = app.state::<AppState>();
        let scan = if req.rescan || state.with(|i| i.last_scan.is_none()) {
            match do_scan(&app, &token, &cancel).await {
                Ok(s) => Some(s),
                Err(e) => {
                    let outcome = match e {
                        ApiError::Unauthorized { message } => RunOutcome::NeedsReconnect { message },
                        ApiError::Cancelled => RunOutcome::Paused,
                        other => RunOutcome::Failed { message: friendly_api_error(&other) },
                    };
                    state.with(|i| i.outcome = Some(outcome));
                    None
                }
            }
        } else {
            state.with(|i| i.last_scan.clone())
        };
        if let Some(scan) = scan {
            let mut client = client_for(&token);
            let t2 = tracker.clone();
            client.set_event_sink(Arc::new(move |e| {
                if let ClientEvent::RateLimited { wait_ms, .. } = e {
                    let until = bigma_core::util::now_ms() + wait_ms;
                    t2.update(|p| p.waiting = Some(Waiting { reason: "Figma asked Bigma to slow down for a moment".into(), until_ms: until }));
                }
            }));
            let (deep, excluded) = state.with(|i| (i.settings.deep, i.settings.excluded.iter().cloned().collect::<HashSet<_>>()));
            let opts = EngineOptions { deep, excluded, only: req.only.map(|o| o.into_iter().collect()), ..Default::default() };
            let engine = Engine::new(&dest, Arc::new(client), tracker.clone(), cancel.clone(), opts);
            let outcome = engine.run(&scan).await;
            state.with(|i| i.outcome = Some(outcome));
        }
        end_run(&app);
        let outcome = state.with(|i| i.outcome.clone());
        let _ = app.emit("bigma://archive-done", outcome);
    });
    Ok(())
}

#[tauri::command]
fn pause(state: State<'_, AppState>) {
    if let Some(c) = state.with(|i| i.cancel.clone()) {
        c.cancel();
    }
}

#[tauri::command]
fn retry_failed(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let dest = state.destination();
    let keys: Vec<String> = Archive::new(&dest)
        .all_file_states()
        .into_iter()
        .filter(|f| matches!(f.status, FileStatus::Partial | FileStatus::Failed))
        .map(|f| f.key)
        .collect();
    if keys.is_empty() {
        return Err("Nothing needs retrying.".into());
    }
    start_archive(Some(ArchiveRequest { rescan: true, only: Some(keys) }), app, state)
}

#[tauri::command]
fn open_archive(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let index = state.destination().join("index.html");
    app.opener().open_path(index.to_string_lossy(), None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
fn reveal_archive(sub: Option<String>, app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let dest = state.destination();
    let target = match sub {
        Some(rel) => bigma_core::util::join_rel(&dest, &rel),
        None => dest.join("index.html"),
    };
    app.opener().reveal_item_in_dir(&target).map_err(|e| e.to_string())
}

/// Only ever opens Figma's own pages (token settings, help, files).
#[tauri::command]
fn open_figma(url: String, app: AppHandle) -> Result<(), String> {
    let ok = url::Url::parse(&url)
        .ok()
        .and_then(|u| u.host_str().map(|h| (u.scheme() == "https") && (h == "figma.com" || h.ends_with(".figma.com"))))
        .unwrap_or(false);
    if !ok {
        return Err("Bigma only opens figma.com links.".into());
    }
    app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
fn import_native(paths: Vec<String>, state: State<'_, AppState>) -> Vec<ImportResult> {
    let dest = state.destination();
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    bigma_core::native::import(&Archive::new(&dest), &paths)
}

#[tauri::command]
async fn pick_native_files(app: AppHandle, state: State<'_, AppState>) -> Result<Vec<ImportResult>, String> {
    let downloads = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Downloads")).unwrap_or_default();
    let picked = tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_title("Choose the files you saved from Figma")
            .add_filter("Figma files", &bigma_core::native::NATIVE_EXTS.iter().copied().collect::<Vec<_>>())
            .set_directory(downloads)
            .blocking_pick_files()
    })
    .await
    .map_err(|e| e.to_string())?;
    let paths: Vec<PathBuf> = picked.unwrap_or_default().into_iter().filter_map(|p| p.into_path().ok()).collect();
    if paths.is_empty() {
        return Ok(vec![]);
    }
    Ok(bigma_core::native::import(&Archive::new(state.destination()), &paths))
}

// --------------------------------------------------------------- startup

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let config_dir = app.path().app_config_dir().unwrap_or_else(|_| std::env::temp_dir().join("bigma"));
            let _ = std::fs::create_dir_all(&config_dir);
            let settings = Settings::load(&config_dir);
            let last_scan: Option<ScanResult> = std::fs::read(config_dir.join("last-scan.json")).ok().and_then(|b| serde_json::from_slice(&b).ok());
            let token = keychain::load();
            let state = AppState { inner: Mutex::new(Inner { settings, token: token.clone(), last_scan, ..Default::default() }), config_dir };
            let dest = state.destination();
            if dest.exists() {
                let _ = app.asset_protocol_scope().allow_directory(&dest, true);
            }
            app.manage(state);

            // Who's connected (quietly; a dead token just shows the reconnect step).
            if let Some(token) = token {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let client = client_for(&token);
                    match api::me(&client, &CancellationToken::new()).await {
                        Ok(user) => handle.state::<AppState>().with(|i| i.user = Some(user)),
                        Err(ApiError::Unauthorized { .. }) => handle.state::<AppState>().with(|i| {
                            i.token = None;
                            i.outcome = Some(RunOutcome::NeedsReconnect { message: "Your Figma token has expired or was revoked.".into() });
                        }),
                        Err(_) => {}
                    }
                    let _ = handle.emit("bigma://state", ());
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_state,
            connect,
            disconnect,
            add_links,
            remove_source,
            choose_destination,
            set_destination,
            set_options,
            start_scan,
            start_archive,
            pause,
            retry_failed,
            open_archive,
            reveal_archive,
            open_figma,
            import_native,
            pick_native_files
        ])
        .run(tauri::generate_context!())
        .expect("error while running Bigma");
}

#[cfg(test)]
mod tests {
    use super::*;
    use bigma_core::scan::{ScanFile, ScanFolder, ScanTeam};

    #[test]
    fn folder_sizes_count_saved_bytes_without_treating_partial_files_as_complete() {
        let scan = ScanResult {
            teams: vec![ScanTeam {
                name: "Team".into(),
                folders: vec![ScanFolder {
                    id: "folder-1".into(),
                    path: vec!["Drafts".into()],
                    files: vec![ScanFile { key: "complete".into(), name: "One".into(), ..Default::default() }, ScanFile { key: "partial".into(), name: "Two".into(), ..Default::default() }, ScanFile { key: "new".into(), name: "Three".into(), ..Default::default() }],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut complete = FileState { key: "complete".into(), status: FileStatus::Complete, ..Default::default() };
        complete.record_file("document.json", 1500, "sha", "document");
        let mut partial = FileState { key: "partial".into(), status: FileStatus::Partial, ..Default::default() };
        partial.record_file("assets/image.png", 250, "sha", "image");

        let view = scan_view(&scan, Some(&[complete, partial]));
        assert_eq!(view.groups.len(), 1);
        assert_eq!(view.groups[0].archived_bytes, 1750);
        assert_eq!(view.groups[0].complete_files, 1);
        assert_eq!(view.groups[0].files.len(), 3);
    }
}
