//! Where every team, folder and file lives on disk.
//!
//! The archive mirrors the Figma hierarchy with readable names:
//! `<Team>/<Folder>/<Subfolder>/<File>/`. Names are unique per directory
//! (case-insensitively), stable across runs, and follow renames and moves in
//! Figma. Files that disappear from Figma keep their folder untouched.

use crate::naming::{name_matches_base, sanitize, UniqueNamer};
use crate::scan::ScanResult;
use crate::store::{ArchiveState, FileState, FolderRecord, TeamRecord, BROWSER_DIR, OTHER_FILES_FOLDER, OTHER_FOLDERS_FOLDER, STATE_DIR};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

#[derive(Debug, Default, Clone)]
pub struct Layout {
    pub teams: BTreeMap<String, TeamRecord>,
    pub folders: BTreeMap<String, FolderRecord>,
    /// File key → folder relative to the archive root.
    pub files: BTreeMap<String, String>,
}

fn parent_of(rel: &str) -> String {
    match rel.rfind('/') {
        Some(i) => rel[..i].to_string(),
        None => String::new(),
    }
}

fn last_of(rel: &str) -> String {
    rel.rsplit('/').next().unwrap_or(rel).to_string()
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

pub fn compute(scan: &ScanResult, prev: &ArchiveState, prev_files: &[FileState]) -> Layout {
    let mut layout = Layout::default();
    let mut namers: HashMap<String, UniqueNamer> = HashMap::new();

    // Reserved names at the archive root.
    {
        let root = namers.entry(String::new()).or_default();
        for n in ["index.html", "manifest.json", "README.txt", BROWSER_DIR, STATE_DIR, OTHER_FILES_FOLDER, OTHER_FOLDERS_FOLDER] {
            root.reserve(n);
        }
    }

    let scan_files = scan.files();
    let scanned: std::collections::HashSet<String> = scan_files.iter().map(|f| f.key.clone()).collect();

    // Files that are no longer discoverable keep their folders. Their names
    // (and their ancestors') are held softly: an existing owner may keep
    // using its old name, but nothing new is given it.
    let mut soft: HashMap<String, HashSet<String>> = HashMap::new();
    for st in prev_files.iter().filter(|s| !scanned.contains(&s.key)) {
        let mut rel = st.folder.clone();
        while !rel.is_empty() {
            let parent = parent_of(&rel);
            soft.entry(parent.clone()).or_default().insert(last_of(&rel));
            rel = parent;
        }
    }

    // Teams.
    let prev_team: HashMap<String, String> = prev.teams.iter().map(|(id, t)| (id.clone(), last_of(&t.folder))).collect();
    let team_items: Vec<(String, String)> = scan.teams.iter().map(|t| (t.id.clone(), sanitize(&t.name))).collect();
    let assigned = assign(&team_items, &prev_team, namers.entry(String::new()).or_default(), soft.get(""));
    for t in &scan.teams {
        let folder = assigned[&t.id].clone();
        layout.teams.insert(t.id.clone(), TeamRecord { id: t.id.clone(), name: t.name.clone(), folder });
    }

    // Folders, level by level so parents are placed before children.
    let prev_folder: HashMap<String, String> = prev.folders.iter().map(|(id, f)| (id.clone(), last_of(&f.folder))).collect();
    let mut all: Vec<(&crate::scan::ScanFolder, Option<&str>)> = Vec::new();
    for t in &scan.teams {
        for f in &t.folders {
            all.push((f, Some(t.id.as_str())));
        }
    }
    for f in &scan.other_folders {
        all.push((f, None));
    }
    all.sort_by_key(|(f, _)| f.path.len());
    let mut by_parent_dir: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    let mut pending: Vec<(&crate::scan::ScanFolder, Option<&str>)> = all;
    let mut guard = 0;
    while !pending.is_empty() && guard < 64 {
        guard += 1;
        by_parent_dir.clear();
        let mut next = Vec::new();
        let mut placeable = Vec::new();
        for (f, team) in pending {
            let parent_dir = match (&f.parent_id, team) {
                (Some(pid), _) if layout.folders.contains_key(pid) => Some(layout.folders[pid].folder.clone()),
                (Some(pid), _) if all_ids_contains(scan, pid) => None, // parent not placed yet
                (_, Some(tid)) => Some(layout.teams[tid].folder.clone()),
                (_, None) => Some(OTHER_FOLDERS_FOLDER.to_string()),
            };
            match parent_dir {
                Some(d) => placeable.push((f, team, d)),
                None => next.push((f, team)),
            }
        }
        for (f, _, d) in &placeable {
            by_parent_dir.entry(d.clone()).or_default().push((f.id.clone(), sanitize(&f.name)));
        }
        for (dir, items) in &by_parent_dir {
            let assigned = assign(items, &prev_folder, namers.entry(dir.clone()).or_default(), soft.get(dir));
            for (f, team, d) in placeable.iter().filter(|(_, _, d)| d == dir) {
                layout.folders.insert(
                    f.id.clone(),
                    FolderRecord {
                        id: f.id.clone(),
                        name: f.name.clone(),
                        team_id: team.map(str::to_string),
                        parent_id: f.parent_id.clone(),
                        path: f.path.clone(),
                        folder: join(d, &assigned[&f.id]),
                    },
                );
            }
        }
        pending = next;
    }

    // Files.
    let prev_file: HashMap<String, String> = prev_files.iter().map(|s| (s.key.clone(), last_of(&s.folder))).collect();
    let mut file_dirs: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for f in &scan_files {
        let dir = match f.folder_id.as_ref().and_then(|id| layout.folders.get(id)) {
            Some(folder) => folder.folder.clone(),
            None => OTHER_FILES_FOLDER.to_string(),
        };
        file_dirs.entry(dir).or_default().push((f.key.clone(), sanitize(&f.name)));
    }
    for (dir, items) in &file_dirs {
        let assigned = assign(items, &prev_file, namers.entry(dir.clone()).or_default(), soft.get(dir));
        for (key, _) in items {
            layout.files.insert(key.clone(), join(dir, &assigned[key]));
        }
    }
    layout
}

/// Like [`crate::naming::assign_unique`], but new names also avoid `soft`
/// names (held by files that vanished from Figma).
fn assign(items: &[(String, String)], prev: &HashMap<String, String>, namer: &mut UniqueNamer, soft: Option<&HashSet<String>>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for (id, base) in items {
        if let Some(p) = prev.get(id) {
            if name_matches_base(p, base) && namer.reserve(p) {
                out.insert(id.clone(), p.clone());
            }
        }
    }
    for n in soft.into_iter().flatten() {
        namer.reserve(n);
    }
    for (id, base) in items {
        if !out.contains_key(id) {
            out.insert(id.clone(), namer.claim(base, None));
        }
    }
    out
}

fn all_ids_contains(scan: &ScanResult, id: &str) -> bool {
    scan.teams.iter().flat_map(|t| t.folders.iter()).chain(scan.other_folders.iter()).any(|f| f.id == id)
}

/// Move a file's folder to its new place. Returns the folder actually in use.
pub fn move_file_folder(root: &Path, from: &str, to: &str) -> Result<String, String> {
    if from == to || from.is_empty() {
        return Ok(to.to_string());
    }
    let src = crate::util::join_rel(root, from);
    let dst = crate::util::join_rel(root, to);
    if !src.exists() {
        return Ok(to.to_string());
    }
    let case_only = from.to_lowercase() == to.to_lowercase();
    if dst.exists() && !case_only {
        // Something unexpected is already there; stay put rather than clobber it.
        return Err(format!("“{to}” already exists, so the archive kept “{from}”."));
    }
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::rename(&src, &dst).map_err(|e| e.to_string())?;
    remove_empty_ancestors(root, &src);
    Ok(to.to_string())
}

/// After a move, tidy up directories that were left empty (never the root).
pub fn remove_empty_ancestors(root: &Path, start: &Path) {
    let mut cur = start.parent().map(Path::to_path_buf);
    while let Some(dir) = cur {
        if dir == root || !dir.starts_with(root) {
            break;
        }
        let empty = std::fs::read_dir(&dir).map(|mut d| d.next().is_none()).unwrap_or(false);
        if !empty || std::fs::remove_dir(&dir).is_err() {
            break;
        }
        cur = dir.parent().map(Path::to_path_buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::{ScanFile, ScanFolder, ScanTeam};

    fn file(key: &str, name: &str, folder: &str, team: &str) -> ScanFile {
        ScanFile { key: key.into(), name: name.into(), folder_id: Some(folder.into()), team_id: Some(team.into()), ..Default::default() }
    }

    fn sample() -> ScanResult {
        ScanResult {
            teams: vec![ScanTeam {
                id: "t1".into(),
                name: "Acme".into(),
                api: "v2".into(),
                error: None,
                folders: vec![
                    ScanFolder { id: "f1".into(), name: "Product".into(), team_id: Some("t1".into()), parent_id: None, path: vec!["Product".into()], error: None, files: vec![file("k1", "Main App", "f1", "t1"), file("k2", "main app", "f1", "t1")] },
                    ScanFolder { id: "f2".into(), name: "Archive".into(), team_id: Some("t1".into()), parent_id: Some("f1".into()), path: vec!["Product".into(), "Archive".into()], error: None, files: vec![file("k3", "Old", "f2", "t1")] },
                    ScanFolder { id: "f3".into(), name: "Main App".into(), team_id: Some("t1".into()), parent_id: Some("f1".into()), path: vec!["Product".into(), "Main App".into()], error: None, files: vec![] },
                ],
            }],
            loose_files: vec![ScanFile { key: "k9".into(), name: "My draft".into(), via: "link".into(), ..Default::default() }],
            ..Default::default()
        }
    }

    #[test]
    fn nested_and_unique() {
        let l = compute(&sample(), &ArchiveState::default(), &[]);
        assert_eq!(l.teams["t1"].folder, "Acme");
        assert_eq!(l.folders["f1"].folder, "Acme/Product");
        assert_eq!(l.folders["f2"].folder, "Acme/Product/Archive");
        assert_eq!(l.folders["f3"].folder, "Acme/Product/Main App");
        // Files share the directory namespace with subfolders.
        assert_eq!(l.files["k1"], "Acme/Product/Main App (2)");
        assert_eq!(l.files["k2"], "Acme/Product/main app (3)");
        assert_eq!(l.files["k3"], "Acme/Product/Archive/Old");
        assert_eq!(l.files["k9"], "Drafts & Other Files/My draft");
    }

    #[test]
    fn stable_and_follows_renames() {
        let first = compute(&sample(), &ArchiveState::default(), &[]);
        let mut prev = ArchiveState::default();
        prev.teams = first.teams.clone();
        prev.folders = first.folders.clone();
        let prev_files: Vec<FileState> = first.files.iter().map(|(k, f)| FileState { key: k.clone(), folder: f.clone(), ..Default::default() }).collect();
        let mut s = sample();
        s.teams[0].name = "Acme Studio".into();
        let second = compute(&s, &prev, &prev_files);
        assert_eq!(second.teams["t1"].folder, "Acme Studio");
        assert_eq!(second.files["k1"], "Acme Studio/Product/Main App (2)");
        // A file that vanished from Figma keeps its name; a newcomer doesn't take it.
        let mut s2 = sample();
        s2.teams[0].folders[1].files = vec![file("k4", "Old", "f2", "t1")];
        let third = compute(&s2, &prev, &prev_files);
        assert_eq!(third.teams["t1"].folder, "Acme", "owners keep their names");
        assert_eq!(third.files["k4"], "Acme/Product/Archive/Old (2)");
    }

    #[test]
    fn moves_folders_safely() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("A/B/File")).unwrap();
        std::fs::write(root.join("A/B/File/document.json"), "{}").unwrap();
        assert_eq!(move_file_folder(root, "A/B/File", "C/File").unwrap(), "C/File");
        assert!(root.join("C/File/document.json").exists());
        assert!(!root.join("A").exists(), "empty ancestors are removed");
        std::fs::create_dir_all(root.join("D/File")).unwrap();
        assert!(move_file_folder(root, "C/File", "D/File").is_err());
        assert!(root.join("C/File/document.json").exists());
    }
}
