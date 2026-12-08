//! Discovery: walk every team, folder (and nested subfolder) and linked file
//! the token can reach.
//!
//! Figma's API does not expose a person's team IDs or the Drafts folder ID
//! through a team listing. Discovery starts from pasted team, folder and file
//! links. A Drafts folder link can enumerate its files through the folder API.
//!
//! Folders are listed with the v2 folder endpoints (nested folders, Aug 2026);
//! if those aren't available for a team or the token lacks `folders:read`,
//! Bigma falls back to the legacy v1 project endpoints.

use crate::figma::api::{self, BranchSummary, FileSummary, FolderRef, User};
use crate::figma::{ApiError, FigmaClient};
use crate::urls::FigmaRef;
use crate::util::now_iso;
use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::sync::Mutex;
use tokio_util::sync::CancellationToken;

const MAX_FOLDER_DEPTH: usize = 12;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ScanFile {
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub thumbnail_url: Option<String>,
    #[serde(default)]
    pub last_modified: Option<String>,
    #[serde(default)]
    pub branches: Vec<BranchSummary>,
    #[serde(default)]
    pub editor_type: Option<String>,
    #[serde(default)]
    pub team_id: Option<String>,
    #[serde(default)]
    pub team_name: Option<String>,
    #[serde(default)]
    pub folder_id: Option<String>,
    /// Folder names from the team's top level down to the file's folder.
    #[serde(default)]
    pub folder_path: Vec<String>,
    /// "team", "folder" or "link": how Bigma found this file.
    #[serde(default)]
    pub via: String,
    /// Version id when known at scan time (linked files only).
    #[serde(default)]
    pub version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ScanFolder {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub team_id: Option<String>,
    #[serde(default)]
    pub parent_id: Option<String>,
    /// Names from the top-level folder down to this one.
    pub path: Vec<String>,
    #[serde(default)]
    pub error: Option<String>,
    pub files: Vec<ScanFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ScanTeam {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub error: Option<String>,
    /// "v2" (folders) or "v1" (legacy projects)
    #[serde(default)]
    pub api: String,
    pub folders: Vec<ScanFolder>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ScanProblem {
    pub source: String,
    pub title: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ScanResult {
    pub scanned_at: String,
    #[serde(default)]
    pub user: Option<User>,
    pub teams: Vec<ScanTeam>,
    /// Folders pasted directly (their team isn't known).
    pub other_folders: Vec<ScanFolder>,
    /// Files pasted directly (drafts, files shared from elsewhere).
    pub loose_files: Vec<ScanFile>,
    pub problems: Vec<ScanProblem>,
}

impl ScanResult {
    /// Every discovered file exactly once, with team and folder filled in.
    pub fn files(&self) -> Vec<ScanFile> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let all_folders = self.teams.iter().flat_map(|t| t.folders.iter()).chain(self.other_folders.iter());
        for folder in all_folders {
            for f in &folder.files {
                if seen.insert(f.key.clone()) {
                    out.push(f.clone());
                }
            }
        }
        for f in &self.loose_files {
            if seen.insert(f.key.clone()) {
                out.push(f.clone());
            }
        }
        out
    }

    pub fn folder_count(&self) -> usize {
        self.teams.iter().map(|t| t.folders.len()).sum::<usize>() + self.other_folders.len()
    }

    /// Folders whose file listing succeeded. A previously archived file that
    /// lived in one of these but is no longer listed was deleted or moved away.
    pub fn listed_folders(&self) -> HashSet<String> {
        self.teams
            .iter()
            .flat_map(|t| t.folders.iter())
            .chain(self.other_folders.iter())
            .filter(|f| f.error.is_none())
            .map(|f| f.id.clone())
            .collect()
    }

    /// Teams whose every folder was listed successfully.
    pub fn listed_teams(&self) -> HashSet<String> {
        self.teams.iter().filter(|t| t.error.is_none() && t.folders.iter().all(|f| f.error.is_none())).map(|t| t.id.clone()).collect()
    }
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ScanStep {
    pub id: String,
    pub label: String,
    /// running | done | error
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub files: usize,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgress {
    pub steps: Vec<ScanStep>,
    pub teams: usize,
    pub folders: usize,
    pub files: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub thumbnails: Vec<String>,
}

struct Reporter<'a> {
    state: Mutex<ScanProgress>,
    sink: &'a (dyn Fn(&ScanProgress) + Sync),
}

impl Reporter<'_> {
    fn step(&self, id: &str, label: &str, status: &str, detail: Option<String>, files: usize) {
        let mut g = self.state.lock().unwrap();
        if let Some(s) = g.steps.iter_mut().find(|s| s.id == id) {
            s.label = label.to_string();
            s.status = status.to_string();
            s.detail = detail;
            s.files = files;
        } else {
            g.steps.push(ScanStep { id: id.into(), label: label.into(), status: status.into(), detail, files });
        }
        (self.sink)(&g);
    }
    fn found(&self, teams: usize, folders: usize, files: &[ScanFile]) {
        let mut g = self.state.lock().unwrap();
        g.teams += teams;
        g.folders += folders;
        g.files += files.len();
        for t in files.iter().filter_map(|f| f.thumbnail_url.as_ref()) {
            if g.thumbnails.len() < 60 {
                g.thumbnails.push(t.clone());
            }
        }
        (self.sink)(&g);
    }
}

fn friendly(e: &ApiError, what: &str) -> (String, String) {
    match e {
        ApiError::NotFound { .. } => (
            format!("Couldn't find this {what}"),
            "Figma says it doesn't exist or you can't see it. Check the link, or ask for access.".into(),
        ),
        ApiError::Forbidden { .. } => (format!("No access to this {what}"), "Your Figma account can't open it. Ask an admin to add you, then scan again.".into()),
        ApiError::MissingScope { message } => (
            "Your token is missing a permission".into(),
            format!("Create a new token with the permissions Bigma lists (including “folders:read”) and reconnect. Figma said: {message}"),
        ),
        other => (format!("Couldn't read this {what}"), other.to_string()),
    }
}

/// Worth retrying the same team/folder with the legacy v1 endpoints?
fn should_fall_back(e: &ApiError) -> bool {
    matches!(e, ApiError::NotFound { .. } | ApiError::MissingScope { .. } | ApiError::Forbidden { .. })
        || matches!(e, ApiError::Http { status, .. } if *status == 400 || *status == 404 || *status == 405)
}

fn to_scan_files(files: Vec<FileSummary>, team: Option<(&str, &str)>, folder_id: &str, path: &[String], via: &str) -> Vec<ScanFile> {
    files
        .into_iter()
        .map(|f| ScanFile {
            key: f.key,
            name: f.name,
            thumbnail_url: f.thumbnail_url,
            last_modified: f.last_modified,
            branches: f.branches,
            editor_type: None,
            team_id: team.map(|t| t.0.to_string()),
            team_name: team.map(|t| t.1.to_string()),
            folder_id: Some(folder_id.to_string()),
            folder_path: path.to_vec(),
            via: via.into(),
            version: None,
        })
        .collect()
}

/// List a set of folders and everything nested below them (v2), level by level.
async fn walk_folders(
    client: &FigmaClient,
    roots: Vec<(FolderRef, Vec<String>)>,
    team: Option<(&str, &str)>,
    via: &str,
    seen: &Mutex<HashSet<String>>,
    rep: &Reporter<'_>,
    cancel: &CancellationToken,
) -> Result<(Vec<ScanFolder>, Vec<ScanProblem>), ApiError> {
    let mut out = Vec::new();
    let mut problems = Vec::new();
    let mut level: Vec<(FolderRef, Vec<String>)> = roots.into_iter().filter(|(f, _)| seen.lock().unwrap().insert(f.id.clone())).collect();
    let mut depth = 0;
    while !level.is_empty() && depth < MAX_FOLDER_DEPTH {
        let results = join_all(level.iter().map(|(f, path)| async move {
            let files = api::folder_files(client, &f.id, cancel).await;
            let subs = api::subfolders(client, &f.id, cancel).await;
            (f.clone(), path.clone(), files, subs)
        }))
        .await;
        let mut next = Vec::new();
        for (f, path, files, subs) in results {
            let label = path.join(" / ");
            match files {
                Err(e) if e.is_run_fatal() => return Err(e),
                Err(e) => {
                    let (title, detail) = friendly(&e, "folder");
                    problems.push(ScanProblem { source: label.clone(), title, detail });
                    out.push(ScanFolder { id: f.id.clone(), name: f.name.clone(), team_id: team.map(|t| t.0.to_string()), parent_id: f.parent_folder_id.clone(), path: path.clone(), error: Some(e.to_string()), files: vec![] });
                }
                Ok((name, files)) => {
                    let mut path = path.clone();
                    if let (Some(n), Some(last)) = (name, path.last_mut()) {
                        if last.is_empty() || last.starts_with("Folder ") {
                            *last = n;
                        }
                    }
                    let files = to_scan_files(files, team, &f.id, &path, via);
                    rep.found(0, 1, &files);
                    out.push(ScanFolder { id: f.id.clone(), name: path.last().cloned().unwrap_or_default(), team_id: team.map(|t| t.0.to_string()), parent_id: f.parent_folder_id.clone(), path: path.clone(), error: None, files });
                }
            }
            match subs {
                Err(e) if e.is_run_fatal() => return Err(e),
                Err(e) => {
                    // Not fatal: files directly in the folder were still listed.
                    let (title, detail) = friendly(&e, "folder's subfolders");
                    problems.push(ScanProblem { source: label, title, detail });
                }
                Ok(subs) => {
                    for s in subs {
                        if seen.lock().unwrap().insert(s.id.clone()) {
                            let mut p = path.clone();
                            p.push(s.name.clone());
                            next.push((FolderRef { parent_folder_id: Some(f.id.clone()), ..s }, p));
                        }
                    }
                }
            }
        }
        level = next;
        depth += 1;
    }
    Ok((out, problems))
}

async fn scan_team(
    client: &FigmaClient,
    team_id: &str,
    hint: Option<&str>,
    seen: &Mutex<HashSet<String>>,
    rep: &Reporter<'_>,
    cancel: &CancellationToken,
) -> Result<(ScanTeam, Vec<ScanProblem>), ApiError> {
    let step_id = format!("team:{team_id}");
    let label = hint.map(str::to_string).unwrap_or_else(|| "Team".into());
    rep.step(&step_id, &label, "running", Some("Listing folders…".into()), 0);

    let v2 = api::team_folders(client, team_id, cancel).await;
    let (team_name, folders, api_used, mut problems) = match v2 {
        Err(e) if e.is_run_fatal() => return Err(e),
        Ok((name, top)) => {
            let team_name = name.or(hint.map(str::to_string)).unwrap_or_else(|| format!("Team {team_id}"));
            rep.step(&step_id, &team_name, "running", Some(format!("{} folders", top.len())), 0);
            // Only start from top-level folders; nested ones are discovered by walking.
            let roots: Vec<(FolderRef, Vec<String>)> = top
                .iter()
                .filter(|f| f.parent_folder_id.is_none() || !top.iter().any(|p| Some(&p.id) == f.parent_folder_id.as_ref()))
                .map(|f| (f.clone(), vec![f.name.clone()]))
                .collect();
            let (mut folders, problems) = walk_folders(client, roots, Some((team_id, &team_name)), "team", seen, rep, cancel).await?;
            // The newer folder API can omit folders or files the older one still
            // lists (visibility rules differ). Merge both so nothing is missed.
            if let Ok((_, projects)) = api::team_projects(client, team_id, cancel).await {
                for p in projects {
                    let Ok((_, files)) = api::project_files(client, &p.id, cancel).await else { continue };
                    let existing = folders.iter().position(|f| f.id == p.id);
                    let path = existing.map(|i| folders[i].path.clone()).unwrap_or_else(|| vec![p.name.clone()]);
                    let files = to_scan_files(files, Some((team_id, &team_name)), &p.id, &path, "team");
                    match existing {
                        Some(i) => {
                            let known: HashSet<String> = folders[i].files.iter().map(|f| f.key.clone()).collect();
                            let extra: Vec<ScanFile> = files.into_iter().filter(|f| !known.contains(&f.key)).collect();
                            rep.found(0, 0, &extra);
                            folders[i].files.extend(extra);
                        }
                        None => {
                            seen.lock().unwrap().insert(p.id.clone());
                            rep.found(0, 1, &files);
                            folders.push(ScanFolder { id: p.id.clone(), name: p.name.clone(), team_id: Some(team_id.into()), parent_id: None, path, error: None, files });
                        }
                    }
                }
            }
            (team_name, folders, "v2", problems)
        }
        Err(e2) if should_fall_back(&e2) => match api::team_projects(client, team_id, cancel).await {
            Err(e) if e.is_run_fatal() => return Err(e),
            Err(_) => {
                let (title, detail) = friendly(&e2, "team");
                rep.step(&step_id, &label, "error", Some(title.clone()), 0);
                return Ok((
                    ScanTeam { id: team_id.into(), name: label.clone(), error: Some(e2.to_string()), api: String::new(), folders: vec![] },
                    vec![ScanProblem { source: format!("Team {label}"), title, detail }],
                ));
            }
            Ok((name, projects)) => {
                let team_name = name.or(hint.map(str::to_string)).unwrap_or_else(|| format!("Team {team_id}"));
                let listed = join_all(projects.iter().map(|p| async move { (p.clone(), api::project_files(client, &p.id, cancel).await) })).await;
                let mut folders = Vec::new();
                let mut problems = Vec::new();
                for (p, r) in listed {
                    seen.lock().unwrap().insert(p.id.clone());
                    match r {
                        Err(e) if e.is_run_fatal() => return Err(e),
                        Err(e) => {
                            let (title, detail) = friendly(&e, "folder");
                            problems.push(ScanProblem { source: format!("{team_name} / {}", p.name), title, detail });
                            folders.push(ScanFolder { id: p.id.clone(), name: p.name.clone(), team_id: Some(team_id.into()), parent_id: None, path: vec![p.name.clone()], error: Some(e.to_string()), files: vec![] });
                        }
                        Ok((_, files)) => {
                            let path = vec![p.name.clone()];
                            let files = to_scan_files(files, Some((team_id, &team_name)), &p.id, &path, "team");
                            rep.found(0, 1, &files);
                            folders.push(ScanFolder { id: p.id.clone(), name: p.name.clone(), team_id: Some(team_id.into()), parent_id: None, path, error: None, files });
                        }
                    }
                }
                (team_name, folders, "v1", problems)
            }
        },
        Err(e) => {
            let (title, detail) = friendly(&e, "team");
            rep.step(&step_id, &label, "error", Some(title.clone()), 0);
            return Ok((
                ScanTeam { id: team_id.into(), name: label.clone(), error: Some(e.to_string()), api: String::new(), folders: vec![] },
                vec![ScanProblem { source: format!("Team {label}"), title, detail }],
            ));
        }
    };

    rep.found(1, 0, &[]);
    let files: usize = folders.iter().map(|f| f.files.len()).sum();
    let failed = folders.iter().filter(|f| f.error.is_some()).count();
    let mut detail = format!("{} folder{} · {} file{}", folders.len(), if folders.len() == 1 { "" } else { "s" }, files, if files == 1 { "" } else { "s" });
    if failed > 0 {
        detail.push_str(&format!(" · {failed} couldn't be read"));
    }
    rep.step(&step_id, &team_name, if failed > 0 { "error" } else { "done" }, Some(detail), files);
    if api_used == "v1" {
        problems.push(ScanProblem {
            source: format!("Team {team_name}"),
            title: "Listed with Figma's older folder API".into(),
            detail: "Nested subfolders may not have been found. Add “folders:read” to your token to include them.".into(),
        });
    }
    Ok((ScanTeam { id: team_id.into(), name: team_name, error: None, api: api_used.into(), folders }, problems))
}

/// Discover everything reachable from `sources`.
pub async fn scan(
    client: &FigmaClient,
    sources: &[FigmaRef],
    sink: &(dyn Fn(&ScanProgress) + Sync),
    cancel: &CancellationToken,
) -> Result<ScanResult, ApiError> {
    let rep = Reporter { state: Mutex::new(ScanProgress::default()), sink };
    let mut result = ScanResult { scanned_at: now_iso(), ..Default::default() };

    rep.step("account", "Your Figma account", "running", None, 0);
    let user = api::me(client, cancel).await?;
    rep.step("account", &format!("Signed in as {}", if user.handle.is_empty() { "you" } else { &user.handle }), "done", user.email.clone(), 0);
    result.user = Some(user);

    let mut team_ids: Vec<(String, Option<String>)> = Vec::new();
    let mut folder_ids: Vec<(String, Option<String>)> = Vec::new();
    let mut file_refs: Vec<(String, Option<String>, Option<String>)> = Vec::new();
    for s in sources {
        match s {
            FigmaRef::Team { id, name_hint } if !team_ids.iter().any(|(t, _)| t == id) => team_ids.push((id.clone(), name_hint.clone())),
            FigmaRef::Folder { id, name_hint, .. } if !folder_ids.iter().any(|(p, _)| p == id) => folder_ids.push((id.clone(), name_hint.clone())),
            FigmaRef::File { key, name_hint, product, .. } if !file_refs.iter().any(|(k, _, _)| k == key) => {
                file_refs.push((key.clone(), name_hint.clone(), product.clone()))
            }
            _ => {}
        }
    }

    let seen = Mutex::new(HashSet::new());
    for (team_id, hint) in &team_ids {
        let (team, problems) = scan_team(client, team_id, hint.as_deref(), &seen, &rep, cancel).await?;
        result.teams.push(team);
        result.problems.extend(problems);
    }

    // Folders pasted directly (their team isn't known to the API).
    for (fid, hint) in &folder_ids {
        if seen.lock().unwrap().contains(fid) {
            continue;
        }
        let step_id = format!("folder:{fid}");
        let label = hint.clone().unwrap_or_else(|| format!("Folder {fid}"));
        rep.step(&step_id, &label, "running", None, 0);
        let root = FolderRef { id: fid.clone(), name: label.clone(), parent_folder_id: None };
        let (mut folders, mut problems) = walk_folders(client, vec![(root, vec![label.clone()])], None, "folder", &seen, &rep, cancel).await?;
        // v2 unavailable for this folder: try it as a legacy project.
        if folders.len() == 1 && folders[0].error.is_some() {
            if let Ok((name, files)) = api::project_files(client, fid, cancel).await {
                let pname = name.unwrap_or(label.clone());
                let path = vec![pname.clone()];
                let files = to_scan_files(files, None, fid, &path, "folder");
                rep.found(0, 0, &files);
                folders = vec![ScanFolder { id: fid.clone(), name: pname, team_id: None, parent_id: None, path, error: None, files }];
                problems.clear();
            }
        }
        let files: usize = folders.iter().map(|f| f.files.len()).sum();
        let ok = folders.iter().all(|f| f.error.is_none());
        let title = folders.first().map(|f| f.name.clone()).unwrap_or(label);
        rep.step(&step_id, &title, if ok { "done" } else { "error" }, Some(format!("{files} files")), files);
        result.other_folders.extend(folders);
        result.problems.extend(problems);
    }

    // Individual file links (drafts, files shared from other teams).
    let known: HashSet<String> = result.files().into_iter().map(|f| f.key).collect();
    let pending: Vec<_> = file_refs.iter().filter(|(k, _, _)| !known.contains(k)).collect();
    if !pending.is_empty() {
        rep.step("links", "Individual files", "running", Some(format!("{} links", pending.len())), 0);
        let mut found = 0;
        for (key, hint, product) in pending {
            match api::file_meta(client, key, cancel).await {
                Err(e) if e.is_run_fatal() => return Err(e),
                Err(ApiError::MissingScope { .. }) => {
                    // Without the metadata permission we still archive it by link.
                    found += 1;
                    let f = ScanFile {
                        key: key.clone(),
                        name: hint.clone().unwrap_or_else(|| "Untitled".into()),
                        editor_type: product.clone().map(|p| if p == "design" { "figma".into() } else { p }),
                        via: "link".into(),
                        ..Default::default()
                    };
                    rep.found(0, 0, std::slice::from_ref(&f));
                    result.loose_files.push(f);
                }
                Err(e) => {
                    let (title, detail) = friendly(&e, "file");
                    result.problems.push(ScanProblem { source: format!("File {}", hint.clone().unwrap_or_else(|| key.clone())), title, detail });
                }
                Ok((_, meta)) => {
                    found += 1;
                    let f = ScanFile {
                        key: key.clone(),
                        name: meta.name.clone().or(hint.clone()).unwrap_or_else(|| "Untitled".into()),
                        thumbnail_url: meta.thumbnail_url.clone(),
                        last_modified: meta.last_touched_at.clone(),
                        editor_type: meta.editor_type.clone(),
                        via: "link".into(),
                        version: meta.version.clone(),
                        ..Default::default()
                    };
                    rep.found(0, 0, std::slice::from_ref(&f));
                    result.loose_files.push(f);
                }
            }
        }
        rep.step("links", "Individual files", "done", Some(format!("{found} files")), found);
    }

    if team_ids.is_empty() && folder_ids.is_empty() && file_refs.is_empty() {
        result.problems.push(ScanProblem {
            source: "Setup".into(),
            title: "No teams added yet".into(),
            detail: "Figma doesn't let apps list your teams. Paste a link to each team you want to archive.".into(),
        });
    }
    Ok(result)
}

/// Totals for display.
#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ScanSummary {
    pub teams: usize,
    pub folders: usize,
    pub files: usize,
    pub branches: usize,
    pub by_team: BTreeMap<String, usize>,
}

pub fn summarize(r: &ScanResult) -> ScanSummary {
    let files = r.files();
    let mut by_team = BTreeMap::new();
    for f in &files {
        *by_team.entry(f.team_name.clone().unwrap_or_else(|| "Other".into())).or_insert(0) += 1;
    }
    ScanSummary { teams: r.teams.len(), folders: r.folder_count(), files: files.len(), branches: files.iter().map(|f| f.branches.len()).sum(), by_team }
}
