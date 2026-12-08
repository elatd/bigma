//! The offline archive browser: a single static `index.html` (no server, no
//! dependencies, works from file://) plus data scripts it loads with plain
//! `<script>` tags so it keeps working when double-clicked years from now.

use crate::plan::FilePlan;
use crate::report::{self, LIMITATIONS};
use crate::store::{safe_key, Archive, ArchiveState, FileState, FileStatus, Severity, BROWSER_DIR};
use crate::util::{atomic_write, join_rel};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io;

pub const INDEX_HTML: &str = include_str!("viewer/index.html");

fn hex(c: [u8; 4]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// JSON that's also safe inside a JavaScript file for older engines.
fn js_json(v: &Value) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "null".into()).replace('\u{2028}', "\\u2028").replace('\u{2029}', "\\u2029")
}

fn status_str(s: FileStatus) -> &'static str {
    match s {
        FileStatus::Complete => "complete",
        FileStatus::Partial => "partial",
        FileStatus::Failed => "failed",
        FileStatus::Pending => "pending",
    }
}

fn file_entry(archive: &Archive, st: &FileState, plan: Option<&FilePlan>) -> Value {
    let folder = st.folder.clone();
    let p = |rel: &str| format!("{folder}/{rel}");
    let has = |rel: &str| st.files.contains_key(rel);
    let thumbs_rel = archive.thumbs_rel(&st.key);

    let pages: Vec<Value> = plan
        .map(|plan| {
            plan.pages
                .iter()
                .map(|pg| {
                    let screens: Vec<Value> = pg
                        .screens
                        .iter()
                        .map(|s| {
                            let r = st.renders.get(&s.id);
                            json!({
                                "id": s.id,
                                "name": s.name,
                                "kind": s.kind,
                                "section": s.section.join(" / "),
                                "x": s.x, "y": s.y, "w": s.w, "h": s.h,
                                "png": r.and_then(|r| r.png.as_ref()).map(|x| p(x)),
                                "svg": r.and_then(|r| r.svg.as_ref()).map(|x| p(x)),
                                "thumb": r.and_then(|r| r.thumb.clone()),
                                "text": s.text,
                            })
                        })
                        .collect();
                    let preview = format!("{}/preview.png", pg.folder);
                    let pdf = format!("{}/overview.pdf", pg.folder);
                    let page_thumb = format!("{thumbs_rel}/page-{}.jpg", crate::store::safe_node_id(&pg.id));
                    let thumb_exists = join_rel(&archive.root, &page_thumb).exists();
                    let note = if pg.screens.is_empty() && pg.loose.is_empty() {
                        Some("This page has no visible objects to draw. Its content (if any) is in document.json.")
                    } else {
                        None
                    };
                    json!({
                        "id": pg.id,
                        "name": pg.name,
                        "folder": p(&pg.folder),
                        "bg": hex(pg.bg),
                        "preview": has(&preview).then(|| p(&preview)),
                        "previewThumb": thumb_exists.then_some(page_thumb),
                        "pdf": has(&pdf).then(|| p(&pdf)),
                        "note": note,
                        "screens": screens,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let meta = st.meta.as_ref();
    json!({
        "key": st.key,
        "name": st.name,
        "editorType": st.editor_type,
        "url": st.url,
        "teamId": st.team_id,
        "teamName": st.team_name,
        "folderId": st.folder_id,
        "folderPath": st.folder_path.join(" / "),
        "folder": st.folder,
        "status": status_str(st.status),
        "lastModified": st.last_modified,
        "archivedAt": st.archived_at,
        "creator": meta.and_then(|m| m.creator.clone()),
        "version": st.version,
        "cover": st.cover,
        "counts": {
            "pages": st.counts.pages,
            "screens": st.counts.screens_rendered,
            "images": st.counts.images,
            "components": plan.map(|p| p.components.len()).unwrap_or(0),
            "comments": st.counts.comments,
            "versions": st.counts.versions,
            "branches": st.counts.branches,
        },
        "bytes": st.total_bytes(),
        "pages": pages,
        "issues": st.issues.iter().map(|i| json!({"severity": i.severity, "title": i.title, "detail": i.detail})).collect::<Vec<_>>(),
        "native": st.native.as_ref().map(|n| json!({"status": n.status, "ext": n.ext, "path": n.path.as_ref().map(|x| p(x))})),
        "removedFromFigma": st.removed_from_figma,
        "detail": format!("{BROWSER_DIR}/files/{}.js", safe_key(&st.key)),
        "files": {
            "document": if has("document.json") { Some(p("document.json")) } else if has("document-outline.json") { Some(p("document-outline.json")) } else { None },
            "comments": has("comments/comments.json").then(|| p("comments/comments.json")),
            "commentsHtml": has("comments/comments.html").then(|| p("comments/comments.html")),
            "versions": has("versions/versions.json").then(|| p("versions/versions.json")),
        },
    })
}

fn detail_entry(archive: &Archive, st: &FileState, plan: Option<&FilePlan>) -> Value {
    let folder = st.folder.clone();
    let p = |rel: &str| format!("{folder}/{rel}");
    let dir = archive.file_dir(st);
    let read = |rel: &str| -> Option<Value> { std::fs::read(join_rel(&dir, rel)).ok().and_then(|b| serde_json::from_slice(&b).ok()) };

    let comments: Vec<Value> = read("comments/comments.json")
        .and_then(|v| v.get("comments").and_then(Value::as_array).cloned())
        .unwrap_or_default()
        .iter()
        .map(|c| {
            json!({
                "id": c.get("id").map(|x| x.as_str().map(str::to_string).unwrap_or_else(|| x.to_string())),
                "parentId": c.get("parent_id").and_then(Value::as_str).filter(|s| !s.is_empty()),
                "author": c.get("user").and_then(|u| u.get("handle")).and_then(Value::as_str),
                "createdAt": c.get("created_at"),
                "resolvedAt": c.get("resolved_at"),
                "message": c.get("message"),
                "nodeId": c.get("client_meta").and_then(|m| m.get("node_id")).and_then(Value::as_str),
                "reactions": c.get("reactions").and_then(Value::as_array).map(|a| a.iter().filter_map(|r| r.get("emoji").and_then(Value::as_str)).collect::<Vec<_>>()),
            })
        })
        .collect();

    let snapshots: HashMap<String, String> = read("versions/named/index.json")
        .and_then(|v| v.get("namedVersions").and_then(Value::as_array).cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|e| Some((e.get("id")?.as_str()?.to_string(), p(e.get("document")?.as_str()?))))
        .collect();
    let versions: Vec<Value> = read("versions/versions.json")
        .and_then(|v| v.get("versions").and_then(Value::as_array).cloned())
        .unwrap_or_default()
        .iter()
        .map(|v| {
            let id = v.get("id").map(|x| x.as_str().map(str::to_string).unwrap_or_else(|| x.to_string())).unwrap_or_default();
            json!({
                "id": id,
                "label": v.get("label").and_then(Value::as_str).filter(|s| !s.trim().is_empty()),
                "description": v.get("description").and_then(Value::as_str).filter(|s| !s.trim().is_empty()),
                "createdAt": v.get("created_at"),
                "user": v.get("user").and_then(|u| u.get("handle")).and_then(Value::as_str),
                "snapshot": snapshots.get(&id),
            })
        })
        .collect();

    let branches: Vec<Value> = st
        .branches
        .iter()
        .map(|b| json!({"name": b.name, "folder": p(&b.folder), "cover": b.cover.as_ref().map(|c| p(c)), "lastModified": b.last_modified, "status": b.status}))
        .collect();
    let components: Vec<Value> = plan
        .map(|plan| {
            plan.components
                .iter()
                .map(|c| {
                    let saved = st.renders.get(&c.id).and_then(|r| r.svg.as_ref()).is_some();
                    json!({"name": c.name, "svg": p(&c.svg), "description": c.description, "page": c.page, "saved": saved})
                })
                .collect()
        })
        .unwrap_or_default();
    let images: Vec<Value> = st.images.values().map(|i| json!({"name": i.name, "path": p(&i.path), "ext": i.ext, "bytes": i.bytes})).collect();
    let preserved: Vec<Value> = report::preserved(st, plan)
        .into_iter()
        .map(|mut item| {
            item.path = item.path.map(|x| p(&x));
            serde_json::to_value(item).unwrap_or(Value::Null)
        })
        .collect();
    let meta = st.meta.as_ref();
    json!({
        "comments": comments,
        "versions": versions,
        "branches": branches,
        "components": components,
        "images": images,
        "preserved": preserved,
        "metadata": {
            "lastTouchedBy": meta.and_then(|m| m.last_touched_by.clone()),
            "linkAccess": st.doc.as_ref().and_then(|d| d.link_access.clone()).or_else(|| meta.and_then(|m| m.link_access.clone())),
            "role": st.doc.as_ref().and_then(|d| d.role.clone()).or_else(|| meta.and_then(|m| m.role.clone())),
        }
    })
}

/// Write index.html and all the data it needs.
pub fn write(archive: &Archive, ast: &ArchiveState, files: &[FileState]) -> io::Result<()> {
    let root = &archive.root;
    atomic_write(&root.join("index.html"), INDEX_HTML.as_bytes())?;
    let files_dir = archive.browser_dir().join("files");
    std::fs::create_dir_all(&files_dir)?;

    let mut entries = Vec::with_capacity(files.len());
    for st in files.iter().filter(|f| f.status != FileStatus::Pending || !f.files.is_empty()) {
        let plan = archive.load_plan(&st.key);
        entries.push(file_entry(archive, st, plan.as_ref()));
        let detail = detail_entry(archive, st, plan.as_ref());
        let js = format!("BIGMA_DETAIL({},{});\n", js_json(&json!(st.key)), js_json(&detail));
        atomic_write(&files_dir.join(format!("{}.js", safe_key(&st.key))), js.as_bytes())?;
    }

    let t = report::totals(files);
    let components: usize = entries.iter().filter_map(|e| e.get("counts").and_then(|c| c.get("components")).and_then(Value::as_u64)).sum::<u64>() as usize;
    let data = json!({
        "archive": {
            "title": "Figma Archive",
            "generator": crate::archive::GENERATOR,
            "lastArchivedAt": ast.last_successful_archive_at,
            "account": ast.account.as_ref().map(|a| json!({"handle": a.handle, "email": a.email})),
            "verification": ast.verification.as_ref().map(|v| json!({"status": v.status, "at": v.at, "problems": v.problems})),
            "totals": {
                "files": t.files, "complete": t.complete, "partial": t.partial, "failed": t.failed,
                "documents": t.documents, "screens": t.screens, "svgs": t.svgs, "pdfs": t.pdfs, "images": t.images,
                "comments": t.comments, "versions": t.versions, "branches": t.branches, "components": components,
                "nativeSaved": t.native_saved, "bytes": t.bytes,
            },
            "limitations": LIMITATIONS.iter().map(|(a, b)| json!({"title": a, "detail": b})).collect::<Vec<_>>(),
            "notes": ast.notes.iter().filter(|n| n.severity >= Severity::Info).map(|n| json!({"title": n.title, "detail": n.detail})).collect::<Vec<_>>(),
        },
        "teams": ast.teams.values().map(|t| json!({"id": t.id, "name": t.name, "folder": t.folder})).collect::<Vec<_>>(),
        "folders": ast.folders.values().map(|f| json!({
            "id": f.id, "name": f.name, "teamId": f.team_id, "parentId": f.parent_id,
            "path": f.path.join(" / "), "depth": f.path.len().max(1), "folder": f.folder,
        })).collect::<Vec<_>>(),
        "files": entries,
    });
    let js = format!("window.BIGMA = {};\n", js_json(&data));
    atomic_write(&archive.browser_dir().join("data.js"), js.as_bytes())?;
    Ok(())
}
