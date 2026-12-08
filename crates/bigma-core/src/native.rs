//! Native Figma files (.fig, .jam, .deck, .site, .make, .buzz) can't be
//! downloaded through any API. People save them by hand with Figma's
//! "Save local copy"; Bigma then files each one next to the archived file it
//! belongs to, matched by name and product type.

use crate::naming::sanitize;
use crate::report;
use crate::store::{Archive, FileState, NativeRecord};
use crate::util::{self, now_iso};
use serde::Serialize;
use std::path::{Path, PathBuf};

pub const NATIVE_EXTS: &[&str] = &["fig", "jam", "deck", "site", "make", "buzz"];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    pub path: String,
    pub ok: bool,
    pub file_key: Option<String>,
    pub file_name: Option<String>,
    pub stored_as: Option<String>,
    pub message: String,
}

fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

/// "Main App (1)" → "Main App" (browsers number repeated downloads).
fn strip_copy_suffix(stem: &str) -> &str {
    let t = stem.trim_end();
    if t.ends_with(')') {
        if let Some(open) = t.rfind(" (") {
            if t[open + 2..t.len() - 1].chars().all(|c| c.is_ascii_digit()) {
                return &t[..open];
            }
        }
    }
    t
}

pub fn is_native(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).map(|e| NATIVE_EXTS.contains(&e.to_ascii_lowercase().as_str())).unwrap_or(false)
}

/// Record a native file already sitting in the file's folder.
pub fn adopt(st: &mut FileState, dir: &Path, rel: &str) -> std::io::Result<()> {
    let (bytes, sha) = util::sha256_file(&dir.join(rel))?;
    st.record_file(rel, bytes, &sha, "native");
    let ext = rel.rsplit('.').next().unwrap_or("fig").to_ascii_lowercase();
    st.native = Some(NativeRecord { status: "saved".into(), ext, path: Some(rel.to_string()), saved_at: Some(now_iso()) });
    Ok(())
}

/// Look for a native file the user dropped into the file's folder by hand.
pub fn find_in_folder(st: &FileState, dir: &Path) -> Option<String> {
    let want = report::native_ext(st.editor_type.as_deref());
    std::fs::read_dir(dir).ok()?.flatten().find_map(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        let ext = name.rsplit('.').next()?.to_ascii_lowercase();
        (ext == want && e.file_type().ok()?.is_file() && !util::is_temp_name(&name)).then_some(name)
    })
}

fn refresh_docs(archive: &Archive, st: &mut FileState) -> std::io::Result<()> {
    let dir = archive.file_dir(st);
    let plan = archive.load_plan(&st.key);
    let readme = report::file_readme(st, plan.as_ref());
    util::atomic_write(&dir.join("README.txt"), readme.as_bytes())?;
    st.record_file("README.txt", readme.len() as u64, &util::sha256_bytes(readme.as_bytes()), "readme");
    let meta = serde_json::to_vec_pretty(&report::file_metadata(st, plan.as_ref(), crate::archive::GENERATOR)).unwrap_or_default();
    util::atomic_write(&dir.join("metadata.json"), &meta)?;
    st.record_file("metadata.json", meta.len() as u64, &util::sha256_bytes(&meta), "metadata");
    let sums = report::checksums(st);
    util::atomic_write(&dir.join("checksums.sha256"), sums.as_bytes())?;
    st.record_file("checksums.sha256", sums.len() as u64, &util::sha256_bytes(sums.as_bytes()), "checksums");
    st.counts.bytes = st.total_bytes();
    Ok(())
}

pub fn import(archive: &Archive, paths: &[PathBuf]) -> Vec<ImportResult> {
    let mut states = archive.all_file_states();
    let mut results = Vec::new();
    for path in paths {
        let shown = path.to_string_lossy().into_owned();
        let fail = |msg: String| ImportResult { path: shown.clone(), ok: false, file_key: None, file_name: None, stored_as: None, message: msg };
        let Some(ext) = path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()) else {
            results.push(fail("This isn't a Figma file.".into()));
            continue;
        };
        if !NATIVE_EXTS.contains(&ext.as_str()) {
            results.push(fail(format!("Only .{} files can be added.", NATIVE_EXTS.join(", ."))));
            continue;
        }
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let key = norm(strip_copy_suffix(&stem));
        let mut candidates: Vec<usize> = states
            .iter()
            .enumerate()
            .filter(|(_, s)| report::native_ext(s.editor_type.as_deref()) == ext && (norm(&s.name) == key || norm(&sanitize(&s.name)) == key))
            .map(|(i, _)| i)
            .collect();
        if candidates.is_empty() {
            results.push(fail(format!("No archived {} is named “{}”.", report::product_name(Some(match ext.as_str() {
                "jam" => "figjam",
                "deck" => "slides",
                "site" => "sites",
                "make" => "make",
                "buzz" => "buzz",
                _ => "figma",
            })), strip_copy_suffix(&stem))));
            continue;
        }
        // Prefer files still missing their native copy.
        candidates.sort_by_key(|i| states[*i].native.as_ref().map(|n| n.status == "saved").unwrap_or(false));
        let ambiguous = candidates.len() > 1;
        let st = &mut states[candidates[0]];
        let dir = archive.file_dir(st);
        let rel = format!("{}.{}", sanitize(&st.name), ext);
        let dst = dir.join(&rel);
        let tmp = util::temp_sibling(&dst);
        let copied = std::fs::create_dir_all(&dir).and_then(|_| std::fs::copy(path, &tmp)).and_then(|_| std::fs::rename(&tmp, &dst));
        if let Err(e) = copied {
            let _ = std::fs::remove_file(&tmp);
            results.push(fail(format!("Couldn't copy it into the archive: {e}")));
            continue;
        }
        if let Err(e) = adopt(st, &dir, &rel).and_then(|_| refresh_docs(archive, st)) {
            results.push(fail(format!("Couldn't record it: {e}")));
            continue;
        }
        let _ = archive.save_file_state(st);
        results.push(ImportResult {
            path: shown,
            ok: true,
            file_key: Some(st.key.clone()),
            file_name: Some(st.name.clone()),
            stored_as: Some(format!("{}/{}", st.folder, rel)),
            message: if ambiguous {
                format!("Saved with “{}”. Several archived files share this name; it went to the one still missing its copy.", st.name)
            } else {
                format!("Saved with “{}”.", st.name)
            },
        });
    }
    if results.iter().any(|r| r.ok) {
        if let Ok(ast) = archive.load_state() {
            let files = archive.all_file_states();
            let _ = util::atomic_write_json(&archive.root.join("manifest.json"), &report::manifest(&ast, &files, crate::archive::GENERATOR));
            let _ = crate::viewer::write(archive, &ast, &files);
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::FileStatus;

    #[test]
    fn files_native_copies_by_name_and_type() {
        let dir = tempfile::tempdir().unwrap();
        let archive = Archive::new(dir.path().join("archive"));
        std::fs::create_dir_all(archive.root.join("T/Main App")).unwrap();
        std::fs::create_dir_all(archive.root.join("T/Board")).unwrap();
        for (key, name, folder, et) in [("k1", "Main App", "T/Main App", "figma"), ("k2", "Board", "T/Board", "figjam")] {
            let st = FileState { key: key.into(), name: name.into(), folder: folder.into(), editor_type: Some(et.into()), status: FileStatus::Complete, ..Default::default() };
            archive.save_file_state(&st).unwrap();
        }
        let dl = dir.path().join("downloads");
        std::fs::create_dir_all(&dl).unwrap();
        std::fs::write(dl.join("Main App (1).fig"), b"fig-bytes").unwrap();
        std::fs::write(dl.join("Board.fig"), b"x").unwrap();
        std::fs::write(dl.join("Board.jam"), b"jam-bytes").unwrap();
        std::fs::write(dl.join("notes.txt"), b"x").unwrap();
        let r = import(&archive, &[dl.join("Main App (1).fig"), dl.join("Board.fig"), dl.join("Board.jam"), dl.join("notes.txt")]);
        assert!(r[0].ok, "{:?}", r[0]);
        assert!(!r[1].ok, "a .fig doesn't match a FigJam board");
        assert!(r[2].ok);
        assert!(!r[3].ok);
        assert!(archive.root.join("T/Main App/Main App.fig").exists());
        let st = archive.load_file_state("k1").unwrap();
        assert_eq!(st.native.unwrap().status, "saved");
        assert!(st.files.contains_key("Main App.fig"));
        assert!(std::fs::read_to_string(archive.root.join("T/Main App/checksums.sha256")).unwrap().contains("Main App.fig"));
    }
}
