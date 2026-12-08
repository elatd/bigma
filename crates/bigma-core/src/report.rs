//! Human- and machine-readable documents written into the archive:
//! per-file README.txt / metadata.json / comments.html / checksums.sha256,
//! and the archive-wide README.txt and manifest.json.

use crate::plan::FilePlan;
use crate::store::{ArchiveState, FileState, FileStatus, Severity};
use crate::util::{human_bytes, now_iso};
use serde::Serialize;
use serde_json::{json, Value};

/// Things the official API cannot provide, stated once, plainly.
pub const LIMITATIONS: &[(&str, &str)] = &[
    (
        "Native .fig / .jam / .deck / .site / .make / .buzz files",
        "Figma offers no API to download them. Save them by hand with File → Save local copy in Figma, then drop them onto Bigma.",
    ),
    (
        "Drafts that were never added",
        "Team links omit Drafts. Open a draft, follow its Drafts breadcrumb, and add that folder link in Bigma. Individual file links work too.",
    ),
    (
        "Teams that were never added",
        "Figma's API can't list the teams you belong to, so only teams you pasted a link to are archived.",
    ),
    (
        "Deleted files and trash",
        "Files in Figma's trash can't be read through the API.",
    ),
    (
        "Full historical copies of every version",
        "The complete version list is saved. Full design data for named versions is saved only in Deep Archive mode, because each one costs a scarce Figma download.",
    ),
    (
        "Figma Make source code and published Sites",
        "The REST API only exposes design data, not Make code or live Sites. Bigma saves whatever design data Figma returns for them.",
    ),
    (
        "Prototype playback",
        "Prototype connections are kept inside document.json, but there's no way to replay them without Figma.",
    ),
];

pub fn product_name(editor_type: Option<&str>) -> &'static str {
    match editor_type.unwrap_or("figma") {
        "figjam" => "FigJam board",
        "slides" => "Figma Slides deck",
        "sites" => "Figma Sites file",
        "make" => "Figma Make file",
        "buzz" => "Figma Buzz file",
        _ => "Figma Design file",
    }
}

pub fn native_ext(editor_type: Option<&str>) -> &'static str {
    match editor_type.unwrap_or("figma") {
        "figjam" => "jam",
        "slides" => "deck",
        "sites" => "site",
        "make" => "make",
        "buzz" => "buzz",
        _ => "fig",
    }
}

fn date_only(iso: Option<&str>) -> String {
    iso.and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.format("%-d %B %Y").to_string())
        .unwrap_or_else(|| "unknown date".into())
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", n, if n == 1 { one } else { many })
}

fn count_files(st: &FileState, prefix: &str, kind: Option<&str>) -> (usize, u64) {
    st.files
        .iter()
        .filter(|(p, r)| p.starts_with(prefix) && kind.map(|k| r.kind == k).unwrap_or(true))
        .fold((0, 0), |(n, b), (_, r)| (n + 1, b + r.bytes))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreservedItem {
    pub label: String,
    pub path: Option<String>,
    pub count: Option<usize>,
    pub bytes: u64,
    /// ok | partial | missing | none
    pub state: String,
    pub note: Option<String>,
}

/// The "what was preserved" checklist for one file (paths relative to the file folder).
pub fn preserved(st: &FileState, plan: Option<&FilePlan>) -> Vec<PreservedItem> {
    let mut out = Vec::new();
    let has = |p: &str| st.files.contains_key(p);
    let issue_for = |step: &str| st.issues.iter().filter(|i| i.step == step && i.severity >= Severity::Warning).map(|i| i.title.clone()).next();

    let (doc_state, doc_path, doc_bytes) = if has("document.json") {
        ("ok", Some("document.json".to_string()), st.files["document.json"].bytes)
    } else if st.files.keys().any(|k| k.starts_with("document-pages/")) {
        let (_, b) = count_files(st, "document-pages/", None);
        ("ok", Some("document-pages".to_string()), b)
    } else {
        ("missing", None, 0)
    };
    out.push(PreservedItem {
        label: "Complete design data".into(),
        path: doc_path,
        count: None,
        bytes: doc_bytes,
        state: doc_state.into(),
        note: match st.doc_mode.as_deref() {
            Some("paged") => Some("Very large file: saved page by page.".into()),
            Some("no-geometry") => Some("Very large file: saved without vector path data (SVG exports keep the shapes).".into()),
            _ => issue_for("document"),
        },
    });

    let screens = plan.map(|p| p.screen_count()).unwrap_or(st.counts.screens);
    let (png_n, png_b) = count_files(st, "pages/", Some("render-png"));
    out.push(PreservedItem {
        label: "Screens as PNG".into(),
        path: Some("pages".into()),
        count: Some(png_n),
        bytes: png_b,
        state: if screens == 0 { "none".into() } else if png_n >= screens { "ok".into() } else if png_n > 0 { "partial".into() } else { "missing".into() },
        note: issue_for("renders").or_else(|| (screens > png_n).then(|| format!("{} of {} screens have pictures.", png_n, screens))),
    });
    let (pdf_n, pdf_b) = count_files(st, "pages/", Some("page-pdf"));
    let (prev_n, prev_b) = count_files(st, "pages/", Some("page-preview"));
    out.push(PreservedItem {
        label: "Page previews and PDFs".into(),
        path: Some("pages".into()),
        count: Some(pdf_n + prev_n),
        bytes: pdf_b + prev_b,
        state: if pdf_n + prev_n > 0 { "ok".into() } else { "none".into() },
        note: issue_for("previews"),
    });
    let (svg_n, svg_b) = st.files.iter().filter(|(_, r)| r.kind == "render-svg").fold((0, 0u64), |(n, b), (_, r)| (n + 1, b + r.bytes));
    out.push(PreservedItem {
        label: "Components and vector art as SVG".into(),
        path: Some("assets/svg".into()),
        count: Some(svg_n),
        bytes: svg_b,
        state: if svg_n > 0 { "ok".into() } else { "none".into() },
        note: None,
    });
    let (img_n, img_b) = count_files(st, "assets/images/", Some("image"));
    let wanted = plan.map(|p| p.image_refs.len()).unwrap_or(img_n);
    out.push(PreservedItem {
        label: "Original images".into(),
        path: Some("assets/images".into()),
        count: Some(img_n),
        bytes: img_b,
        state: if wanted == 0 && img_n == 0 { "none".into() } else if img_n >= wanted { "ok".into() } else { "partial".into() },
        note: issue_for("images"),
    });
    out.push(PreservedItem {
        label: "Comments".into(),
        path: has("comments/comments.json").then(|| "comments".into()),
        count: Some(st.counts.comments),
        bytes: count_files(st, "comments/", None).1,
        state: if has("comments/comments.json") { "ok".into() } else { "missing".into() },
        note: issue_for("comments"),
    });
    out.push(PreservedItem {
        label: "Version history".into(),
        path: has("versions/versions.json").then(|| "versions".into()),
        count: Some(st.counts.versions),
        bytes: count_files(st, "versions/", None).1,
        state: if has("versions/versions.json") { "ok".into() } else { "missing".into() },
        note: issue_for("versions").or_else(|| (st.counts.named_versions > 0).then(|| format!("{} named versions", st.counts.named_versions))),
    });
    if !st.branches.is_empty() {
        let ok = st.branches.iter().filter(|b| b.status == "complete").count();
        out.push(PreservedItem {
            label: "Branches".into(),
            path: Some("branches".into()),
            count: Some(st.branches.len()),
            bytes: count_files(st, "branches/", None).1,
            state: if ok == st.branches.len() { "ok".into() } else { "partial".into() },
            note: Some("Design data and preview for each branch.".into()),
        });
    }
    out.push(PreservedItem {
        label: "File metadata and IDs".into(),
        path: Some("metadata.json".into()),
        count: None,
        bytes: st.files.get("metadata.json").map(|r| r.bytes).unwrap_or(0),
        state: "ok".into(),
        note: None,
    });
    let native = st.native.as_ref();
    out.push(PreservedItem {
        label: format!("Native .{} file", native.map(|n| n.ext.as_str()).unwrap_or("fig")),
        path: native.and_then(|n| n.path.clone()),
        count: None,
        bytes: native.and_then(|n| n.path.as_ref()).and_then(|p| st.files.get(p)).map(|r| r.bytes).unwrap_or(0),
        state: if native.map(|n| n.status == "saved").unwrap_or(false) { "ok".into() } else { "missing".into() },
        note: (!native.map(|n| n.status == "saved").unwrap_or(false)).then(|| "Manual backup required: Figma doesn't let apps download it.".into()),
    });
    out
}

pub fn file_metadata(st: &FileState, plan: Option<&FilePlan>, generator: &str) -> Value {
    let doc = st.doc.as_ref();
    json!({
        "archivedBy": generator,
        "archivedAt": st.archived_at,
        "firstArchivedAt": st.first_archived_at,
        "status": match st.status { FileStatus::Complete => "complete", FileStatus::Partial => "partial", FileStatus::Failed => "failed", FileStatus::Pending => "pending" },
        "figma": {
            "fileKey": st.key,
            "name": st.name,
            "url": st.url,
            "editorType": st.editor_type,
            "version": st.version,
            "lastModified": st.last_modified,
            "team": { "id": st.team_id, "name": st.team_name },
            "folder": { "id": st.folder_id, "path": st.folder_path },
            "creator": st.meta.as_ref().and_then(|m| m.creator.clone()),
            "lastTouchedBy": st.meta.as_ref().and_then(|m| m.last_touched_by.clone()),
            "role": doc.and_then(|d| d.role.clone()).or_else(|| st.meta.as_ref().and_then(|m| m.role.clone())),
            "linkAccess": doc.and_then(|d| d.link_access.clone()).or_else(|| st.meta.as_ref().and_then(|m| m.link_access.clone())),
            "mainFileKey": doc.and_then(|d| d.main_file_key.clone()),
            "schemaVersion": doc.and_then(|d| d.schema_version),
            "thumbnailUrl": st.thumbnail_url,
            "branches": st.branches.iter().map(|b| json!({"key": b.key, "name": b.name, "lastModified": b.last_modified, "folder": b.folder})).collect::<Vec<_>>(),
        },
        "figmaMeta": st.meta_raw,
        "archive": {
            "folder": st.folder,
            "documentMode": st.doc_mode,
            "counts": st.counts,
            "pages": plan.map(|p| p.pages.iter().map(|pg| json!({"id": pg.id, "name": pg.name, "folder": pg.folder, "screens": pg.screens.len()})).collect::<Vec<_>>()),
            "preserved": preserved(st, plan),
            "issues": st.issues,
            "native": st.native,
            "removedFromFigma": st.removed_from_figma,
        }
    })
}

pub fn file_readme(st: &FileState, plan: Option<&FilePlan>) -> String {
    let mut s = String::new();
    s.push_str(&format!("{}\n{}\n\n", st.name, "=".repeat(st.name.chars().count().clamp(3, 60))));
    s.push_str(&format!(
        "{} archived by Bigma on {}.\n\n",
        product_name(st.editor_type.as_deref()),
        date_only(st.archived_at.as_deref())
    ));
    if let Some(u) = &st.url {
        s.push_str(&format!("Original:       {u}\n"));
    }
    let place: Vec<String> = st.team_name.iter().cloned().chain(st.folder_path.iter().cloned()).collect();
    if !place.is_empty() {
        s.push_str(&format!("Location:       {}\n", place.join(" / ")));
    }
    s.push_str(&format!("Last edited:    {}", date_only(st.last_modified.as_deref())));
    if let Some(by) = st.meta.as_ref().and_then(|m| m.last_touched_by.clone()) {
        s.push_str(&format!(" by {by}"));
    }
    s.push('\n');
    if let Some(c) = st.meta.as_ref().and_then(|m| m.creator.clone()) {
        s.push_str(&format!("Created by:     {c}\n"));
    }
    s.push_str(&format!("Figma file key: {}\n", st.key));
    if let Some(v) = &st.version {
        s.push_str(&format!("Figma version:  {v}\n"));
    }
    if st.removed_from_figma {
        s.push_str("\nThis file was no longer found in Figma during the last scan. This archived copy was kept as is.\n");
    }

    s.push_str("\nWhat's in this folder\n---------------------\n");
    let line = |s: &mut String, name: &str, what: String| s.push_str(&format!("  {:<20} {}\n", name, what));
    let pages = plan.map(|p| p.pages.len()).unwrap_or(st.counts.pages);
    if st.files.contains_key("document.json") {
        line(&mut s, "document.json", "The complete design data from Figma's API: every layer, text, style and component.".into());
    }
    if st.files.keys().any(|k| k.starts_with("document-pages/")) {
        line(&mut s, "document-pages/", "The design data, one file per page (the file was too large to download in one piece).".into());
    }
    if st.files.keys().any(|k| k.starts_with("preview.")) {
        line(&mut s, "preview.png", "Figma's own thumbnail of the file.".into());
    }
    if pages > 0 {
        line(&mut s, "pages/", format!("{}. Each has preview.png (the whole page), overview.pdf (every screen) and frames/ (each screen as PNG, plus SVG for vector art).", plural(pages, "page folder", "page folders")));
    }
    if st.counts.images > 0 {
        line(&mut s, "assets/images/", format!("{} used in the design, in their original format.", plural(st.counts.images, "original image", "original images")));
    }
    if st.counts.svgs > 0 {
        line(&mut s, "assets/svg/", format!("{} (components, icons and vector artwork).", plural(st.counts.svgs, "SVG file", "SVG files")));
    }
    if st.files.contains_key("versions/versions.json") {
        line(&mut s, "versions/", format!("Version history: {}, {} named.", plural(st.counts.versions, "version", "versions"), st.counts.named_versions));
    }
    if st.files.contains_key("comments/comments.json") {
        line(&mut s, "comments/", format!("{} as comments.json and a readable comments.html.", plural(st.counts.comments, "comment", "comments")));
    }
    if !st.branches.is_empty() {
        line(&mut s, "branches/", format!("{}, each with its own design data and preview.", plural(st.branches.len(), "branch", "branches")));
    }
    line(&mut s, "metadata.json", "Everything Figma reports about this file, with all IDs.".into());
    line(&mut s, "checksums.sha256", "SHA-256 of every file here. Check with: shasum -a 256 -c checksums.sha256".into());

    s.push_str("\nNot included\n------------\n");
    let ext = native_ext(st.editor_type.as_deref());
    match &st.native {
        Some(n) if n.status == "saved" => s.push_str(&format!("  Nothing. The native .{ext} file was added by hand: {}\n", n.path.clone().unwrap_or_default())),
        _ => s.push_str(&format!(
            "  The native .{ext} file (manual backup required). Figma doesn't let apps download it.\n  To keep an editable copy: open the file in Figma → Main menu → File → Save local copy,\n  then drop the downloaded file onto Bigma (or put it in this folder).\n"
        )),
    }
    let problems: Vec<_> = st.issues.iter().filter(|i| i.severity >= Severity::Warning).collect();
    if !problems.is_empty() {
        s.push_str("\nProblems\n--------\n");
        for i in problems {
            s.push_str(&format!("  • {}\n    {}\n", i.title, i.detail));
        }
    }
    s
}

/// Figma reports reactions as shortcodes (":+1:"); show the common ones as emoji.
fn emoji(code: &str) -> String {
    match code {
        ":+1:" | ":thumbsup:" => "👍",
        ":-1:" => "👎",
        ":heart:" => "❤️",
        ":tada:" => "🎉",
        ":fire:" => "🔥",
        ":eyes:" => "👀",
        ":joy:" => "😂",
        ":smile:" => "😄",
        ":clap:" => "👏",
        ":rocket:" => "🚀",
        ":100:" => "💯",
        ":pray:" => "🙏",
        ":thinking_face:" => "🤔",
        ":white_check_mark:" => "✅",
        ":raised_hands:" => "🙌",
        ":sparkles:" => "✨",
        other => other,
    }
    .to_string()
}

/// Render comments (Figma's JSON) as a small, printable, self-contained HTML page.
pub fn comments_html(file_name: &str, url: Option<&str>, comments: &Value) -> (String, usize) {
    let list: Vec<&Value> = comments.get("comments").and_then(Value::as_array).map(|a| a.iter().collect()).unwrap_or_default();
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let str_of = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let who = |v: &Value| v.get("user").and_then(|u| u.get("handle")).and_then(Value::as_str).unwrap_or("Someone").to_string();
    let when = |v: &Value| {
        let raw = str_of(v, "created_at");
        chrono::DateTime::parse_from_rfc3339(&raw).map(|d| d.format("%-d %b %Y, %H:%M").to_string()).unwrap_or(raw)
    };
    let mut roots: Vec<&Value> = list.iter().copied().filter(|c| c.get("parent_id").and_then(Value::as_str).map(|p| p.is_empty()).unwrap_or(true)).collect();
    roots.sort_by(|a, b| str_of(b, "created_at").cmp(&str_of(a, "created_at")));
    let mut body = String::new();
    for r in &roots {
        let id = str_of(r, "id");
        let mut thread: Vec<&Value> = vec![r];
        let mut replies: Vec<&Value> = list.iter().copied().filter(|c| c.get("parent_id").and_then(Value::as_str) == Some(id.as_str())).collect();
        replies.sort_by(|a, b| str_of(a, "created_at").cmp(&str_of(b, "created_at")));
        thread.extend(replies);
        let resolved = r.get("resolved_at").and_then(Value::as_str).is_some_and(|s| !s.is_empty());
        body.push_str("<section class=\"thread\">");
        if resolved {
            body.push_str("<span class=\"resolved\">Resolved</span>");
        }
        for c in thread {
            let reactions: Vec<String> = c
                .get("reactions")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|x| x.get("emoji").and_then(Value::as_str).map(emoji)).collect())
                .unwrap_or_default();
            body.push_str(&format!(
                "<div class=\"c\"><div class=\"h\"><b>{}</b> <time>{}</time></div><div class=\"m\">{}</div>{}</div>",
                esc(&who(c)),
                esc(&when(c)),
                esc(&str_of(c, "message")),
                if reactions.is_empty() { String::new() } else { format!("<div class=\"r\">{}</div>", esc(&reactions.join(" "))) }
            ));
        }
        body.push_str("</section>");
    }
    if roots.is_empty() {
        body.push_str("<p class=\"empty\">No comments on this file.</p>");
    }
    let html = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>Comments — {title}</title>\
<style>body{{font:15px/1.5 -apple-system,BlinkMacSystemFont,'Segoe UI',system-ui,sans-serif;max-width:760px;margin:40px auto;padding:0 20px;color:#111;background:#e3e3e3}}\
h1{{font-weight:600;letter-spacing:-.03em;margin:0 0 4px}}.sub{{color:#545454;margin-bottom:28px;padding-bottom:14px;border-bottom:1px solid #111}}\
.thread{{background:#f4f4f4;border:1px solid #cbcbcb;border-radius:8px;padding:14px 16px;margin:0 0 14px;position:relative}}\
.c+.c{{border-top:1px solid #cbcbcb;margin-top:10px;padding-top:10px}}.h time{{color:#737373;font-size:13px;margin-left:6px}}\
.m{{white-space:pre-wrap;overflow-wrap:anywhere}}.r{{color:#545454;font-size:13px;margin-top:4px}}\
.resolved{{position:absolute;right:14px;top:12px;font-size:11px;font-weight:600;text-transform:uppercase;letter-spacing:.06em;color:#0a3cff;background:#d3ddff;border-radius:4px;padding:2px 7px}}\
.empty{{color:#545454}}@media(prefers-color-scheme:dark){{body{{background:#1a1a1a;color:#f0f0f0}}.thread{{background:#232323;border-color:#333}}.c+.c{{border-color:#333}}.sub,.r{{color:#a8a8a8}}.sub{{border-color:#e8e8e8}}.resolved{{color:#7d98ff;background:#1c2758}}}}\
@media print{{body{{background:#fff}}.thread{{break-inside:avoid}}}}</style></head><body>\
<h1>{title}</h1><div class=\"sub\">{count} comments{link} · saved by Bigma on {date}</div>{body}</body></html>",
        title = esc(file_name),
        count = list.len(),
        link = url.map(|u| format!(" · <a href=\"{}\">open in Figma</a>", esc(u))).unwrap_or_default(),
        date = chrono::Utc::now().format("%-d %B %Y"),
        body = body
    );
    (html, list.len())
}

/// `checksums.sha256` in the format `shasum -a 256 -c` understands.
pub fn checksums(st: &FileState) -> String {
    let mut s = String::new();
    for (path, rec) in &st.files {
        if path == "checksums.sha256" {
            continue;
        }
        s.push_str(&format!("{}  {}\n", rec.sha256, path));
    }
    s
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Totals {
    pub files: usize,
    pub complete: usize,
    pub partial: usize,
    pub failed: usize,
    pub pending: usize,
    pub removed: usize,
    pub documents: usize,
    pub pages: usize,
    pub screens: usize,
    pub svgs: usize,
    pub pdfs: usize,
    pub images: usize,
    pub comments: usize,
    pub versions: usize,
    pub branches: usize,
    pub native_saved: usize,
    pub bytes: u64,
}

pub fn totals(files: &[FileState]) -> Totals {
    let mut t = Totals { files: files.len(), ..Default::default() };
    for f in files {
        match f.status {
            FileStatus::Complete => t.complete += 1,
            FileStatus::Partial => t.partial += 1,
            FileStatus::Failed => t.failed += 1,
            FileStatus::Pending => t.pending += 1,
        }
        if f.removed_from_figma {
            t.removed += 1;
        }
        if f.files.contains_key("document.json") || f.files.keys().any(|k| k.starts_with("document-pages/")) {
            t.documents += 1;
        }
        t.pages += f.counts.pages;
        t.screens += f.counts.screens_rendered;
        t.svgs += f.counts.svgs;
        t.pdfs += f.counts.pdfs;
        t.images += f.counts.images;
        t.comments += f.counts.comments;
        t.versions += f.counts.versions;
        t.branches += f.counts.branches;
        if f.native.as_ref().map(|n| n.status == "saved").unwrap_or(false) {
            t.native_saved += 1;
        }
        t.bytes += f.total_bytes();
    }
    t
}

pub fn manifest(ast: &ArchiveState, files: &[FileState], generator: &str) -> Value {
    let t = totals(files);
    json!({
        "format": "bigma.figma-archive",
        "formatVersion": crate::store::FORMAT_VERSION,
        "generator": generator,
        "createdAt": ast.created_at,
        "updatedAt": now_iso(),
        "lastSuccessfulArchiveAt": ast.last_successful_archive_at,
        "lastRun": ast.last_run,
        "verification": ast.verification.as_ref().map(|v| json!({"status": v.status, "at": v.at, "filesChecked": v.files_checked, "itemsChecked": v.items_checked, "problems": v.problems, "details": v.details})),
        "account": ast.account,
        "sources": ast.sources,
        "totals": t,
        "teams": ast.teams.values().collect::<Vec<_>>(),
        "folders": ast.folders.values().collect::<Vec<_>>(),
        "files": files.iter().map(|f| json!({
            "key": f.key,
            "name": f.name,
            "editorType": f.editor_type,
            "url": f.url,
            "team": { "id": f.team_id, "name": f.team_name },
            "folderId": f.folder_id,
            "folderPath": f.folder_path,
            "localPath": f.folder,
            "status": match f.status { FileStatus::Complete => "complete", FileStatus::Partial => "partial", FileStatus::Failed => "failed", FileStatus::Pending => "pending" },
            "figmaVersion": f.version,
            "lastModified": f.last_modified,
            "archivedAt": f.archived_at,
            "firstArchivedAt": f.first_archived_at,
            "removedFromFigma": f.removed_from_figma,
            "documentMode": f.doc_mode,
            "counts": f.counts,
            "bytes": f.total_bytes(),
            "items": f.files.len(),
            "documentSha256": f.files.get("document.json").map(|r| r.sha256.clone()),
            "checksumsFile": format!("{}/checksums.sha256", f.folder),
            "failedExports": f.renders.iter().filter(|(_, r)| r.failed.is_some()).map(|(id, r)| json!({"nodeId": id, "reason": r.failed})).collect::<Vec<_>>(),
            "issues": f.issues.iter().map(|i| json!({"severity": i.severity, "code": i.code, "title": i.title, "detail": i.detail})).collect::<Vec<_>>(),
            "native": f.native,
        })).collect::<Vec<_>>(),
        "limitations": LIMITATIONS.iter().map(|(title, detail)| json!({"title": title, "detail": detail})).collect::<Vec<_>>(),
        "notes": ast.notes,
    })
}

pub fn root_readme(ast: &ArchiveState, files: &[FileState]) -> String {
    let t = totals(files);
    let mut s = String::new();
    s.push_str("FIGMA ARCHIVE\n=============\n\n");
    s.push_str("This folder is a complete, offline archive of a Figma account, made with Bigma.\n");
    s.push_str("It works without Figma, without Bigma, and without an internet connection.\n\n");
    s.push_str("Start here: open index.html in any web browser to browse everything visually.\n\n");
    if let Some(a) = &ast.account {
        s.push_str(&format!("Account:        {}{}\n", a.handle, a.email.as_ref().map(|e| format!(" <{e}>")).unwrap_or_default()));
    }
    s.push_str(&format!("Last updated:   {}\n", date_only(ast.last_successful_archive_at.as_deref().or(Some(&now_iso())))));
    match &ast.verification {
        Some(v) if v.status == "verified" => s.push_str(&format!("Verified:       {} — every file present, non-empty and matching its checksum\n", date_only(Some(&v.at)))),
        Some(v) => s.push_str(&format!("Verified:       {} — {} problem(s) found (see below)\n", date_only(Some(&v.at)), v.problems)),
        None => s.push_str("Verified:       not yet\n"),
    }
    s.push_str(&format!(
        "\n{} files · {} completely archived · {} partially · {} not archived\n{} screens · {} original images · {} comments · {} versions · {}\n",
        t.files,
        t.complete,
        t.partial,
        t.failed,
        t.screens,
        t.images,
        t.comments,
        t.versions,
        human_bytes(t.bytes)
    ));
    s.push_str("\nHow it's organized\n------------------\n");
    s.push_str("  <Team>/<Folder>/<Subfolder>/<File>/   one folder per Figma file, named like in Figma\n");
    s.push_str("  Drafts & Other Files/                 files added by link (drafts, shared files)\n");
    s.push_str("  index.html                            the visual archive browser\n");
    s.push_str("  manifest.json                         machine-readable index: every file, its Figma IDs, status and checksums\n");
    s.push_str("  _browser/                             data and thumbnails used by index.html\n");
    s.push_str("  .bigma/                               Bigma's working state (safe to ignore; needed for updates)\n");
    s.push_str("\nInside each file folder: README.txt, metadata.json, document.json (the full design data),\n");
    s.push_str("pages/ (screens as PNG, page previews and PDFs), assets/ (original images, SVGs),\n");
    s.push_str("versions/, comments/, and checksums.sha256.\n");
    s.push_str("\nWhat Figma's API can't provide\n------------------------------\n");
    for (title, detail) in LIMITATIONS {
        s.push_str(&format!("  • {title}\n    {detail}\n"));
    }
    let bad: Vec<&FileState> = files.iter().filter(|f| matches!(f.status, FileStatus::Partial | FileStatus::Failed)).collect();
    if !bad.is_empty() {
        s.push_str("\nFiles with problems\n-------------------\n");
        for f in bad {
            s.push_str(&format!("  • {} ({})\n", f.name, f.folder));
            for i in f.issues.iter().filter(|i| i.severity >= Severity::Warning) {
                s.push_str(&format!("      {} — {}\n", i.title, i.detail));
            }
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_page_escapes_and_threads() {
        let v = json!({"comments": [
            {"id": "1", "message": "<script>alert(1)</script> nice", "created_at": "2023-01-02T10:00:00Z", "user": {"handle": "Ada"}, "resolved_at": "2023-01-03T00:00:00Z"},
            {"id": "2", "parent_id": "1", "message": "thanks", "created_at": "2023-01-02T11:00:00Z", "user": {"handle": "Grace"}, "reactions": [{"emoji": "🎉"}]}
        ]});
        let (html, n) = comments_html("Main <App>", Some("https://www.figma.com/design/K"), &v);
        assert_eq!(n, 2);
        assert!(!html.contains("<script>alert"));
        assert!(html.contains("&lt;script&gt;"));
        assert!(html.contains("Resolved"));
        assert!(html.contains("🎉"));
        assert!(html.contains("Main &lt;App&gt;"));
    }

    #[test]
    fn readme_mentions_native_backup() {
        let st = FileState { key: "K".into(), name: "Main App".into(), editor_type: Some("figjam".into()), ..Default::default() };
        let r = file_readme(&st, None);
        assert!(r.contains(".jam"));
        assert!(r.contains("Save local copy"));
    }
}
