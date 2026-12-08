//! Verification: prove the archive is what the manifest says it is.
//!
//! Every recorded file must exist, have the recorded size and SHA-256, and
//! look like a complete file of its type. Anything that fails is invalidated
//! so the next run (or "Retry") downloads it again — and the archive is only
//! reported as verified when nothing failed.

use crate::imaging;
use crate::progress::ProgressTracker;
use crate::store::{Archive, FileState, FileStatus, Issue, Severity, VerificationProblem, VerificationRecord};
use crate::util::{self, join_rel, now_iso};
use tokio_util::sync::CancellationToken;

/// Which step produced files of a given kind (so a bad file can be redone).
fn steps_for_kind(kind: &str) -> &'static [&'static str] {
    match kind {
        "document" => &["document", "structure"],
        "render-png" | "render-svg" => &["renders", "previews"],
        "page-preview" | "page-pdf" => &["previews"],
        "image" | "image-index" => &["images"],
        "comments" | "comments-html" => &["comments"],
        "versions" | "versions-index" | "version-thumb" | "version-document" => &["versions", "versions-deep"],
        "branch-document" | "branch-preview" | "branch-meta" => &["branches"],
        "cover" => &["cover"],
        "dev_resources" | "variables" => &["extras"],
        _ => &[],
    }
}

pub fn check_file(archive: &Archive, st: &FileState, items_checked: &mut usize, tick: &mut dyn FnMut(usize)) -> Vec<(String, String)> {
    let dir = archive.file_dir(st);
    let mut bad = Vec::new();
    for (rel, rec) in &st.files {
        *items_checked += 1;
        tick(*items_checked);
        let path = join_rel(&dir, rel);
        let problem = match std::fs::metadata(&path) {
            Err(_) => Some("missing".to_string()),
            Ok(m) if m.len() != rec.bytes => Some(format!("size changed ({} → {} bytes)", rec.bytes, m.len())),
            Ok(_) => match util::sha256_file(&path) {
                Err(e) => Some(format!("unreadable ({e})")),
                Ok((_, sha)) if sha != rec.sha256 => Some("contents changed (checksum mismatch)".to_string()),
                Ok(_) => {
                    let ext = rel.rsplit('.').next().unwrap_or("");
                    util::looks_valid(&path, ext).err()
                }
            },
        };
        if let Some(p) = problem {
            bad.push((rel.clone(), p));
        }
    }
    bad
}

pub fn verify_archive(archive: &Archive, progress: Option<&ProgressTracker>, cancel: &CancellationToken) -> VerificationRecord {
    let files = archive.all_file_states();
    let total: usize = files.iter().map(|f| f.files.len()).sum();
    let mut items_checked = 0usize;
    let mut files_checked = 0usize;
    let mut problems: Vec<VerificationProblem> = Vec::new();
    let mut last_tick = 0usize;

    for mut st in files {
        if cancel.is_cancelled() {
            break;
        }
        if st.status == FileStatus::Pending {
            continue;
        }
        files_checked += 1;
        let mut tick = |n: usize| {
            if let Some(p) = progress {
                if n >= last_tick + 40 || n == total {
                    last_tick = n;
                    p.update(|pr| {
                        pr.message = Some(format!("Verifying {} of {} saved items…", n, total));
                        pr.percent = if total > 0 { (n as f64 / total as f64 * 100.0).min(100.0) } else { 100.0 };
                    });
                }
            }
        };
        let bad = check_file(archive, &st, &mut items_checked, &mut tick);

        // Browse thumbnails are derived data: quietly rebuild missing ones.
        let dir = archive.file_dir(&st);
        for rec in st.renders.values() {
            if let (Some(t), Some(png)) = (&rec.thumb, &rec.png) {
                let t_abs = join_rel(&archive.root, t);
                let src = join_rel(&dir, png);
                if !t_abs.exists() && src.exists() {
                    if let Ok(th) = imaging::make_thumbnail(&src) {
                        let _ = util::atomic_write(&t_abs, &th.bytes);
                    }
                }
            }
        }

        let before = st.clone();
        if bad.is_empty() {
            st.clear_issues_for("verify");
        } else {
            for (rel, problem) in &bad {
                problems.push(VerificationProblem { file_key: st.key.clone(), file_name: st.name.clone(), path: format!("{}/{}", st.folder, rel), problem: problem.clone() });
                let kind = st.files.get(rel).map(|r| r.kind.clone()).unwrap_or_default();
                st.forget_file(rel);
                for step in steps_for_kind(&kind) {
                    st.steps.remove(*step);
                }
                for r in st.renders.values_mut() {
                    if r.png.as_deref() == Some(rel.as_str()) {
                        r.png = None;
                    }
                    if r.svg.as_deref() == Some(rel.as_str()) {
                        r.svg = None;
                    }
                }
                st.images.retain(|_, img| img.path != *rel);
            }
            let list: Vec<String> = bad.iter().take(5).map(|(p, why)| format!("{p}: {why}")).collect();
            st.add_issue(Issue::new(
                "verify",
                Severity::Warning,
                "verify_failed",
                format!("{} saved item{} failed verification", bad.len(), if bad.len() == 1 { "" } else { "s" }),
                format!("{}{}. Choose Retry to download them again.", list.join("; "), if bad.len() > 5 { "; …" } else { "" }),
                true,
            ));
        }
        st.status = st.compute_status();
        if st != before {
            let _ = archive.save_file_state(&st);
        }
    }

    // The archive browser itself.
    for rel in ["index.html", "manifest.json", "_browser/data.js"] {
        items_checked += 1;
        let p = archive.root.join(rel);
        if std::fs::metadata(&p).map(|m| m.len() == 0).unwrap_or(true) {
            problems.push(VerificationProblem { file_key: String::new(), file_name: "Archive index".into(), path: rel.into(), problem: "missing".into() });
        }
    }

    let n = problems.len();
    problems.truncate(200);
    VerificationRecord {
        status: if n == 0 { "verified".into() } else { "problems".into() },
        at: now_iso(),
        files_checked,
        items_checked,
        problems: n,
        details: problems,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::FileState;

    #[test]
    fn detects_missing_changed_and_truncated_files() {
        let dir = tempfile::tempdir().unwrap();
        let archive = Archive::new(dir.path());
        std::fs::create_dir_all(dir.path().join("T/F")).unwrap();
        std::fs::write(dir.path().join("index.html"), "x").unwrap();
        std::fs::write(dir.path().join("manifest.json"), "{}").unwrap();
        std::fs::create_dir_all(dir.path().join("_browser")).unwrap();
        std::fs::write(dir.path().join("_browser/data.js"), "x").unwrap();

        let good = b"{\"document\":{}}";
        std::fs::write(dir.path().join("T/F/document.json"), good).unwrap();
        let png_ok = {
            let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([1, 2, 3, 255]));
            let mut b = Vec::new();
            image::DynamicImage::ImageRgba8(img).write_to(&mut std::io::Cursor::new(&mut b), image::ImageFormat::Png).unwrap();
            b
        };
        std::fs::create_dir_all(dir.path().join("T/F/pages/P/frames")).unwrap();
        std::fs::write(dir.path().join("T/F/pages/P/frames/A.png"), &png_ok).unwrap();
        std::fs::write(dir.path().join("T/F/pages/P/frames/B.png"), &png_ok[..png_ok.len() - 8]).unwrap();

        let mut st = FileState { key: "k".into(), name: "F".into(), folder: "T/F".into(), status: FileStatus::Complete, ..Default::default() };
        st.record_file("document.json", good.len() as u64, &util::sha256_bytes(good), "document");
        st.record_file("pages/P/frames/A.png", png_ok.len() as u64, &util::sha256_bytes(&png_ok), "render-png");
        let truncated = &png_ok[..png_ok.len() - 8];
        st.record_file("pages/P/frames/B.png", truncated.len() as u64, &util::sha256_bytes(truncated), "render-png");
        st.record_file("comments/comments.json", 10, "00", "comments");
        st.set_step("renders", crate::store::StepStatus::Done, Some("v1"), None);
        archive.save_file_state(&st).unwrap();

        let v = verify_archive(&archive, None, &CancellationToken::new());
        assert_eq!(v.status, "problems");
        assert_eq!(v.problems, 2, "{:?}", v.details);
        let after = archive.load_file_state("k").unwrap();
        assert_eq!(after.status, FileStatus::Partial);
        assert!(!after.steps.contains_key("renders"), "bad renders are redone next run");
        assert!(!after.files.contains_key("comments/comments.json"));

        // Once fixed (here: drop the bad records), it verifies clean.
        let mut fixed = after.clone();
        fixed.forget_file("pages/P/frames/B.png");
        fixed.issues.clear();
        archive.save_file_state(&fixed).unwrap();
        let v2 = verify_archive(&archive, None, &CancellationToken::new());
        assert_eq!(v2.status, "verified", "{:?}", v2.details);
        assert_eq!(archive.load_file_state("k").unwrap().status, FileStatus::Complete);
    }
}
