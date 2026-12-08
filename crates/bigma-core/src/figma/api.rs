//! Typed wrappers for the handful of official endpoints Bigma uses.
//! Raw bodies are returned alongside parsed values wherever the archive keeps
//! the original response on disk.

use super::client::{ApiError, FigmaClient, Saved};
use super::ratelimit::Tier;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

// Rate-limit tier of each endpoint (per Figma's rate limit documentation).
pub const TIER_ME: Tier = Tier::T3;
pub const TIER_FOLDERS: Tier = Tier::T2;
pub const TIER_TEAM_PROJECTS: Tier = Tier::T2;
pub const TIER_PROJECT_FILES: Tier = Tier::T2;
pub const TIER_FILE: Tier = Tier::T1;
pub const TIER_FILE_NODES: Tier = Tier::T1;
pub const TIER_RENDER: Tier = Tier::T1;
pub const TIER_IMAGE_FILLS: Tier = Tier::T2;
pub const TIER_FILE_META: Tier = Tier::T3;
pub const TIER_VERSIONS: Tier = Tier::T2;
pub const TIER_COMMENTS: Tier = Tier::T2;
pub const TIER_LIBRARY: Tier = Tier::T3;
pub const TIER_DEV_RESOURCES: Tier = Tier::T3;
pub const TIER_VARIABLES: Tier = Tier::T2;

fn id_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::String(s) => s,
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    })
}

fn opt_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::String(s) if !s.is_empty() => Some(s),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    })
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct User {
    #[serde(default, deserialize_with = "id_string")]
    pub id: String,
    #[serde(default)]
    pub handle: String,
    #[serde(default, deserialize_with = "opt_string")]
    pub email: Option<String>,
    #[serde(default, deserialize_with = "opt_string")]
    pub img_url: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProjectRef {
    #[serde(deserialize_with = "id_string")]
    pub id: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct FolderRef {
    #[serde(deserialize_with = "id_string")]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default, alias = "parentFolderId", alias = "parent_id", deserialize_with = "opt_string")]
    pub parent_folder_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct BranchSummary {
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub name: String,
    #[serde(default, alias = "thumbnailUrl", deserialize_with = "opt_string")]
    pub thumbnail_url: Option<String>,
    #[serde(default, alias = "lastModified", alias = "last_touched_at", alias = "updated_at", deserialize_with = "opt_string")]
    pub last_modified: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct FileSummary {
    pub key: String,
    #[serde(default)]
    pub name: String,
    #[serde(default, alias = "thumbnailUrl", deserialize_with = "opt_string")]
    pub thumbnail_url: Option<String>,
    #[serde(default, alias = "lastModified", alias = "last_touched_at", alias = "updated_at", deserialize_with = "opt_string")]
    pub last_modified: Option<String>,
    #[serde(default)]
    pub branches: Vec<BranchSummary>,
}

pub async fn me(c: &FigmaClient, cancel: &CancellationToken) -> Result<User, ApiError> {
    let v = c.get_json(TIER_ME, "/v1/me", &[], cancel).await?;
    serde_json::from_value(v).map_err(|e| ApiError::Http { status: 200, message: format!("unexpected /v1/me response: {e}") })
}

/// Every page of a listing: follows `pagination.next_page` / `next_page` URLs
/// and `cursor`-style continuations, collecting the array under `key`.
/// Returns (the first page's `name`, all items).
async fn list_all(c: &FigmaClient, tier: Tier, path: &str, base_query: &[(&str, String)], key: &str, cancel: &CancellationToken) -> Result<(Option<String>, Vec<Value>), ApiError> {
    let mut query: Vec<(String, String)> = base_query.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
    let mut items = Vec::new();
    let mut name = None;
    let mut seen_cursors = std::collections::HashSet::new();
    for _ in 0..500 {
        let q: Vec<(&str, String)> = query.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        let v = c.get_json(tier, path, &q, cancel).await?;
        debug_log(path, &v);
        if name.is_none() {
            name = v.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()).map(str::to_string);
        }
        let batch = v.get(key).or_else(|| v.get("meta").and_then(|m| m.get(key))).and_then(Value::as_array).cloned().unwrap_or_default();
        let n = batch.len();
        items.extend(batch);
        let pag = v.get("pagination").or_else(|| v.get("meta").and_then(|m| m.get("pagination")));
        let next_url = pag.and_then(|p| p.get("next_page")).or_else(|| v.get("next_page")).and_then(Value::as_str).filter(|s| !s.is_empty());
        let cursor = pag
            .and_then(|p| p.get("next_cursor").or_else(|| p.get("cursor")).or_else(|| p.get("after")))
            .or_else(|| v.get("next_cursor").or_else(|| v.get("cursor")).or_else(|| v.get("meta").and_then(|m| m.get("cursor"))))
            .and_then(|x| match x {
                Value::String(s) if !s.is_empty() => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                Value::Object(o) => o.get("after").and_then(|a| a.as_str().map(str::to_string).or_else(|| a.as_i64().map(|i| i.to_string()))),
                _ => None,
            });
        if n == 0 {
            break;
        }
        if let Some(url) = next_url {
            match query_of(url) {
                Some(q) if seen_cursors.insert(url.to_string()) => query = q,
                _ => break,
            }
        } else if let Some(cur) = cursor {
            if !seen_cursors.insert(cur.clone()) {
                break;
            }
            query.retain(|(k, _)| k != "cursor" && k != "after");
            query.push(("cursor".into(), cur));
        } else {
            break;
        }
    }
    Ok((name, items))
}

/// Raw listing responses (never the token) for diagnosing what Figma returned.
static DEBUG_LOG: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);

pub fn set_debug_log(path: Option<std::path::PathBuf>) {
    if let Some(p) = &path {
        let _ = std::fs::remove_file(p);
    }
    *DEBUG_LOG.lock().unwrap() = path;
}

fn debug_log(path: &str, v: &Value) {
    let Some(file) = DEBUG_LOG.lock().unwrap().clone() else { return };
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
        let mut body = v.to_string();
        if body.len() > 20000 {
            body.truncate(20000);
        }
        let _ = writeln!(f, "GET {path}\n{body}\n");
    }
}

fn parse_items<T: serde::de::DeserializeOwned>(items: Vec<Value>) -> Vec<T> {
    items.into_iter().filter_map(|i| serde_json::from_value(i).ok()).collect()
}

/// GET /v2/teams/:team_id/folders → (team name, folders)
pub async fn team_folders(c: &FigmaClient, team_id: &str, cancel: &CancellationToken) -> Result<(Option<String>, Vec<FolderRef>), ApiError> {
    let (name, items) = list_all(c, TIER_FOLDERS, &format!("/v2/teams/{}/folders", enc(team_id)), &[], "folders", cancel).await?;
    Ok((name, parse_items(items)))
}

/// GET /v2/folders/:folder_id/folders → direct subfolders
pub async fn subfolders(c: &FigmaClient, folder_id: &str, cancel: &CancellationToken) -> Result<Vec<FolderRef>, ApiError> {
    let (_, items) = list_all(c, TIER_FOLDERS, &format!("/v2/folders/{}/folders", enc(folder_id)), &[], "folders", cancel).await?;
    Ok(parse_items(items))
}

/// GET /v2/folders/:folder_id/files?branch_data=true → (folder name, files directly inside)
pub async fn folder_files(c: &FigmaClient, folder_id: &str, cancel: &CancellationToken) -> Result<(Option<String>, Vec<FileSummary>), ApiError> {
    let (name, items) = list_all(c, TIER_FOLDERS, &format!("/v2/folders/{}/files", enc(folder_id)), &[("branch_data", "true".into())], "files", cancel).await?;
    Ok((name, parse_items(items)))
}

/// Legacy (deprecated 2026-08-10): GET /v1/teams/:team_id/projects → (team name, projects)
pub async fn team_projects(c: &FigmaClient, team_id: &str, cancel: &CancellationToken) -> Result<(Option<String>, Vec<ProjectRef>), ApiError> {
    let (name, items) = list_all(c, TIER_TEAM_PROJECTS, &format!("/v1/teams/{}/projects", enc(team_id)), &[], "projects", cancel).await?;
    Ok((name, parse_items(items)))
}

/// Legacy: GET /v1/projects/:project_id/files?branch_data=true → (project name, files)
pub async fn project_files(c: &FigmaClient, project_id: &str, cancel: &CancellationToken) -> Result<(Option<String>, Vec<FileSummary>), ApiError> {
    let (name, items) = list_all(c, TIER_PROJECT_FILES, &format!("/v1/projects/{}/files", enc(project_id)), &[("branch_data", "true".into())], "files", cancel).await?;
    Ok((name, parse_items(items)))
}

/// File metadata from GET /v1/files/:key/meta, normalized.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FileMeta {
    pub name: Option<String>,
    pub folder_name: Option<String>,
    pub last_touched_at: Option<String>,
    pub creator: Option<String>,
    pub last_touched_by: Option<String>,
    pub thumbnail_url: Option<String>,
    pub editor_type: Option<String>,
    pub role: Option<String>,
    pub link_access: Option<String>,
    pub url: Option<String>,
    pub version: Option<String>,
}

fn user_label(v: Option<&Value>) -> Option<String> {
    let v = v?;
    let handle = v.get("handle").and_then(Value::as_str).filter(|s| !s.is_empty());
    let email = v.get("email").and_then(Value::as_str).filter(|s| !s.is_empty());
    handle.or(email).map(str::to_string)
}

impl FileMeta {
    pub fn from_value(v: &Value) -> FileMeta {
        // The endpoint wraps everything in {"file": {...}}; accept either shape.
        let f = v.get("file").unwrap_or(v);
        let s = |k: &str| f.get(k).and_then(|x| match x {
            Value::String(s) if !s.is_empty() => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        });
        FileMeta {
            name: s("name"),
            folder_name: s("folder_name"),
            last_touched_at: s("last_touched_at"),
            creator: user_label(f.get("creator")),
            last_touched_by: user_label(f.get("last_touched_by")),
            thumbnail_url: s("thumbnail_url"),
            editor_type: s("editorType").or_else(|| s("editor_type")),
            role: s("role"),
            link_access: s("link_access"),
            url: s("url"),
            version: s("version"),
        }
    }
}

/// GET /v1/files/:key/meta → (raw body, parsed)
pub async fn file_meta(c: &FigmaClient, key: &str, cancel: &CancellationToken) -> Result<(Vec<u8>, FileMeta), ApiError> {
    let raw = c.get_bytes(TIER_FILE_META, &format!("/v1/files/{}/meta", enc(key)), &[], Duration::from_secs(90), cancel).await?;
    let v: Value = serde_json::from_slice(&raw).map_err(|e| ApiError::Http { status: 200, message: format!("unreadable metadata: {e}") })?;
    Ok((raw, FileMeta::from_value(&v)))
}

/// Stream the full document JSON for a file (optionally at a version) to `dest`.
pub async fn file_document_to(
    c: &FigmaClient,
    key: &str,
    version: Option<&str>,
    extra: &[(&str, String)],
    dest: &Path,
    cancel: &CancellationToken,
) -> Result<Saved, ApiError> {
    let mut q: Vec<(&str, String)> = vec![("branch_data", "true".into())];
    if let Some(v) = version {
        q.push(("version", v.to_string()));
    }
    q.extend(extra.iter().cloned());
    // Huge files can take many minutes to serialize on Figma's side.
    c.get_to_file(TIER_FILE, &format!("/v1/files/{}", enc(key)), &q, Duration::from_secs(20 * 60), dest, cancel).await
}

/// GET /v1/files/:key/nodes?ids=… streamed to `dest` (used for page-by-page fallback).
pub async fn file_nodes_to(c: &FigmaClient, key: &str, ids: &[String], dest: &Path, cancel: &CancellationToken) -> Result<Saved, ApiError> {
    let q = vec![("ids", ids.join(","))];
    c.get_to_file(TIER_FILE_NODES, &format!("/v1/files/{}/nodes", enc(key)), &q, Duration::from_secs(20 * 60), dest, cancel).await
}

/// GET /v1/files/:key?depth=… as raw bytes (small shallow views of huge files).
pub async fn file_shallow(c: &FigmaClient, key: &str, depth: u32, cancel: &CancellationToken) -> Result<Vec<u8>, ApiError> {
    let q = vec![("depth", depth.to_string()), ("branch_data", "true".into())];
    c.get_bytes(TIER_FILE, &format!("/v1/files/{}", enc(key)), &q, Duration::from_secs(10 * 60), cancel).await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderFormat {
    Png,
    Svg,
}

impl RenderFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            RenderFormat::Png => "png",
            RenderFormat::Svg => "svg",
        }
    }
}

/// GET /v1/images/:key — ask Figma to render nodes. Returns node id → URL
/// (None when Figma couldn't render that node).
pub async fn render(
    c: &FigmaClient,
    key: &str,
    ids: &[String],
    format: RenderFormat,
    scale: f64,
    cancel: &CancellationToken,
) -> Result<BTreeMap<String, Option<String>>, ApiError> {
    let mut q: Vec<(&str, String)> = vec![("ids", ids.join(",")), ("format", format.as_str().into())];
    match format {
        RenderFormat::Png => q.push(("scale", format!("{scale}"))),
        RenderFormat::Svg => {
            q.push(("svg_outline_text", "true".into()));
            q.push(("svg_include_id", "false".into()));
            q.push(("svg_simplify_stroke", "true".into()));
        }
    }
    let v = c.get_json_timeout(TIER_RENDER, &format!("/v1/images/{}", enc(key)), &q, Duration::from_secs(5 * 60), cancel).await?;
    if let Some(err) = v.get("err").and_then(Value::as_str) {
        if !err.is_empty() {
            return Err(ApiError::Http { status: 400, message: err.to_string() });
        }
    }
    let mut out = BTreeMap::new();
    if let Some(map) = v.get("images").and_then(Value::as_object) {
        for (id, url) in map {
            out.insert(id.clone(), url.as_str().filter(|u| !u.is_empty()).map(str::to_string));
        }
    }
    Ok(out)
}

/// GET /v1/files/:key/images — download links for every image fill.
pub async fn image_fills(c: &FigmaClient, key: &str, cancel: &CancellationToken) -> Result<BTreeMap<String, String>, ApiError> {
    let v = c.get_json(TIER_IMAGE_FILLS, &format!("/v1/files/{}/images", enc(key)), &[], cancel).await?;
    let mut out = BTreeMap::new();
    let images = v.get("meta").and_then(|m| m.get("images")).or_else(|| v.get("images")).and_then(Value::as_object);
    if let Some(map) = images {
        for (r, url) in map {
            if let Some(u) = url.as_str().filter(|u| !u.is_empty()) {
                out.insert(r.clone(), u.to_string());
            }
        }
    }
    Ok(out)
}

/// GET /v1/files/:key/versions, following `pagination.next_page` until the
/// end. Returns every version object exactly as Figma sent it.
pub async fn all_versions(c: &FigmaClient, key: &str, cancel: &CancellationToken) -> Result<Vec<Value>, ApiError> {
    let path = format!("/v1/files/{}/versions", enc(key));
    let mut query: Vec<(String, String)> = vec![("page_size".into(), "50".into())];
    let mut versions: Vec<Value> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for _ in 0..2000 {
        let q: Vec<(&str, String)> = query.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        let v = c.get_json(TIER_VERSIONS, &path, &q, cancel).await?;
        let batch: Vec<Value> = v.get("versions").and_then(Value::as_array).cloned().unwrap_or_default();
        let mut fresh = 0;
        for item in batch {
            let id = item.get("id").and_then(id_of);
            if id.as_ref().map(|i| seen.insert(i.clone())).unwrap_or(true) {
                versions.push(item);
                fresh += 1;
            }
        }
        let next = v.get("pagination").and_then(|p| p.get("next_page")).and_then(Value::as_str).filter(|s| !s.is_empty());
        match next.and_then(query_of) {
            Some(mut q) if fresh > 0 => {
                if !q.iter().any(|(k, _)| k == "page_size") {
                    q.push(("page_size".into(), "50".into()));
                }
                query = q;
            }
            _ => break,
        }
    }
    Ok(versions)
}

fn id_of(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Query parameters of a pagination URL (absolute or path-only).
fn query_of(next: &str) -> Option<Vec<(String, String)>> {
    let url = url::Url::parse(next).or_else(|_| url::Url::parse(&format!("https://api.figma.com{next}"))).ok()?;
    let q: Vec<(String, String)> = url.query_pairs().map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
    (!q.is_empty()).then_some(q)
}

/// GET /v1/files/:key/comments (raw body; parsed later for display).
pub async fn comments(c: &FigmaClient, key: &str, cancel: &CancellationToken) -> Result<Vec<u8>, ApiError> {
    c.get_bytes(TIER_COMMENTS, &format!("/v1/files/{}/comments", enc(key)), &[("as_md", "true".into())], Duration::from_secs(120), cancel).await
}

/// Opportunistic extras: published library items, dev resources, variables.
pub async fn raw_get(c: &FigmaClient, tier: Tier, path: &str, cancel: &CancellationToken) -> Result<Vec<u8>, ApiError> {
    c.get_bytes(tier, path, &[], Duration::from_secs(120), cancel).await
}

pub fn enc(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

impl FigmaClient {
    pub async fn get_json_timeout(
        &self,
        tier: Tier,
        path: &str,
        query: &[(&str, String)],
        timeout: Duration,
        cancel: &CancellationToken,
    ) -> Result<Value, ApiError> {
        let bytes = self.get_bytes(tier, path, query, timeout, cancel).await?;
        serde_json::from_slice(&bytes).map_err(|e| ApiError::Http { status: 200, message: format!("unreadable JSON from Figma: {e}") })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meta_normalizes() {
        let v: Value = serde_json::json!({"file": {"name": "Main App", "folder_name": "Product", "creator": {"handle": "Ada"}, "editorType": "figma", "version": 123, "url": "https://www.figma.com/design/K/Main-App"}});
        let m = FileMeta::from_value(&v);
        assert_eq!(m.name.as_deref(), Some("Main App"));
        assert_eq!(m.creator.as_deref(), Some("Ada"));
        assert_eq!(m.version.as_deref(), Some("123"));
        assert_eq!(m.editor_type.as_deref(), Some("figma"));
    }

    #[test]
    fn pagination_cursor() {
        let q = query_of("https://api.figma.com/v1/files/K/versions?page_size=50&before=12345").unwrap();
        assert!(q.contains(&("before".to_string(), "12345".to_string())));
        assert!(query_of("/v1/files/K/versions?after=9").unwrap().contains(&("after".to_string(), "9".to_string())));
        assert!(query_of("https://api.figma.com/v1/files/K/versions").is_none());
    }

    #[test]
    fn file_summary_is_lenient() {
        let v: Value = serde_json::json!({"key": "abc", "name": "X", "thumbnail_url": null, "last_modified": "2020-01-01T00:00:00Z", "branches": [{"key": "b", "name": "B"}]});
        let f: FileSummary = serde_json::from_value(v).unwrap();
        assert_eq!(f.branches.len(), 1);
        assert!(f.thumbnail_url.is_none());
    }
}
