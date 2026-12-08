//! The archive engine: turns a scan into a complete, verified local archive.
//!
//! Every file goes through the same idempotent steps, each recorded in the
//! file's state with the Figma version it was done for:
//!
//! meta → document → structure → images → renders → previews → versions →
//! comments → branches → extras → finalize
//!
//! A step that already ran for the current version is skipped, so an
//! interrupted run resumes exactly where it stopped, and "Update Archive" only
//! downloads what changed. One file failing never stops the others; only a
//! rejected token, a full disk or the user pressing Pause stops a run.

use crate::figma::api::{self, RenderFormat};
use crate::figma::{ApiError, FigmaClient, Saved, Tier};
use crate::imaging;
use crate::layout;
use crate::model::{self, BranchInfo, FileDoc, Node};
use crate::naming::{sanitize, UniqueNamer};
use crate::plan::{self, FilePlan};
use crate::progress::{CurrentFile, ProgressTracker, RecentFile, Waiting};
use crate::report;
use crate::scan::{ScanFile, ScanResult};
use crate::store::*;
use crate::util::{self, join_rel, now_iso, now_ms, sniff_ext};
use crate::{urls, verify, viewer};
use futures_util::future::join_all;
use futures_util::stream::{self, StreamExt};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

pub const GENERATOR: &str = concat!("Bigma ", env!("CARGO_PKG_VERSION"));

const PNG_BATCH_IDS: usize = 40;
const PNG_BATCH_PIXELS: f64 = 120_000_000.0;
const SVG_BATCH_IDS: usize = 80;
const LOOSE_BATCH_IDS: usize = 100;
const MAX_NAMED_SNAPSHOTS: usize = 40;
const MAX_VERSION_THUMBS: usize = 60;

#[derive(Debug, Clone)]
pub struct EngineOptions {
    /// Also download full design data for named versions (costs Tier-1 calls).
    pub deep: bool,
    pub file_concurrency: usize,
    pub download_concurrency: usize,
    /// Files the user chose not to archive.
    pub excluded: HashSet<String>,
    /// When set, only these files are processed ("Retry failed items").
    pub only: Option<HashSet<String>>,
}

impl Default for EngineOptions {
    fn default() -> Self {
        EngineOptions { deep: false, file_concurrency: 3, download_concurrency: 6, excluded: HashSet::new(), only: None }
    }
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RunSummary {
    pub files_found: usize,
    pub complete: usize,
    pub partial: usize,
    pub failed: usize,
    pub unchanged: usize,
    pub removed: usize,
    pub verified: bool,
    pub verification: Option<VerificationRecord>,
    pub bytes: u64,
    pub screens: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RunOutcome {
    Finished { summary: RunSummary },
    Paused,
    NeedsReconnect { message: String },
    DiskFull { message: String },
    Failed { message: String },
}

#[derive(Clone)]
struct RenderItem {
    id: String,
    base: PathBuf,
    rel_stem: String,
    format: RenderFormat,
    scale: f64,
    pixels: f64,
    kind: RenderKind,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RenderKind {
    ScreenPng,
    ScreenSvg,
    ComponentSvg,
    Loose,
}

enum RenderResult {
    Saved { rel: String, saved: Saved },
    Empty,
    Failed(String),
    Fatal(ApiError),
}

struct Job {
    sf: ScanFile,
    st: FileState,
    dir: PathBuf,
    plan: Option<FilePlan>,
    branches: Vec<BranchInfo>,
    /// Figma version this run archives (from metadata or the document).
    version: Option<String>,
    /// The latest document for `version` is on disk.
    doc_fresh: bool,
    inaccessible: bool,
    unchanged: bool,
    rate_capped: bool,
}

fn disk(e: std::io::Error) -> ApiError {
    ApiError::Disk { disk_full: util::is_disk_full(&e), message: e.to_string() }
}

fn scale_key(s: f64) -> i64 {
    (s * 1000.0).round() as i64
}

/// Plain-language explanation of a failed render.
fn render_failure_text(e: &ApiError) -> String {
    match e {
        ApiError::Http { status: 500, .. } | ApiError::Timeout => "Figma timed out drawing this screen (it's very large or complex).".into(),
        ApiError::Http { status: 400, message } => format!("Figma couldn't draw this screen ({message})."),
        ApiError::Network { .. } => "The download kept failing because of network problems.".into(),
        other => other.to_string(),
    }
}

pub struct Engine {
    archive: Archive,
    client: Arc<FigmaClient>,
    progress: Arc<ProgressTracker>,
    user_cancel: CancellationToken,
    cancel: CancellationToken,
    opts: EngineOptions,
    downloads: Semaphore,
    fatal: Mutex<Option<ApiError>>,
    /// Plans/seats whose Tier-1 allowance ran out: key → explanation.
    capped: Mutex<HashMap<String, Issue>>,
    /// Optional features turned off for this run (missing scope, plan limits).
    disabled: Mutex<HashMap<String, Issue>>,
    token_checked_ms: Mutex<u64>,
}

impl Engine {
    pub fn new(root: impl Into<PathBuf>, client: Arc<FigmaClient>, progress: Arc<ProgressTracker>, user_cancel: CancellationToken, opts: EngineOptions) -> Arc<Engine> {
        let cancel = user_cancel.child_token();
        let n = opts.download_concurrency.max(1);
        Arc::new(Engine {
            archive: Archive::new(root),
            client,
            progress,
            user_cancel,
            cancel,
            opts,
            downloads: Semaphore::new(n),
            fatal: Mutex::new(None),
            capped: Mutex::new(HashMap::new()),
            disabled: Mutex::new(HashMap::new()),
            token_checked_ms: Mutex::new(0),
        })
    }

    pub fn archive(&self) -> &Archive {
        &self.archive
    }

    fn set_fatal(&self, e: ApiError) {
        let mut g = self.fatal.lock().unwrap();
        if g.is_none() && !matches!(e, ApiError::Cancelled) {
            *g = Some(e);
        }
        self.cancel.cancel();
    }

    fn outcome_for_stop(&self) -> Option<RunOutcome> {
        if let Some(e) = self.fatal.lock().unwrap().clone() {
            return Some(match e {
                ApiError::Unauthorized { message } => RunOutcome::NeedsReconnect { message },
                ApiError::Disk { message, disk_full: true } => RunOutcome::DiskFull { message },
                other => RunOutcome::Failed { message: other.to_string() },
            });
        }
        if self.user_cancel.is_cancelled() {
            return Some(RunOutcome::Paused);
        }
        None
    }

    // ---------------------------------------------------------------- run

    pub async fn run(self: &Arc<Self>, scan: &ScanResult) -> RunOutcome {
        let lock = match ArchiveLock::acquire(&self.archive) {
            Ok(l) => l,
            Err(e) => return RunOutcome::Failed { message: e.to_string() },
        };
        let lock = Arc::new(lock);
        let stop_lock = CancellationToken::new();
        {
            let lock = lock.clone();
            let stop = stop_lock.clone();
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(30)) => lock.refresh(),
                        _ = stop.cancelled() => break,
                    }
                }
            });
        }
        let ticker_stop = CancellationToken::new();
        let ticker = self.progress.spawn_ticker(ticker_stop.clone());
        let outcome = self.run_inner(scan).await;
        stop_lock.cancel();
        ticker_stop.cancel();
        let _ = ticker.await;
        drop(lock);
        outcome
    }

    async fn run_inner(self: &Arc<Self>, scan: &ScanResult) -> RunOutcome {
        let root = self.archive.root.clone();
        if let Err(e) = std::fs::create_dir_all(&root) {
            return RunOutcome::Failed { message: format!("Couldn't create the archive folder: {e}") };
        }
        let mut ast = match self.archive.load_state() {
            Ok(s) => s,
            Err(e) => return RunOutcome::Failed { message: format!("Couldn't read the archive's state: {e}") },
        };
        let started = now_iso();
        ast.account = scan.user.clone().or(ast.account.take());
        ast.last_scan_at = Some(scan.scanned_at.clone());
        ast.deep_archive = self.opts.deep;
        ast.run_in_progress = Some(RunInProgress { started_at: started.clone(), deep: self.opts.deep, paused_by_user: false, excluded: self.opts.excluded.iter().cloned().collect() });
        let _ = self.archive.save_state(&ast);

        self.progress.update(|p| {
            p.phase = "preparing".into();
            p.message = Some("Getting ready…".into());
        });
        {
            let root = root.clone();
            let _ = tokio::task::spawn_blocking(move || util::clean_temp_files(&root)).await;
        }
        let _ = std::fs::remove_dir_all(self.archive.tmp_dir());

        // Where everything goes, following renames and moves in Figma.
        let prev_files = self.archive.all_file_states();
        let prev_by_key: HashMap<String, FileState> = prev_files.iter().map(|f| (f.key.clone(), f.clone())).collect();
        let layout = layout::compute(scan, &ast, &prev_files);
        for (id, t) in &layout.teams {
            ast.teams.insert(id.clone(), t.clone());
        }
        for (id, f) in &layout.folders {
            ast.folders.insert(id.clone(), f.clone());
        }

        let scan_files = scan.files();
        let scanned: HashSet<String> = scan_files.iter().map(|f| f.key.clone()).collect();

        // Files that were archived before but aren't discoverable any more.
        let listed = scan.listed_folders();
        let listed_teams = scan.listed_teams();
        for mut st in prev_files.iter().filter(|s| !scanned.contains(&s.key)).cloned() {
            let gone = st.folder_id.as_ref().map(|f| listed.contains(f)).unwrap_or(false)
                || st.team_id.as_ref().map(|t| listed_teams.contains(t)).unwrap_or(false);
            if gone && !st.removed_from_figma {
                st.removed_from_figma = true;
                let _ = self.archive.save_file_state(&st);
            }
        }

        // Move folders whose names or locations changed, in a few passes so
        // chains of renames resolve; anything blocked stays where it is.
        let mut folders: HashMap<String, String> = HashMap::new();
        let mut moves: Vec<(String, String, String)> = Vec::new();
        for f in &scan_files {
            let target = layout.files.get(&f.key).cloned().unwrap_or_else(|| format!("{OTHER_FILES_FOLDER}/{}", sanitize(&f.name)));
            match prev_by_key.get(&f.key) {
                Some(prev) if prev.folder != target && !prev.folder.is_empty() => moves.push((f.key.clone(), prev.folder.clone(), target)),
                _ => {
                    folders.insert(f.key.clone(), target);
                }
            }
        }
        for _pass in 0..3 {
            let mut blocked = Vec::new();
            for (key, from, to) in moves.drain(..) {
                match layout::move_file_folder(&root, &from, &to) {
                    Ok(now) => {
                        folders.insert(key, now);
                    }
                    Err(_) => blocked.push((key, from, to)),
                }
            }
            if blocked.is_empty() {
                break;
            }
            moves = blocked;
        }
        for (key, from, _) in moves {
            folders.insert(key, from);
        }
        // Never let two files share a folder.
        let mut used: HashSet<String> = HashSet::new();
        for st in prev_files.iter().filter(|s| !scanned.contains(&s.key)) {
            used.insert(st.folder.to_lowercase());
        }
        let mut keys: Vec<&String> = folders.keys().collect();
        keys.sort_by_key(|k| (!prev_by_key.contains_key(*k), (*k).clone()));
        let mut final_folders: HashMap<String, String> = HashMap::new();
        for k in keys {
            let mut f = folders[k].clone();
            let mut n = 2;
            while used.contains(&f.to_lowercase()) {
                f = format!("{} ({n})", folders[k]);
                n += 1;
            }
            used.insert(f.to_lowercase());
            final_folders.insert(k.clone(), f);
        }

        // The work list.
        let mut jobs: Vec<(ScanFile, String)> = scan_files
            .into_iter()
            .filter(|f| !self.opts.excluded.contains(&f.key))
            .filter(|f| self.opts.only.as_ref().map(|o| o.contains(&f.key)).unwrap_or(true))
            .map(|f| {
                let folder = final_folders.get(&f.key).cloned().unwrap_or_default();
                (f, folder)
            })
            .collect();
        // Files needing work first (new/changed), quick unchanged ones after.
        jobs.sort_by_key(|(f, _)| {
            let prev = prev_by_key.get(&f.key);
            let unchanged = prev.map(|p| p.status == FileStatus::Complete && p.last_modified == f.last_modified && f.last_modified.is_some()).unwrap_or(false);
            unchanged
        });
        let total = jobs.len();
        self.progress.update(|p| {
            p.phase = "archiving".into();
            p.message = None;
            p.files_total = total;
            for (f, _) in &jobs {
                let prev = prev_by_key.get(&f.key);
                let unchanged = prev.map(|p| p.status == FileStatus::Complete && p.last_modified == f.last_modified && f.last_modified.is_some()).unwrap_or(false);
                p.work.insert(f.key.clone(), (if unchanged { 0.05 } else { 1.0 }, 0.0));
            }
        });
        let _ = self.archive.save_state(&ast);

        let concurrency = self.opts.file_concurrency.max(1);
        let me = self.clone();
        let results: Vec<Result<FileState, ApiError>> = stream::iter(jobs.into_iter().map(|(sf, folder)| {
            let me = me.clone();
            async move {
                if me.cancel.is_cancelled() {
                    return Err(ApiError::Cancelled);
                }
                let key = sf.key.clone();
                let r = me.process_file(sf, folder).await;
                if let Err(e) = &r {
                    if e.is_run_fatal() {
                        me.set_fatal(e.clone());
                    }
                    me.progress.update(|p| p.current.retain(|c| c.key != key));
                }
                r
            }
        }))
        .buffer_unordered(concurrency)
        .collect()
        .await;
        drop(results);

        // Outputs, verification, and outputs again (with the verification result).
        self.progress.update(|p| {
            p.phase = "finishing".into();
            p.current.clear();
            p.waiting = None;
            p.message = Some("Writing the archive browser…".into());
        });
        let stop = self.outcome_for_stop();
        let mut notes: Vec<Issue> = self.disabled.lock().unwrap().values().cloned().collect();
        notes.extend(self.capped.lock().unwrap().values().cloned());
        ast.notes = notes;

        if let Err(e) = self.write_outputs(&ast) {
            if stop.is_none() {
                return RunOutcome::Failed { message: format!("Couldn't write the archive index: {e}") };
            }
        }

        let finished = now_iso();
        if let Some(outcome) = stop {
            ast.run_in_progress.as_mut().map(|r| r.paused_by_user = matches!(outcome, RunOutcome::Paused));
            ast.last_run = Some(RunRecord { started_at: started, finished_at: Some(finished), outcome: outcome_name(&outcome).into(), ..Default::default() });
            let _ = self.archive.save_state(&ast);
            return outcome;
        }

        self.progress.update(|p| {
            p.phase = "verifying".into();
            p.message = Some("Verifying every file…".into());
        });
        let archive = self.archive.clone();
        let progress = self.progress.clone();
        let vcancel = self.cancel.clone();
        let verification = tokio::task::spawn_blocking(move || verify::verify_archive(&archive, Some(&progress), &vcancel)).await.ok();
        if let Some(v) = verification.clone() {
            ast.verification = Some(v);
        }
        if let Some(outcome) = self.outcome_for_stop() {
            let _ = self.archive.save_state(&ast);
            return outcome;
        }

        let files = self.archive.all_file_states();
        let t = report::totals(&files);
        let unchanged = self.progress.snapshot().files_unchanged;
        ast.last_run = Some(RunRecord {
            started_at: started,
            finished_at: Some(now_iso()),
            outcome: "finished".into(),
            files_total: total,
            files_complete: t.complete,
            files_partial: t.partial,
            files_failed: t.failed,
            files_unchanged: unchanged,
            message: None,
        });
        ast.last_successful_archive_at = Some(now_iso());
        ast.run_in_progress = None;
        let _ = self.archive.save_state(&ast);
        let _ = self.write_outputs(&ast);

        let verified = ast.verification.as_ref().map(|v| v.status == "verified").unwrap_or(false);
        self.progress.update(|p| {
            p.phase = "done".into();
            p.message = None;
            p.percent = 100.0;
            p.eta_secs = None;
        });
        RunOutcome::Finished {
            summary: RunSummary {
                files_found: t.files,
                complete: t.complete,
                partial: t.partial,
                failed: t.failed,
                unchanged,
                removed: t.removed,
                verified,
                verification: ast.verification.clone(),
                bytes: t.bytes,
                screens: t.screens,
            },
        }
    }

    /// manifest.json, README.txt and the archive browser.
    pub fn write_outputs(&self, ast: &ArchiveState) -> std::io::Result<()> {
        let files = self.archive.all_file_states();
        let root = &self.archive.root;
        util::atomic_write_json(&root.join("manifest.json"), &report::manifest(ast, &files, GENERATOR))?;
        util::atomic_write(&root.join("README.txt"), report::root_readme(ast, &files).as_bytes())?;
        viewer::write(&self.archive, ast, &files)?;
        Ok(())
    }

    // ------------------------------------------------------------ helpers

    fn plan_key(sf: &ScanFile) -> String {
        match &sf.team_id {
            Some(t) => format!("team:{t}"),
            None => format!("file:{}", sf.key),
        }
    }

    fn tier1_blocked(&self, sf: &ScanFile) -> Option<Issue> {
        let g = self.capped.lock().unwrap();
        g.get("seat").or_else(|| g.get(&Self::plan_key(sf))).cloned()
    }

    fn note_rate_limit(&self, sf: &ScanFile, e: &ApiError) -> Issue {
        let ApiError::RateLimited { wait_secs, monthly, plan_tier, limit_type, .. } = e else {
            return Issue::new("document", Severity::Warning, "rate_limited", "Figma asked Bigma to slow down", e.to_string(), true);
        };
        let (key, issue) = if limit_type.as_deref() == Some("low") {
            (
                "seat".to_string(),
                Issue::new(
                    "document",
                    Severity::Warning,
                    "seat_limit",
                    "Figma limits your seat to a few design downloads a month",
                    "Your account has a View or Collab seat, which Figma allows only a handful of full-file downloads per month. Metadata, comments, versions and images were still saved. Ask an admin for a Full or Dev seat while you archive, then choose Retry.",
                    true,
                ),
            )
        } else if *monthly || plan_tier.as_deref() == Some("starter") {
            (
                Self::plan_key(sf),
                Issue::new(
                    "document",
                    Severity::Warning,
                    "starter_limit",
                    "This file is in a free (Starter) team",
                    "Figma allows only a few full-file downloads per month from free teams. Metadata, comments, versions and images were still saved. Move these files into a paid team (or upgrade temporarily), then choose Retry.",
                    true,
                ),
            )
        } else {
            (
                Self::plan_key(sf),
                Issue::new(
                    "document",
                    Severity::Warning,
                    "rate_limited",
                    "Figma asked Bigma to pause",
                    format!("Figma's rate limit asked to wait about {} minutes. Choose Retry later to finish this file.", (wait_secs / 60).max(1)),
                    true,
                ),
            )
        };
        self.capped.lock().unwrap().entry(key).or_insert(issue.clone());
        issue
    }

    fn disable(&self, feature: &str, issue: Issue) {
        self.disabled.lock().unwrap().entry(feature.to_string()).or_insert(issue);
    }

    fn disabled_issue(&self, feature: &str) -> Option<Issue> {
        self.disabled.lock().unwrap().get(feature).cloned()
    }

    /// 403/404 on a file can mean the token died. Ask /v1/me (cheap) to tell.
    async fn check_token(&self) -> Result<(), ApiError> {
        {
            let last = *self.token_checked_ms.lock().unwrap();
            if now_ms().saturating_sub(last) < 60_000 {
                return Ok(());
            }
        }
        match api::me(&self.client, &self.cancel).await {
            Ok(_) => {
                *self.token_checked_ms.lock().unwrap() = now_ms();
                Ok(())
            }
            Err(e) if e.is_run_fatal() => Err(e),
            Err(ApiError::Forbidden { message }) | Err(ApiError::NotFound { message }) => Err(ApiError::Unauthorized { message }),
            Err(_) => Ok(()),
        }
    }

    fn step_label(&self, job: &Job, label: &str, fraction: f64) {
        self.progress.set_step(&job.sf.key, label, fraction);
    }

    fn save(&self, st: &FileState) -> Result<(), ApiError> {
        self.archive.save_file_state(st).map_err(disk)
    }

    fn write_file(&self, job: &mut Job, rel: &str, bytes: &[u8], kind: &str) -> Result<(), ApiError> {
        let path = join_rel(&job.dir, rel);
        util::atomic_write(&path, bytes).map_err(disk)?;
        job.st.record_file(rel, bytes.len() as u64, &util::sha256_bytes(bytes), kind);
        let n = bytes.len() as u64;
        self.progress.update(|p| p.bytes_written += n);
        Ok(())
    }

    /// Download a pre-signed URL into `base/rel_stem.<ext>`; ext is sniffed
    /// from the content unless forced.
    async fn download_to(&self, url: &str, base: &Path, rel_stem: &str, ext: Option<&str>) -> Result<(String, Saved), ApiError> {
        let _permit = self.downloads.acquire().await.map_err(|_| ApiError::Cancelled)?;
        let probe = join_rel(base, &format!("{rel_stem}.part"));
        let tmp = util::temp_sibling(&probe);
        let saved = self.client.download(url, &tmp, &self.cancel).await?;
        let sniffed = sniff_ext(&saved.head);
        let ext = match ext {
            Some(forced) => {
                let ok = match forced {
                    "png" => sniffed == Some("png"),
                    "svg" => sniffed == Some("svg"),
                    _ => true,
                };
                if !ok {
                    let _ = tokio::fs::remove_file(&tmp).await;
                    return Err(ApiError::Http { status: 200, message: format!("Figma sent something that isn't a .{forced} file") });
                }
                forced.to_string()
            }
            None => sniffed.unwrap_or("bin").to_string(),
        };
        let rel = format!("{rel_stem}.{ext}");
        let dst = join_rel(base, &rel);
        if let Some(p) = dst.parent() {
            tokio::fs::create_dir_all(p).await.map_err(disk)?;
        }
        tokio::fs::rename(&tmp, &dst).await.map_err(disk)?;
        let n = saved.bytes;
        self.progress.update(|p| p.bytes_written += n);
        Ok((rel, saved))
    }

    fn begin(&self, st: &FileState, sf: &ScanFile) {
        let label: Vec<String> = st.team_name.iter().cloned().chain(st.folder_path.iter().cloned()).chain(std::iter::once(st.name.clone())).collect();
        let cf = CurrentFile {
            key: st.key.clone(),
            name: st.name.clone(),
            path_label: label.join(" / "),
            step: "Checking for changes".into(),
            thumbnail_url: sf.thumbnail_url.clone(),
            started_ms: now_ms(),
        };
        self.progress.update(|p| {
            p.current.retain(|c| c.key != cf.key);
            p.current.push(cf);
        });
    }

    fn deep_pending(&self, st: &FileState) -> bool {
        self.opts.deep && !st.step_done_for("versions-deep", st.version.as_deref())
    }

    // --------------------------------------------------------- per file

    async fn process_file(&self, sf: ScanFile, folder: String) -> Result<FileState, ApiError> {
        let key = sf.key.clone();
        let mut st = self.archive.load_file_state(&key).unwrap_or_else(|| FileState { key: key.clone(), ..Default::default() });
        st.name = sf.name.clone();
        st.team_id = sf.team_id.clone();
        st.team_name = sf.team_name.clone();
        st.folder_id = sf.folder_id.clone();
        st.folder_path = sf.folder_path.clone();
        st.folder = folder;
        st.removed_from_figma = false;
        if sf.thumbnail_url.is_some() {
            st.thumbnail_url = sf.thumbnail_url.clone();
        }
        if sf.editor_type.is_some() {
            st.editor_type = sf.editor_type.clone();
        }
        let dir = self.archive.file_dir(&st);
        std::fs::create_dir_all(&dir).map_err(disk)?;
        self.begin(&st, &sf);

        let quick_unchanged = st.status == FileStatus::Complete
            && st.version.is_some()
            && sf.last_modified.is_some()
            && st.last_modified == sf.last_modified
            && !self.deep_pending(&st);
        let mut job = Job {
            sf,
            st,
            dir,
            plan: None,
            branches: Vec::new(),
            version: None,
            doc_fresh: false,
            inaccessible: false,
            unchanged: false,
            rate_capped: false,
        };
        if quick_unchanged {
            job.unchanged = true;
            job.version = job.st.version.clone();
        } else {
            self.step_meta(&mut job).await?;
            if job.st.status == FileStatus::Complete && job.version.is_some() && job.version == job.st.version && !self.deep_pending(&job.st) {
                job.unchanged = true;
            }
        }

        if job.unchanged {
            self.step_label(&job, "Unchanged — refreshing comments", 0.5);
            self.step_comments(&mut job).await?;
            if job.sf.last_modified.is_some() {
                job.st.last_modified = job.sf.last_modified.clone();
            }
            self.finalize(&mut job).await?;
            return Ok(job.st);
        }

        if !job.inaccessible {
            let have_doc = self.step_document(&mut job).await?;
            if have_doc {
                self.step_structure(&mut job).await?;
            }
            self.step_cover(&mut job).await?;
            self.step_images(&mut job).await?;
            if job.plan.is_some() && job.doc_fresh {
                self.step_renders(&mut job).await?;
                self.step_previews(&mut job).await?;
            }
            self.step_versions(&mut job).await?;
            self.step_comments(&mut job).await?;
            if job.doc_fresh {
                self.step_branches(&mut job).await?;
            }
            self.step_extras(&mut job).await?;
        }
        self.finalize(&mut job).await?;
        Ok(job.st)
    }

    async fn step_meta(&self, job: &mut Job) -> Result<(), ApiError> {
        if self.disabled_issue("meta").is_some() {
            return Ok(());
        }
        self.step_label(job, "Checking for changes", 0.02);
        match api::file_meta(&self.client, &job.sf.key, &self.cancel).await {
            Ok((raw, meta)) => {
                job.version = meta.version.clone();
                job.st.meta_raw = serde_json::from_slice(&raw).ok();
                if let Some(et) = &meta.editor_type {
                    job.st.editor_type = Some(et.clone());
                }
                if let Some(u) = &meta.url {
                    job.st.url = Some(u.clone());
                }
                if job.st.thumbnail_url.is_none() {
                    job.st.thumbnail_url = meta.thumbnail_url.clone();
                }
                job.st.meta = Some(meta);
                job.st.clear_issues_for("meta");
                job.st.clear_issues_for("access");
            }
            Err(e) if e.is_run_fatal() => return Err(e),
            Err(ApiError::MissingScope { .. }) => self.disable(
                "meta",
                Issue::new(
                    "meta",
                    Severity::Info,
                    "scope_file_metadata",
                    "Your token can't read file details",
                    "Creator, sharing settings and product type weren't saved. Add the “file_metadata:read” permission to your token to include them.",
                    false,
                ),
            ),
            Err(e @ (ApiError::NotFound { .. } | ApiError::Forbidden { .. })) => {
                self.check_token().await?;
                job.inaccessible = true;
                let archived = job.st.files.contains_key("document.json");
                let (sev, title, detail) = if archived {
                    (
                        Severity::Info,
                        "No longer accessible in Figma".to_string(),
                        format!("Figma says this file can't be opened any more ({e}). The copy archived {} is kept as is.", job.st.archived_at.clone().unwrap_or_default()),
                    )
                } else if matches!(e, ApiError::NotFound { .. }) {
                    (Severity::Error, "Figma couldn't find this file".to_string(), "It may have been deleted, moved to the trash, or its link changed.".to_string())
                } else {
                    (Severity::Error, "You don't have access to this file".to_string(), "Your Figma account can't open it any more. Ask the owner for access, then choose Retry.".to_string())
                };
                job.st.add_issue(Issue::new("access", sev, "no_access", title, detail, !archived));
            }
            Err(e) => job.st.add_issue(Issue::new("meta", Severity::Info, "meta_failed", "Couldn't read file details", e.to_string(), true)),
        }
        if job.st.url.is_none() {
            job.st.url = Some(urls::file_url(&job.st.key, &job.st.name, job.st.editor_type.as_deref()));
        }
        Ok(())
    }

    /// Returns true when current design data is available on disk.
    async fn step_document(&self, job: &mut Job) -> Result<bool, ApiError> {
        let existing = job.dir.join("document.json").exists() || job.dir.join("document-pages").exists();
        if job.version.is_some() && job.st.step_done_for("document", job.version.as_deref()) && existing {
            job.doc_fresh = true;
            return Ok(true);
        }
        if let Some(issue) = self.tier1_blocked(&job.sf) {
            job.rate_capped = true;
            job.st.add_issue(issue);
            return Ok(false);
        }
        self.step_label(job, "Downloading design data", 0.08);
        job.st.clear_issues_for("document");
        let key = job.sf.key.clone();
        let tmp = util::temp_sibling(&job.dir.join("document.json"));

        let ladder: [(&str, Vec<(&str, String)>); 2] = [
            ("full", vec![("geometry", "paths".into()), ("plugin_data", "shared".into())]),
            ("no-geometry", vec![]),
        ];
        let mut last_err: Option<ApiError> = None;
        for (mode, extra) in ladder.iter() {
            match api::file_document_to(&self.client, &key, None, extra, &tmp, &self.cancel).await {
                Ok(saved) => {
                    if !saved.head.iter().find(|b| !b.is_ascii_whitespace()).map(|b| *b == b'{').unwrap_or(false) {
                        let _ = std::fs::remove_file(&tmp);
                        last_err = Some(ApiError::Http { status: 200, message: "Figma returned something that isn't design data".into() });
                        continue;
                    }
                    self.keep_previous_document(job);
                    std::fs::rename(&tmp, job.dir.join("document.json")).map_err(disk)?;
                    let _ = std::fs::remove_dir_all(job.dir.join("document-pages"));
                    job.st.files.retain(|p, _| !p.starts_with("document-pages/") && p != "document-outline.json");
                    let _ = std::fs::remove_file(job.dir.join("document-outline.json"));
                    job.st.record_file("document.json", saved.bytes, &saved.sha256, "document");
                    job.st.doc_mode = Some(if *mode == "full" { "full".into() } else { "no-geometry".into() });
                    let bytes = saved.bytes;
                    self.progress.update(|p| p.bytes_written += bytes);
                    job.doc_fresh = true;
                    job.st.set_step("document", StepStatus::Done, job.version.as_deref(), None);
                    self.save(&job.st)?;
                    return Ok(true);
                }
                Err(e) if e.is_run_fatal() => return Err(e),
                Err(e @ ApiError::RateLimited { .. }) => {
                    let issue = self.note_rate_limit(&job.sf, &e);
                    job.rate_capped = true;
                    job.st.add_issue(issue);
                    return Ok(false);
                }
                Err(e @ (ApiError::NotFound { .. } | ApiError::Forbidden { .. })) => {
                    self.check_token().await?;
                    job.st.add_issue(Issue::new(
                        "document",
                        Severity::Error,
                        "no_access",
                        "Figma wouldn't share this file's design data",
                        format!("{e}. If you can open the file in Figma, choose Retry."),
                        true,
                    ));
                    return Ok(existing);
                }
                Err(ApiError::MissingScope { message }) => {
                    self.disable(
                        "document",
                        Issue::new("document", Severity::Warning, "scope_file_content", "Your token can't read design content", format!("Add the “file_content:read” permission to your token. Figma said: {message}"), true),
                    );
                    job.st.add_issue(self.disabled_issue("document").unwrap());
                    return Ok(existing);
                }
                Err(e) => last_err = Some(e),
            }
        }

        // Too large to fetch whole: fall back to one request per page.
        self.step_label(job, "Large file — downloading page by page", 0.1);
        match self.fetch_paged(job).await {
            Ok(true) => Ok(true),
            Ok(false) => {
                let e = last_err.map(|e| e.to_string()).unwrap_or_default();
                job.st.add_issue(Issue::new(
                    "document",
                    Severity::Error,
                    "document_failed",
                    "Couldn't download this file's design data",
                    format!("Figma kept failing to send it ({e}). This usually means the file is extremely large or Figma is having trouble. Choose Retry later."),
                    true,
                ));
                Ok(existing)
            }
            Err(e) => Err(e),
        }
    }

    /// When a file changed, keep the previously archived design data as a
    /// local snapshot instead of silently overwriting it.
    fn keep_previous_document(&self, job: &mut Job) {
        let old = job.dir.join("document.json");
        let Some(prev_version) = job.st.version.clone() else { return };
        if !old.exists() || job.version.as_deref() == Some(prev_version.as_str()) {
            return;
        }
        let date = job.st.archived_at.clone().unwrap_or_default().chars().take(10).collect::<String>();
        let rel = format!("versions/snapshots/{} {}.document.json", date, crate::store::safe_key(&prev_version));
        let dst = join_rel(&job.dir, &rel);
        if let Some(p) = dst.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        if std::fs::rename(&old, &dst).is_ok() {
            if let Some(rec) = job.st.files.remove("document.json") {
                job.st.files.insert(rel, FileRecord { kind: "snapshot".into(), ..rec });
            }
        }
    }

    async fn fetch_paged(&self, job: &mut Job) -> Result<bool, ApiError> {
        let key = job.sf.key.clone();
        let outline = match api::file_shallow(&self.client, &key, 1, &self.cancel).await {
            Ok(b) => b,
            Err(e) if e.is_run_fatal() => return Err(e),
            Err(e @ ApiError::RateLimited { .. }) => {
                let issue = self.note_rate_limit(&job.sf, &e);
                job.st.add_issue(issue);
                return Ok(false);
            }
            Err(_) => return Ok(false),
        };
        let outline_doc: Value = match serde_json::from_slice(&outline) {
            Ok(v) => v,
            Err(_) => return Ok(false),
        };
        let pages: Vec<(String, String)> = outline_doc
            .get("document")
            .and_then(|d| d.get("children"))
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|p| Some((p.get("id")?.as_str()?.to_string(), p.get("name").and_then(Value::as_str).unwrap_or("Page").to_string())))
                    .collect()
            })
            .unwrap_or_default();
        if pages.is_empty() {
            return Ok(false);
        }
        let mut got = 0;
        let mut namer = UniqueNamer::new();
        let mut written: Vec<(String, Saved)> = Vec::new();
        for (i, (id, name)) in pages.iter().enumerate() {
            let base = namer.claim(&format!("{:02} {}", i + 1, sanitize(name)), Some("json"));
            let rel = format!("document-pages/{base}");
            let tmp = util::temp_sibling(&join_rel(&job.dir, &rel));
            match api::file_nodes_to(&self.client, &key, std::slice::from_ref(id), &tmp, &self.cancel).await {
                Ok(saved) => {
                    let dst = join_rel(&job.dir, &rel);
                    std::fs::rename(&tmp, &dst).map_err(disk)?;
                    written.push((rel, saved));
                    got += 1;
                }
                Err(e) if e.is_run_fatal() => return Err(e),
                Err(e @ ApiError::RateLimited { .. }) => {
                    let issue = self.note_rate_limit(&job.sf, &e);
                    job.st.add_issue(issue);
                    break;
                }
                Err(e) => job.st.add_issue(Issue::new(
                    "document",
                    Severity::Warning,
                    "page_failed",
                    format!("Couldn't download page “{name}”"),
                    format!("Figma couldn't send this page's design data ({e})."),
                    true,
                )),
            }
        }
        if got == 0 {
            return Ok(false);
        }
        self.keep_previous_document(job);
        let _ = std::fs::remove_file(job.dir.join("document.json"));
        job.st.forget_file("document.json");
        self.write_file(job, "document-outline.json", &outline, "document")?;
        for (rel, saved) in written {
            job.st.record_file(&rel, saved.bytes, &saved.sha256, "document");
        }
        job.st.doc_mode = Some("paged".into());
        job.doc_fresh = true;
        let status = if got == pages.len() { StepStatus::Done } else { StepStatus::Partial };
        job.st.set_step("document", status, job.version.as_deref(), None);
        self.save(&job.st)?;
        Ok(true)
    }

    async fn load_doc(&self, job: &Job) -> Result<FileDoc, String> {
        let dir = job.dir.clone();
        let paged = job.st.doc_mode.as_deref() == Some("paged");
        tokio::task::spawn_blocking(move || {
            if !paged {
                let f = std::fs::File::open(dir.join("document.json")).map_err(|e| e.to_string())?;
                return model::parse_file_doc(f);
            }
            let f = std::fs::File::open(dir.join("document-outline.json")).map_err(|e| e.to_string())?;
            let mut doc = model::parse_file_doc(f)?;
            let mut parts: Vec<PathBuf> = std::fs::read_dir(dir.join("document-pages"))
                .map_err(|e| e.to_string())?
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().map(|x| x == "json").unwrap_or(false))
                .collect();
            parts.sort();
            let mut pages: BTreeMap<String, Node> = BTreeMap::new();
            for p in parts {
                let f = std::fs::File::open(&p).map_err(|e| e.to_string())?;
                let nd = model::parse_nodes_doc(f)?;
                for (id, entry) in nd.nodes {
                    if let Some(entry) = entry {
                        pages.insert(id, entry.document);
                    }
                }
            }
            let outline_pages = std::mem::take(&mut doc.document.children);
            let mut merged = Vec::new();
            for p in outline_pages {
                match pages.remove(&p.id) {
                    Some(full) => merged.push(full),
                    None => merged.push(Node::empty(&p.id, "CANVAS", &p.name)),
                }
            }
            doc.document.children = merged;
            Ok(doc)
        })
        .await
        .map_err(|e| e.to_string())?
    }

    async fn step_structure(&self, job: &mut Job) -> Result<(), ApiError> {
        let key = job.sf.key.clone();
        if job.st.step_done_for("structure", job.version.as_deref()) && job.version.is_some() {
            if let Some(p) = self.archive.load_plan(&key) {
                self.progress.update(|pr| pr.screens_found += p.screen_count());
                job.plan = Some(p);
                job.branches = job.st.branches.iter().map(|b| BranchInfo { key: b.key.clone(), name: b.name.clone(), last_modified: b.last_modified.clone(), ..Default::default() }).collect();
                return Ok(());
            }
        }
        self.step_label(job, "Reading the design", 0.2);
        job.st.clear_issues_for("structure");
        match self.load_doc(job).await {
            Ok(doc) => {
                let prev = self.archive.load_plan(&key);
                let (plan, info, branches) = tokio::task::spawn_blocking(move || {
                    let plan = plan::plan_file(&doc, prev.as_ref());
                    let info = DocInfo {
                        name: Some(doc.name.clone()),
                        version: doc.version.clone(),
                        last_modified: doc.last_modified.clone(),
                        editor_type: doc.editor_type.clone(),
                        role: doc.role.clone(),
                        link_access: doc.link_access.clone(),
                        main_file_key: doc.main_file_key.clone(),
                        schema_version: doc.schema_version,
                        thumbnail_url: doc.thumbnail_url.clone(),
                    };
                    let branches = doc.branches.clone().unwrap_or_default();
                    (plan, info, branches)
                })
                .await
                .map_err(|e| ApiError::Http { status: 0, message: e.to_string() })?;
                if job.version.is_none() {
                    job.version = info.version.clone();
                }
                if job.st.editor_type.is_none() {
                    job.st.editor_type = info.editor_type.clone();
                }
                if job.st.thumbnail_url.is_none() {
                    job.st.thumbnail_url = info.thumbnail_url.clone();
                }
                job.st.doc = Some(info);
                job.branches = branches;
                job.st.counts.pages = plan.pages.len();
                job.st.counts.screens = plan.screen_count();
                job.st.counts.components = plan.components.len();
                for note in &plan.notes {
                    job.st.add_issue(Issue::new("structure", Severity::Info, "plan_note", "Some items weren't exported separately", note.clone(), false));
                }
                self.archive.save_plan(&key, &plan).map_err(disk)?;
                let n = plan.screen_count();
                self.progress.update(|p| p.screens_found += n);
                job.plan = Some(plan);
                job.st.set_step("structure", StepStatus::Done, job.version.as_deref(), None);
                // The document step was recorded before we knew the version (paged / no meta).
                if let Some(rec) = job.st.steps.get_mut("document") {
                    if rec.version.is_none() {
                        rec.version = job.version.clone();
                    }
                }
                self.save(&job.st)?;
            }
            Err(e) => {
                // A document we can't read is as good as none: fetch it again next time.
                job.st.steps.remove("document");
                job.doc_fresh = false;
                job.st.add_issue(Issue::new(
                    "structure",
                    Severity::Warning,
                    "unreadable_document",
                    "Couldn't read the downloaded design data",
                    format!("The design data was saved, but Bigma couldn't read it to make pictures ({e}). Choose Retry to download it again."),
                    true,
                ));
                self.save(&job.st)?;
            }
        }
        Ok(())
    }

    async fn step_cover(&self, job: &mut Job) -> Result<(), ApiError> {
        let done = job.st.step_done_for("cover", job.version.as_deref()) && job.st.files.keys().any(|k| k.starts_with("preview."));
        if done {
            return Ok(());
        }
        let Some(url) = job.st.thumbnail_url.clone() else { return Ok(()) };
        self.step_label(job, "Saving the file thumbnail", 0.25);
        match self.download_to(&url, &job.dir.clone(), "preview", None).await {
            Ok((rel, saved)) => {
                for old in job.st.files.keys().filter(|k| k.starts_with("preview.") && **k != rel).cloned().collect::<Vec<_>>() {
                    let _ = std::fs::remove_file(join_rel(&job.dir, &old));
                    job.st.forget_file(&old);
                }
                job.st.record_file(&rel, saved.bytes, &saved.sha256, "cover");
                let src = join_rel(&job.dir, &rel);
                let dst_rel = format!("{}/cover.jpg", self.archive.thumbs_rel(&job.sf.key));
                let dst = join_rel(&self.archive.root, &dst_rel);
                let ok = tokio::task::spawn_blocking(move || imaging::make_thumbnail(&src).and_then(|t| util::atomic_write(&dst, &t.bytes).map_err(|e| e.to_string())))
                    .await
                    .map(|r| r.is_ok())
                    .unwrap_or(false);
                if ok {
                    job.st.cover = Some(dst_rel);
                }
                job.st.set_step("cover", StepStatus::Done, job.version.as_deref(), None);
            }
            Err(e) if e.is_run_fatal() => return Err(e),
            Err(_) => {} // Not important: a screen will serve as the cover.
        }
        Ok(())
    }

    async fn step_images(&self, job: &mut Job) -> Result<(), ApiError> {
        if job.st.step_done_for("images", job.version.as_deref()) && job.version.is_some() {
            return Ok(());
        }
        if let Some(issue) = self.disabled_issue("images") {
            job.st.add_issue(issue);
            return Ok(());
        }
        self.step_label(job, "Saving original images", 0.3);
        job.st.clear_issues_for("images");
        let fills = match api::image_fills(&self.client, &job.sf.key, &self.cancel).await {
            Ok(m) => m,
            Err(e) if e.is_run_fatal() => return Err(e),
            Err(ApiError::MissingScope { message }) => {
                let issue = Issue::new("images", Severity::Warning, "scope_images", "Your token can't read image files", format!("Add “file_content:read” to your token. Figma said: {message}"), true);
                self.disable("images", issue.clone());
                job.st.add_issue(issue);
                return Ok(());
            }
            Err(e) => {
                job.st.add_issue(Issue::new("images", Severity::Warning, "images_failed", "Couldn't list this file's images", format!("{e}. Choose Retry to try again."), true));
                job.st.set_step("images", StepStatus::Failed, job.version.as_deref(), None);
                return self.save(&job.st);
            }
        };
        let names: HashMap<String, String> = job.plan.as_ref().map(|p| p.image_refs.iter().map(|(r, u)| (r.clone(), u.node_name.clone())).collect()).unwrap_or_default();
        let mut namer = UniqueNamer::new();
        for rec in job.st.images.values() {
            namer.reserve(&rec.path.rsplit('/').next().unwrap_or("").rsplit_once('.').map(|(b, _)| b.to_string()).unwrap_or_default());
        }
        let mut todo = Vec::new();
        for (r, url) in &fills {
            let present = job.st.images.get(r).map(|rec| join_rel(&job.dir, &rec.path).exists()).unwrap_or(false);
            if present {
                continue;
            }
            let human = names.get(r).filter(|n| !n.trim().is_empty()).cloned().unwrap_or_else(|| "Image".into());
            let short: String = r.chars().take(8).collect();
            let base = namer.claim(&sanitize(&format!("{human} ({short})")), None);
            todo.push((r.clone(), url.clone(), format!("assets/images/{base}"), human));
        }
        let total = todo.len();
        let dir = job.dir.clone();
        let results = join_all(todo.into_iter().map(|(r, url, stem, human)| {
            let dir = dir.clone();
            async move {
                let res = self.download_to(&url, &dir, &stem, None).await;
                if res.is_ok() {
                    self.progress.update(|p| p.images_done += 1);
                }
                (r, human, res)
            }
        }))
        .await;
        let mut failed = 0;
        for (r, human, res) in results {
            match res {
                Ok((rel, saved)) => {
                    let ext = rel.rsplit('.').next().unwrap_or("bin").to_string();
                    job.st.record_file(&rel, saved.bytes, &saved.sha256, "image");
                    job.st.images.insert(r, ImageRecord { path: rel, ext, bytes: saved.bytes, name: human });
                }
                Err(e) if e.is_run_fatal() => {
                    self.save(&job.st)?;
                    return Err(e);
                }
                Err(_) => failed += 1,
            }
        }
        if !job.st.images.is_empty() {
            let index: BTreeMap<&String, Value> = job
                .st
                .images
                .iter()
                .map(|(r, rec)| {
                    let uses = job.plan.as_ref().and_then(|p| p.image_refs.get(r)).map(|u| u.uses).unwrap_or(0);
                    (r, json!({"file": rec.path.trim_start_matches("assets/images/"), "usedBy": rec.name, "uses": uses, "bytes": rec.bytes}))
                })
                .collect();
            let bytes = serde_json::to_vec_pretty(&json!({"imageRefs": index})).unwrap_or_default();
            self.write_file(job, "assets/images/index.json", &bytes, "image-index")?;
        }
        job.st.counts.images = job.st.images.len();
        if failed > 0 {
            job.st.add_issue(Issue::new(
                "images",
                Severity::Warning,
                "images_failed",
                format!("{failed} of {total} images couldn't be downloaded"),
                "The downloads kept failing. Choose Retry to try them again.",
                true,
            ));
        }
        let status = if failed > 0 { StepStatus::Partial } else { StepStatus::Done };
        job.st.set_step("images", status, job.version.as_deref(), None);
        self.save(&job.st)
    }

    fn render_chunk<'a>(&'a self, key: &'a str, chunk: Vec<RenderItem>, depth: u32) -> Pin<Box<dyn Future<Output = Result<Vec<(RenderItem, RenderResult)>, ApiError>> + Send + 'a>> {
        Box::pin(async move {
            let ids: Vec<String> = chunk.iter().map(|i| i.id.clone()).collect();
            let format = chunk[0].format;
            let scale = chunk[0].scale;
            match api::render(&self.client, key, &ids, format, scale, &self.cancel).await {
                Ok(map) => {
                    let results = join_all(chunk.into_iter().map(|item| {
                        let url = map.get(&item.id).cloned().flatten();
                        async move {
                            let Some(url) = url else { return (item, RenderResult::Empty) };
                            match self.download_to(&url, &item.base, &item.rel_stem, Some(item.format.as_str())).await {
                                Ok((rel, saved)) => (item, RenderResult::Saved { rel, saved }),
                                Err(e) if e.is_run_fatal() => (item, RenderResult::Fatal(e)),
                                Err(e) => {
                                    let msg = render_failure_text(&e);
                                    (item, RenderResult::Failed(msg))
                                }
                            }
                        }
                    }))
                    .await;
                    Ok(results)
                }
                Err(e) if e.is_run_fatal() => Err(e),
                Err(e @ ApiError::RateLimited { .. }) => Err(e),
                Err(e) if chunk.len() > 1 && depth < 10 && !matches!(e, ApiError::NotFound { .. } | ApiError::Forbidden { .. }) => {
                    let mut left = chunk;
                    let right = left.split_off(left.len() / 2);
                    let mut out = self.render_chunk(key, left, depth + 1).await?;
                    out.extend(self.render_chunk(key, right, depth + 1).await?);
                    Ok(out)
                }
                Err(e) => {
                    let msg = render_failure_text(&e);
                    Ok(chunk.into_iter().map(|i| (i, RenderResult::Failed(msg.clone()))).collect())
                }
            }
        })
    }

    async fn step_renders(&self, job: &mut Job) -> Result<(), ApiError> {
        let Some(plan) = job.plan.clone() else { return Ok(()) };
        let version = job.version.clone();
        if job.st.step_done_for("renders", version.as_deref()) && version.is_some() {
            let n = job.st.renders.values().filter(|r| r.png.is_some() && r.version == version).count();
            self.progress.update(|p| p.screens_done += n);
            return Ok(());
        }
        if let Some(issue) = self.tier1_blocked(&job.sf) {
            job.rate_capped = true;
            job.st.add_issue(Issue { step: "renders".into(), ..issue });
            return self.save(&job.st);
        }
        job.st.clear_issues_for("renders");
        let key = job.sf.key.clone();
        let dir = job.dir.clone();
        let tmp = self.archive.file_tmp_dir(&key);

        let current = |st: &FileState, id: &str, want: RenderKind| -> bool {
            let Some(r) = st.renders.get(id) else { return false };
            if r.version != version {
                return false;
            }
            match want {
                RenderKind::ScreenPng => r.empty || r.png.as_ref().map(|p| join_rel(&dir, p).exists()).unwrap_or(false),
                RenderKind::ScreenSvg | RenderKind::ComponentSvg => r.svg.as_ref().map(|p| join_rel(&dir, p).exists()).unwrap_or(false),
                RenderKind::Loose => false,
            }
        };

        let mut items: Vec<RenderItem> = Vec::new();
        let mut already = 0;
        for (page, s) in plan.screens() {
            let _ = page;
            if current(&job.st, &s.id, RenderKind::ScreenPng) {
                already += 1;
            } else {
                items.push(RenderItem {
                    id: s.id.clone(),
                    base: dir.clone(),
                    rel_stem: s.png.trim_end_matches(".png").to_string(),
                    format: RenderFormat::Png,
                    scale: s.scale,
                    pixels: s.w * s.h * s.scale * s.scale,
                    kind: RenderKind::ScreenPng,
                });
            }
            if let Some(svg) = &s.svg {
                if !current(&job.st, &s.id, RenderKind::ScreenSvg) {
                    items.push(RenderItem { id: s.id.clone(), base: dir.clone(), rel_stem: svg.trim_end_matches(".svg").to_string(), format: RenderFormat::Svg, scale: 1.0, pixels: 0.0, kind: RenderKind::ScreenSvg });
                }
            }
        }
        for c in &plan.components {
            if !current(&job.st, &c.id, RenderKind::ComponentSvg) {
                items.push(RenderItem { id: c.id.clone(), base: dir.clone(), rel_stem: c.svg.trim_end_matches(".svg").to_string(), format: RenderFormat::Svg, scale: 1.0, pixels: 0.0, kind: RenderKind::ComponentSvg });
            }
        }
        for page in &plan.pages {
            if page.screens.is_empty() && !page.loose.is_empty() && !job.st.step_done_for("previews", version.as_deref()) {
                for l in &page.loose {
                    items.push(RenderItem {
                        id: l.id.clone(),
                        base: tmp.clone(),
                        rel_stem: format!("loose/{}", safe_node_id(&l.id)),
                        format: RenderFormat::Png,
                        scale: page.loose_scale,
                        pixels: l.w * l.h * page.loose_scale * page.loose_scale,
                        kind: RenderKind::Loose,
                    });
                }
            }
        }
        self.progress.update(|p| p.screens_done += already);
        let screens_total = plan.screen_count().max(1);

        // Group by format and scale, then batch within Figma's comfort zone.
        let mut groups: BTreeMap<(&'static str, i64), Vec<RenderItem>> = BTreeMap::new();
        for it in items {
            groups.entry((it.format.as_str(), scale_key(it.scale))).or_default().push(it);
        }
        let mut chunks: Vec<Vec<RenderItem>> = Vec::new();
        for ((fmt, _), list) in groups {
            let mut cur: Vec<RenderItem> = Vec::new();
            let mut px = 0.0;
            for it in list {
                let max_ids = if fmt == "svg" { SVG_BATCH_IDS } else if it.kind == RenderKind::Loose { LOOSE_BATCH_IDS } else { PNG_BATCH_IDS };
                if !cur.is_empty() && (cur.len() >= max_ids || (fmt == "png" && px + it.pixels > PNG_BATCH_PIXELS)) {
                    chunks.push(std::mem::take(&mut cur));
                    px = 0.0;
                }
                px += it.pixels;
                cur.push(it);
            }
            if !cur.is_empty() {
                chunks.push(cur);
            }
        }

        let mut failed = 0usize;
        let mut empty = 0usize;
        let mut done_png = already;
        let mut fatal: Option<ApiError> = None;
        let thumbs_rel = self.archive.thumbs_rel(&key);
        let n_chunks = chunks.len();
        for (ci, chunk) in chunks.into_iter().enumerate() {
            if self.cancel.is_cancelled() {
                fatal = Some(ApiError::Cancelled);
                break;
            }
            let label = if chunk[0].format == RenderFormat::Svg {
                "Exporting vector art".to_string()
            } else if chunk[0].kind == RenderKind::Loose {
                "Drawing board previews".to_string()
            } else {
                format!("Rendering screens ({} of {})", done_png.min(screens_total), screens_total)
            };
            self.step_label(job, &label, 0.35 + 0.4 * (ci as f64 / n_chunks.max(1) as f64));
            let results = match self.render_chunk(&key, chunk, 0).await {
                Ok(r) => r,
                Err(e @ ApiError::RateLimited { .. }) => {
                    let issue = self.note_rate_limit(&job.sf, &e);
                    job.rate_capped = true;
                    job.st.add_issue(Issue { step: "renders".into(), ..issue });
                    break;
                }
                Err(e) => {
                    fatal = Some(e);
                    break;
                }
            };
            for (item, res) in results {
                match res {
                    RenderResult::Saved { rel, saved } => match item.kind {
                        RenderKind::ScreenPng => {
                            job.st.record_file(&rel, saved.bytes, &saved.sha256, "render-png");
                            let src = join_rel(&dir, &rel);
                            let t_rel = format!("{thumbs_rel}/{}.jpg", safe_node_id(&item.id));
                            let t_abs = join_rel(&self.archive.root, &t_rel);
                            let thumb = tokio::task::spawn_blocking(move || {
                                let t = imaging::make_thumbnail(&src)?;
                                util::atomic_write(&t_abs, &t.bytes).map_err(|e| e.to_string())?;
                                Ok::<_, String>((t.width, t.height))
                            })
                            .await
                            .ok()
                            .and_then(|r| r.ok());
                            let rec = job.st.renders.entry(item.id.clone()).or_default();
                            rec.png = Some(rel);
                            rec.version = version.clone();
                            rec.failed = None;
                            rec.empty = false;
                            if let Some((w, h)) = thumb {
                                rec.thumb = Some(t_rel);
                                rec.thumb_w = w;
                                rec.thumb_h = h;
                            }
                            done_png += 1;
                            self.progress.update(|p| p.screens_done += 1);
                        }
                        RenderKind::ScreenSvg | RenderKind::ComponentSvg => {
                            job.st.record_file(&rel, saved.bytes, &saved.sha256, "render-svg");
                            let rec = job.st.renders.entry(item.id.clone()).or_default();
                            rec.svg = Some(rel);
                            rec.version = version.clone();
                            if item.kind == RenderKind::ComponentSvg {
                                rec.failed = None;
                            }
                        }
                        RenderKind::Loose => {}
                    },
                    RenderResult::Empty => {
                        if item.kind == RenderKind::ScreenPng {
                            let rec = job.st.renders.entry(item.id.clone()).or_default();
                            rec.empty = true;
                            rec.png = None;
                            rec.failed = None;
                            rec.version = version.clone();
                            empty += 1;
                        }
                    }
                    RenderResult::Failed(msg) => {
                        if matches!(item.kind, RenderKind::ScreenPng | RenderKind::ComponentSvg) {
                            let rec = job.st.renders.entry(item.id.clone()).or_default();
                            rec.failed = Some(msg);
                            rec.version = version.clone();
                            failed += 1;
                        }
                    }
                    RenderResult::Fatal(e) => fatal = Some(e),
                }
            }
            self.save(&job.st)?;
            if fatal.is_some() {
                break;
            }
        }
        if let Some(e) = fatal {
            self.save(&job.st)?;
            return Err(e);
        }

        // Tidy: drop renders for screens/components that no longer exist.
        let expected: HashSet<String> = plan
            .screens()
            .flat_map(|(_, s)| std::iter::once(s.png.clone()).chain(s.svg.clone()))
            .chain(plan.components.iter().map(|c| c.svg.clone()))
            .collect();
        let live_ids: HashSet<&str> = plan.screens().map(|(_, s)| s.id.as_str()).chain(plan.components.iter().map(|c| c.id.as_str())).collect();
        if !job.rate_capped {
            let stale: Vec<String> = job.st.files.iter().filter(|(p, r)| (r.kind == "render-png" || r.kind == "render-svg") && !expected.contains(*p)).map(|(p, _)| p.clone()).collect();
            for p in stale {
                let _ = std::fs::remove_file(join_rel(&dir, &p));
                job.st.forget_file(&p);
            }
            job.st.renders.retain(|id, _| live_ids.contains(id.as_str()));
        }

        job.st.counts.screens_rendered = job.st.renders.values().filter(|r| r.png.is_some()).count();
        job.st.counts.svgs = job.st.renders.values().filter(|r| r.svg.is_some()).count();
        if failed > 0 {
            job.st.add_issue(Issue::new(
                "renders",
                Severity::Warning,
                "render_failed",
                format!("{failed} screen{} couldn't be drawn", if failed == 1 { "" } else { "s" }),
                "Figma couldn't render them, usually because they're enormous or very complex. Their full design data is still in document.json. Choose Retry to try again.",
                true,
            ));
        }
        if empty > 0 {
            job.st.add_issue(Issue::new(
                "renders",
                Severity::Info,
                "render_empty",
                format!("{empty} frame{} had nothing to draw", if empty == 1 { "" } else { "s" }),
                "Figma returned no picture for them — they're empty or fully transparent. Their contents (if any) are in document.json.",
                false,
            ));
        }
        let status = if job.rate_capped || failed > 0 { StepStatus::Partial } else { StepStatus::Done };
        job.st.set_step("renders", status, version.as_deref(), None);
        self.save(&job.st)
    }

    async fn step_previews(&self, job: &mut Job) -> Result<(), ApiError> {
        let Some(plan) = job.plan.clone() else { return Ok(()) };
        let version = job.version.clone();
        if job.st.step_done_for("previews", version.as_deref()) && version.is_some() {
            return Ok(());
        }
        if job.rate_capped && job.st.steps.get("renders").map(|r| r.status != StepStatus::Done).unwrap_or(true) {
            return Ok(());
        }
        self.step_label(job, "Building page previews and PDFs", 0.8);
        job.st.clear_issues_for("previews");
        let key = job.sf.key.clone();
        let dir = job.dir.clone();
        let tmp = self.archive.file_tmp_dir(&key);
        let thumbs_rel = self.archive.thumbs_rel(&key);
        let mut expected: HashSet<String> = HashSet::new();
        let mut pdfs = 0;
        for page in &plan.pages {
            if self.cancel.is_cancelled() {
                return Err(ApiError::Cancelled);
            }
            let (items, from_loose): (Vec<(PathBuf, f64, f64, f64, f64, String)>, bool) = if !page.screens.is_empty() {
                (
                    page.screens
                        .iter()
                        .filter_map(|s| {
                            let rec = job.st.renders.get(&s.id)?;
                            let png = rec.png.as_ref()?;
                            let title = if s.section.is_empty() { s.name.clone() } else { format!("{} / {}", s.section.join(" / "), s.name) };
                            Some((join_rel(&dir, png), s.x, s.y, s.w, s.h, title))
                        })
                        .collect(),
                    false,
                )
            } else {
                (
                    page.loose
                        .iter()
                        .map(|l| (tmp.join("loose").join(format!("{}.png", safe_node_id(&l.id))), l.x, l.y, l.w, l.h, String::new()))
                        .filter(|(p, ..)| p.exists())
                        .collect(),
                    true,
                )
            };
            if items.is_empty() {
                continue;
            }
            let preview_rel = format!("{}/preview.png", page.folder);
            let pdf_rel = format!("{}/overview.pdf", page.folder);
            let preview_abs = join_rel(&dir, &preview_rel);
            let pdf_abs = join_rel(&dir, &pdf_rel);
            let bg = page.bg;
            let title = format!("{} — {}", page.name, job.st.name);
            let page_thumb_rel = format!("{thumbs_rel}/page-{}.jpg", safe_node_id(&page.id));
            let page_thumb_abs = join_rel(&self.archive.root, &page_thumb_rel);
            let result = tokio::task::spawn_blocking(move || -> Result<(bool, usize), String> {
                let placed: Vec<imaging::PageItem> = items.iter().map(|(p, x, y, w, h, t)| imaging::PageItem { path: p, x: *x, y: *y, w: *w, h: *h, title: t.clone() }).collect();
                let out = if from_loose {
                    imaging::page_outputs(&placed, bg, Some(&preview_abs), None, &title, 2400, 3000)?
                } else {
                    imaging::page_outputs(&placed, bg, Some(&preview_abs), Some(&pdf_abs), &title, 2400, 3000)?
                };
                let mut pdf_pages = out.pdf_pages;
                if from_loose {
                    if let Some((w, h)) = out.preview {
                        let single = [imaging::PageItem { path: &preview_abs, x: 0.0, y: 0.0, w: w as f64, h: h as f64, title: title.clone() }];
                        pdf_pages = imaging::page_outputs(&single, bg, None, Some(&pdf_abs), &title, 2400, 4000)?.pdf_pages;
                    }
                }
                if let Ok(t) = imaging::make_thumbnail_sized(&preview_abs, 1600, 1600) {
                    let _ = util::atomic_write(&page_thumb_abs, &t.bytes);
                }
                Ok((out.preview.is_some(), pdf_pages))
            })
            .await
            .map_err(|e| ApiError::Http { status: 0, message: e.to_string() })?;
            match result {
                Ok((has_preview, pdf_pages)) => {
                    if has_preview {
                        let (bytes, sha) = util::sha256_file(&join_rel(&dir, &preview_rel)).map_err(disk)?;
                        job.st.record_file(&preview_rel, bytes, &sha, "page-preview");
                        expected.insert(preview_rel.clone());
                        self.progress.update(|p| p.bytes_written += bytes);
                    }
                    if pdf_pages > 0 {
                        let (bytes, sha) = util::sha256_file(&join_rel(&dir, &pdf_rel)).map_err(disk)?;
                        job.st.record_file(&pdf_rel, bytes, &sha, "page-pdf");
                        expected.insert(pdf_rel.clone());
                        pdfs += 1;
                        self.progress.update(|p| p.bytes_written += bytes);
                    }
                }
                Err(e) => {
                    if e.contains("No space") || e.contains("os error 28") {
                        return Err(ApiError::Disk { message: e, disk_full: true });
                    }
                    job.st.add_issue(Issue::new("previews", Severity::Warning, "preview_failed", format!("Couldn't build the preview of page “{}”", page.name), e, true));
                }
            }
        }
        // Remove previews/PDFs of pages that no longer exist.
        let stale: Vec<String> = job.st.files.iter().filter(|(p, r)| (r.kind == "page-preview" || r.kind == "page-pdf") && !expected.contains(*p)).map(|(p, _)| p.clone()).collect();
        for p in stale {
            let _ = std::fs::remove_file(join_rel(&dir, &p));
            job.st.forget_file(&p);
        }
        let _ = std::fs::remove_dir_all(&tmp);
        job.st.counts.pdfs = pdfs;
        let failed = job.st.issues.iter().any(|i| i.step == "previews");
        job.st.set_step("previews", if failed { StepStatus::Partial } else { StepStatus::Done }, version.as_deref(), None);
        self.save(&job.st)
    }

    async fn step_versions(&self, job: &mut Job) -> Result<(), ApiError> {
        let version = job.version.clone();
        let base_done = job.st.step_done_for("versions", version.as_deref()) && version.is_some();
        let deep_done = !self.opts.deep || job.st.step_done_for("versions-deep", version.as_deref());
        if base_done && deep_done {
            return Ok(());
        }
        if let Some(issue) = self.disabled_issue("versions") {
            job.st.add_issue(issue);
            return Ok(());
        }
        self.step_label(job, "Saving version history", 0.88);
        job.st.clear_issues_for("versions");
        let list = match api::all_versions(&self.client, &job.sf.key, &self.cancel).await {
            Ok(l) => l,
            Err(e) if e.is_run_fatal() => return Err(e),
            Err(ApiError::MissingScope { message }) => {
                let issue = Issue::new(
                    "versions",
                    Severity::Warning,
                    "scope_versions",
                    "Your token can't read version history",
                    format!("Add the “file_versions:read” permission to your token and choose Retry. Figma said: {message}"),
                    true,
                );
                self.disable("versions", issue.clone());
                job.st.add_issue(issue);
                return self.save(&job.st);
            }
            Err(e) => {
                job.st.add_issue(Issue::new("versions", Severity::Warning, "versions_failed", "Couldn't save version history", format!("{e}. Choose Retry to try again."), true));
                job.st.set_step("versions", StepStatus::Failed, version.as_deref(), None);
                return self.save(&job.st);
            }
        };
        let body = json!({ "fileKey": job.sf.key, "retrievedAt": now_iso(), "versions": list });
        let bytes = serde_json::to_vec_pretty(&body).unwrap_or_default();
        self.write_file(job, "versions/versions.json", &bytes, "versions")?;
        job.st.counts.versions = list.len();
        let named: Vec<&Value> = list.iter().filter(|v| v.get("label").and_then(Value::as_str).map(|l| !l.trim().is_empty()).unwrap_or(false)).collect();
        job.st.counts.named_versions = named.len();

        // Named versions get their own folder with Figma's thumbnail (cheap) and,
        // in Deep Archive mode, the complete design data at that version.
        let mut namer = UniqueNamer::new();
        let mut index = Vec::new();
        let mut deep_ok = true;
        for (i, v) in named.iter().enumerate() {
            let id = v.get("id").map(|x| match x {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            });
            let Some(id) = id else { continue };
            let label = v.get("label").and_then(Value::as_str).unwrap_or("Version");
            let date: String = v.get("created_at").and_then(Value::as_str).unwrap_or("").chars().take(10).collect();
            let folder = format!("versions/named/{}", namer.claim(&sanitize(&format!("{date} {label}")), None));
            let mut entry = json!({"id": id, "label": label, "createdAt": v.get("created_at"), "folder": folder});
            if i < MAX_VERSION_THUMBS {
                if let Some(url) = v.get("thumbnail_url").and_then(Value::as_str).filter(|u| !u.is_empty()) {
                    let existing = job.st.files.keys().find(|k| k.starts_with(&format!("{folder}/thumbnail."))).cloned();
                    match existing {
                        Some(rel) => entry["thumbnail"] = json!(rel),
                        None => match self.download_to(url, &job.dir.clone(), &format!("{folder}/thumbnail"), None).await {
                            Ok((rel, saved)) => {
                                job.st.record_file(&rel, saved.bytes, &saved.sha256, "version-thumb");
                                entry["thumbnail"] = json!(rel);
                            }
                            Err(e) if e.is_run_fatal() => return Err(e),
                            Err(_) => {}
                        },
                    }
                }
            }
            if self.opts.deep && i < MAX_NAMED_SNAPSHOTS {
                let rel = format!("{folder}/document.json");
                if job.st.files.contains_key(&rel) && join_rel(&job.dir, &rel).exists() {
                    entry["document"] = json!(rel);
                } else if self.tier1_blocked(&job.sf).is_none() {
                    self.step_label(job, &format!("Deep Archive: saving “{label}”"), 0.9);
                    let dst = join_rel(&job.dir, &rel);
                    let tmp = util::temp_sibling(&dst);
                    match api::file_document_to(&self.client, &job.sf.key, Some(&id), &[], &tmp, &self.cancel).await {
                        Ok(saved) => {
                            std::fs::rename(&tmp, &dst).map_err(disk)?;
                            job.st.record_file(&rel, saved.bytes, &saved.sha256, "version-document");
                            entry["document"] = json!(rel);
                        }
                        Err(e) if e.is_run_fatal() => return Err(e),
                        Err(e @ ApiError::RateLimited { .. }) => {
                            let issue = self.note_rate_limit(&job.sf, &e);
                            job.st.add_issue(Issue { step: "versions".into(), ..issue });
                            deep_ok = false;
                        }
                        Err(_) => deep_ok = false,
                    }
                } else {
                    deep_ok = false;
                }
            }
            index.push(entry);
        }
        if !index.is_empty() {
            let bytes = serde_json::to_vec_pretty(&json!({"namedVersions": index})).unwrap_or_default();
            self.write_file(job, "versions/named/index.json", &bytes, "versions-index")?;
        }
        job.st.set_step("versions", StepStatus::Done, version.as_deref(), None);
        if self.opts.deep {
            if deep_ok {
                job.st.set_step("versions-deep", StepStatus::Done, version.as_deref(), None);
            } else {
                job.st.add_issue(Issue::new(
                    "versions",
                    Severity::Info,
                    "deep_incomplete",
                    "Some named versions weren't saved in full",
                    "Deep Archive couldn't download every named version's design data. The version list itself is complete. Choose Retry later.",
                    true,
                ));
            }
        }
        self.save(&job.st)
    }

    async fn step_comments(&self, job: &mut Job) -> Result<(), ApiError> {
        if let Some(issue) = self.disabled_issue("comments") {
            job.st.add_issue(issue);
            return Ok(());
        }
        self.step_label(job, "Saving comments", 0.93);
        match api::comments(&self.client, &job.sf.key, &self.cancel).await {
            Ok(raw) => {
                job.st.clear_issues_for("comments");
                let sha = util::sha256_bytes(&raw);
                let unchanged = job.st.files.get("comments/comments.json").map(|r| r.sha256 == sha).unwrap_or(false) && job.dir.join("comments/comments.json").exists();
                let v: Value = serde_json::from_slice(&raw).unwrap_or(json!({"comments": []}));
                if !unchanged {
                    self.write_file(job, "comments/comments.json", &raw, "comments")?;
                    let (html, _) = report::comments_html(&job.st.name, job.st.url.as_deref(), &v);
                    self.write_file(job, "comments/comments.html", html.as_bytes(), "comments-html")?;
                }
                job.st.counts.comments = v.get("comments").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
                job.st.set_step("comments", StepStatus::Done, job.version.as_deref(), None);
            }
            Err(e) if e.is_run_fatal() => return Err(e),
            Err(ApiError::MissingScope { message }) => {
                let issue = Issue::new(
                    "comments",
                    Severity::Warning,
                    "scope_comments",
                    "Your token can't read comments",
                    format!("Add the “file_comments:read” permission to your token and choose Retry. Figma said: {message}"),
                    true,
                );
                self.disable("comments", issue.clone());
                job.st.add_issue(issue);
            }
            Err(e) => {
                if !job.st.files.contains_key("comments/comments.json") {
                    job.st.add_issue(Issue::new("comments", Severity::Warning, "comments_failed", "Couldn't save comments", format!("{e}. Choose Retry to try again."), true));
                }
            }
        }
        self.save(&job.st)
    }

    async fn step_branches(&self, job: &mut Job) -> Result<(), ApiError> {
        if job.branches.is_empty() {
            job.st.counts.branches = job.st.branches.len();
            return Ok(());
        }
        job.st.clear_issues_for("branches");
        let mut namer = UniqueNamer::new();
        let prev: HashMap<String, BranchRecord> = job.st.branches.iter().map(|b| (b.key.clone(), b.clone())).collect();
        for b in prev.values() {
            namer.reserve(b.folder.trim_start_matches("branches/"));
        }
        let mut records = Vec::new();
        let branches = job.branches.clone();
        for (i, b) in branches.iter().enumerate() {
            if self.cancel.is_cancelled() {
                return Err(ApiError::Cancelled);
            }
            let mut rec = prev.get(&b.key).cloned().unwrap_or_else(|| BranchRecord {
                key: b.key.clone(),
                name: b.name.clone(),
                folder: format!("branches/{}", namer.claim(&sanitize(&b.name), None)),
                ..Default::default()
            });
            rec.name = b.name.clone();
            let doc_rel = format!("{}/document.json", rec.folder);
            let up_to_date = rec.status == "complete" && rec.archived_version.is_some() && rec.archived_version == b.last_modified && job.st.files.contains_key(&doc_rel);
            if !up_to_date {
                self.step_label(job, &format!("Saving branch “{}” ({} of {})", b.name, i + 1, branches.len()), 0.95);
                if let Some(issue) = self.tier1_blocked(&job.sf) {
                    job.st.add_issue(Issue { step: "branches".into(), ..issue });
                    rec.status = "partial".into();
                } else {
                    let dst = join_rel(&job.dir, &doc_rel);
                    let tmp = util::temp_sibling(&dst);
                    match api::file_document_to(&self.client, &b.key, None, &[], &tmp, &self.cancel).await {
                        Ok(saved) => {
                            std::fs::rename(&tmp, &dst).map_err(disk)?;
                            job.st.record_file(&doc_rel, saved.bytes, &saved.sha256, "branch-document");
                            rec.status = "complete".into();
                            rec.archived_version = b.last_modified.clone();
                            rec.last_modified = b.last_modified.clone();
                        }
                        Err(e) if e.is_run_fatal() => return Err(e),
                        Err(e @ ApiError::RateLimited { .. }) => {
                            let issue = self.note_rate_limit(&job.sf, &e);
                            job.st.add_issue(Issue { step: "branches".into(), ..issue });
                            rec.status = "partial".into();
                        }
                        Err(e) => {
                            rec.status = "failed".into();
                            job.st.add_issue(Issue::new("branches", Severity::Warning, "branch_failed", format!("Couldn't save branch “{}”", b.name), format!("{e}. Choose Retry to try again."), true));
                        }
                    }
                    if let Some(url) = &b.thumbnail_url {
                        if let Ok((rel, saved)) = self.download_to(url, &job.dir.clone(), &format!("{}/preview", rec.folder), None).await {
                            job.st.record_file(&rel, saved.bytes, &saved.sha256, "branch-preview");
                            rec.cover = Some(rel);
                        }
                    }
                    let meta = json!({
                        "branchKey": b.key, "name": b.name, "mainFileKey": job.sf.key, "lastModified": b.last_modified,
                        "url": format!("https://www.figma.com/design/{}/branch/{}", job.sf.key, b.key), "archivedAt": now_iso(),
                    });
                    let bytes = serde_json::to_vec_pretty(&meta).unwrap_or_default();
                    self.write_file(job, &format!("{}/metadata.json", rec.folder), &bytes, "branch-meta")?;
                }
            }
            records.push(rec);
        }
        job.st.branches = records;
        job.st.counts.branches = job.st.branches.len();
        let all_ok = job.st.branches.iter().all(|b| b.status == "complete");
        job.st.set_step("branches", if all_ok { StepStatus::Done } else { StepStatus::Partial }, job.version.as_deref(), None);
        self.save(&job.st)
    }

    /// Opportunistic extras; quietly skipped when the plan or token doesn't allow them.
    async fn step_extras(&self, job: &mut Job) -> Result<(), ApiError> {
        if job.st.step_done_for("extras", job.version.as_deref()) && job.version.is_some() {
            return Ok(());
        }
        let is_branch = job.st.doc.as_ref().and_then(|d| d.main_file_key.clone()).is_some();
        let calls: [(&str, String, Tier, &str); 2] = [
            ("dev_resources", format!("/v1/files/{}/dev_resources", api::enc(&job.sf.key)), api::TIER_DEV_RESOURCES, "dev-resources.json"),
            ("variables", format!("/v1/files/{}/variables/local", api::enc(&job.sf.key)), api::TIER_VARIABLES, "library/variables.json"),
        ];
        for (feature, path, tier, rel) in calls {
            if self.disabled_issue(feature).is_some() || (is_branch && feature == "dev_resources") {
                continue;
            }
            match api::raw_get(&self.client, tier, &path, &self.cancel).await {
                Ok(raw) => {
                    let v: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
                    let empty = match feature {
                        "dev_resources" => v.get("dev_resources").and_then(Value::as_array).map(|a| a.is_empty()).unwrap_or(true),
                        _ => v.get("meta").and_then(|m| m.get("variables")).and_then(Value::as_object).map(|o| o.is_empty()).unwrap_or(true),
                    };
                    if !empty {
                        self.write_file(job, rel, &raw, feature)?;
                    }
                }
                Err(e) if e.is_run_fatal() => return Err(e),
                Err(ApiError::MissingScope { .. }) | Err(ApiError::Forbidden { .. }) | Err(ApiError::Unauthorized { .. }) => {
                    let (title, detail) = if feature == "variables" {
                        ("Variables weren't exported separately", "Figma only offers variables through its API on Enterprise plans. Variable references are still inside document.json.")
                    } else {
                        ("Dev Mode links weren't saved", "Your token doesn't include “file_dev_resources:read”. It's optional.")
                    };
                    self.disable(feature, Issue::new("extras", Severity::Info, feature, title, detail, false));
                }
                Err(_) => {}
            }
        }
        job.st.set_step("extras", StepStatus::Done, job.version.as_deref(), None);
        self.save(&job.st)
    }

    async fn finalize(&self, job: &mut Job) -> Result<(), ApiError> {
        let now = now_iso();
        let st = &mut job.st;
        if st.first_archived_at.is_none() {
            st.first_archived_at = Some(now.clone());
        }
        if !job.unchanged && !job.inaccessible {
            st.archived_at = Some(now.clone());
        }
        // Only claim the new version once its design data is actually on disk.
        if job.doc_fresh && !job.unchanged {
            if job.version.is_some() {
                st.version = job.version.clone();
            }
            if let Some(lm) = job.sf.last_modified.clone().or_else(|| st.doc.as_ref().and_then(|d| d.last_modified.clone())) {
                st.last_modified = Some(lm);
            }
        }
        // For display only (change detection keys off `version` and status).
        if st.last_modified.is_none() {
            st.last_modified = job.sf.last_modified.clone();
        }
        let ext = report::native_ext(st.editor_type.as_deref()).to_string();
        match st.native.as_mut() {
            Some(n) if n.status == "saved" => {
                if n.path.as_ref().map(|p| !join_rel(&job.dir, p).exists()).unwrap_or(true) {
                    n.status = "missing".into();
                    n.path = None;
                }
            }
            Some(n) => n.ext = ext,
            None => st.native = Some(NativeRecord { status: "missing".into(), ext, path: None, saved_at: None }),
        }
        // A .fig (etc.) the user put into this folder by hand counts too.
        if st.native.as_ref().map(|n| n.status != "saved").unwrap_or(true) {
            if let Some(name) = crate::native::find_in_folder(st, &job.dir) {
                let _ = crate::native::adopt(st, &job.dir, &name);
            }
        }
        if st.cover.is_none() {
            // Use the first screen's thumbnail when Figma had no file thumbnail.
            if let Some(plan) = job.plan.as_ref() {
                st.cover = plan.screens().find_map(|(_, s)| st.renders.get(&s.id).and_then(|r| r.thumb.clone()));
            }
        }
        st.status = st.compute_status();
        st.counts.screens_rendered = st.renders.values().filter(|r| r.png.is_some()).count();
        st.counts.svgs = st.renders.values().filter(|r| r.svg.is_some()).count();
        st.counts.images = st.images.len();
        st.counts.branches = st.branches.len();

        let plan = job.plan.clone().or_else(|| self.archive.load_plan(&st.key));
        let readme = report::file_readme(st, plan.as_ref());
        let st_snapshot = st.clone();
        self.write_file(job, "README.txt", readme.as_bytes(), "readme")?;
        let meta = report::file_metadata(&job.st, plan.as_ref(), GENERATOR);
        let _ = st_snapshot;
        let bytes = serde_json::to_vec_pretty(&meta).unwrap_or_default();
        self.write_file(job, "metadata.json", &bytes, "metadata")?;
        let sums = report::checksums(&job.st);
        let path = job.dir.join("checksums.sha256");
        util::atomic_write(&path, sums.as_bytes()).map_err(disk)?;
        job.st.record_file("checksums.sha256", sums.len() as u64, &util::sha256_bytes(sums.as_bytes()), "checksums");
        job.st.counts.bytes = job.st.total_bytes();
        self.save(&job.st)?;

        let status = match job.st.status {
            FileStatus::Complete => "complete",
            FileStatus::Partial => "partial",
            FileStatus::Failed => "failed",
            FileStatus::Pending => "pending",
        };
        let cover = job.st.cover.as_ref().map(|c| join_rel(&self.archive.root, c).to_string_lossy().into_owned());
        let recent = RecentFile {
            key: job.st.key.clone(),
            name: job.st.name.clone(),
            path_label: job.st.team_name.iter().cloned().chain(job.st.folder_path.iter().cloned()).collect::<Vec<_>>().join(" / "),
            status: status.into(),
            cover,
            screens: job.st.counts.screens_rendered,
            unchanged: job.unchanged,
        };
        let key = job.st.key.clone();
        let file_status = job.st.status;
        let unchanged = job.unchanged;
        let screens = job.st.counts.screens_rendered;
        let capped = self.capped.lock().unwrap().values().next().cloned();
        self.progress.update(|p| {
            p.current.retain(|c| c.key != key);
            p.recent.insert(0, recent);
            p.recent.truncate(30);
            p.files_done += 1;
            match file_status {
                FileStatus::Complete => p.files_complete += 1,
                FileStatus::Partial => p.files_partial += 1,
                _ => p.files_failed += 1,
            }
            if unchanged {
                p.files_unchanged += 1;
                p.screens_found += screens;
                p.screens_done += screens;
            }
            if let Some(w) = p.work.get_mut(&key) {
                w.1 = 1.0;
            }
            p.api = self.client.stats.snapshot();
            p.waiting = capped.map(|i| Waiting { reason: i.title, until_ms: 0 });
        });
        Ok(())
    }
}

pub fn outcome_name(o: &RunOutcome) -> &'static str {
    match o {
        RunOutcome::Finished { .. } => "finished",
        RunOutcome::Paused => "paused",
        RunOutcome::NeedsReconnect { .. } => "needs-reconnect",
        RunOutcome::DiskFull { .. } => "disk-full",
        RunOutcome::Failed { .. } => "failed",
    }
}
