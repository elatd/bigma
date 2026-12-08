//! A lean, typed view of Figma's file JSON — only the fields Bigma needs to
//! plan renders, name things and index text. The raw `document.json` on disk
//! is always the untouched API response; this is just how we read it.
//!
//! Parsing is deliberately forgiving: leaf fields that come back in an
//! unexpected shape are treated as absent instead of failing the whole file.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Read;

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
pub struct Rect {
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    #[serde(default)]
    pub width: f64,
    #[serde(default)]
    pub height: f64,
}

impl Rect {
    pub fn area(&self) -> f64 {
        self.width.max(0.0) * self.height.max(0.0)
    }
    pub fn max_edge(&self) -> f64 {
        self.width.max(self.height)
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
pub struct Color {
    #[serde(default)]
    pub r: f64,
    #[serde(default)]
    pub g: f64,
    #[serde(default)]
    pub b: f64,
    #[serde(default = "one")]
    pub a: f64,
}

fn one() -> f64 {
    1.0
}
fn yes() -> bool {
    true
}

impl Color {
    pub fn to_rgba8(self) -> [u8; 4] {
        let c = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        [c(self.r), c(self.g), c(self.b), c(self.a)]
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Paint {
    pub kind: String,
    pub image_ref: Option<String>,
    pub visible: bool,
}

#[derive(Debug, Deserialize)]
pub struct Node {
    #[serde(default, deserialize_with = "lenient_string")]
    pub id: String,
    #[serde(default, deserialize_with = "lenient_string")]
    pub name: String,
    #[serde(rename = "type", default, deserialize_with = "lenient_string")]
    pub kind: String,
    #[serde(default = "yes", deserialize_with = "lenient_bool")]
    pub visible: bool,
    #[serde(default)]
    pub children: Vec<Node>,
    #[serde(rename = "absoluteBoundingBox", default, deserialize_with = "lenient_opt")]
    pub bbox: Option<Rect>,
    #[serde(default, deserialize_with = "lenient_paints")]
    pub fills: Vec<Paint>,
    #[serde(default, deserialize_with = "lenient_paints")]
    pub strokes: Vec<Paint>,
    #[serde(default, deserialize_with = "lenient_paints")]
    pub background: Vec<Paint>,
    #[serde(rename = "backgroundColor", default, deserialize_with = "lenient_opt")]
    pub background_color: Option<Color>,
    #[serde(default, deserialize_with = "lenient_opt")]
    pub characters: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct ComponentInfo {
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchInfo {
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub name: String,
    #[serde(default, alias = "thumbnail_url")]
    pub thumbnail_url: Option<String>,
    #[serde(default, alias = "last_modified")]
    pub last_modified: Option<String>,
    #[serde(default, alias = "link_access")]
    pub link_access: Option<String>,
}

/// GET /v1/files/:key, minus everything Bigma doesn't need to plan the archive.
#[derive(Debug, Deserialize)]
pub struct FileDoc {
    #[serde(default, deserialize_with = "lenient_string")]
    pub name: String,
    #[serde(rename = "lastModified", default, deserialize_with = "lenient_opt")]
    pub last_modified: Option<String>,
    #[serde(rename = "editorType", default, deserialize_with = "lenient_opt")]
    pub editor_type: Option<String>,
    #[serde(rename = "thumbnailUrl", default, deserialize_with = "lenient_opt")]
    pub thumbnail_url: Option<String>,
    #[serde(default, deserialize_with = "lenient_opt")]
    pub version: Option<String>,
    #[serde(default, deserialize_with = "lenient_opt")]
    pub role: Option<String>,
    #[serde(rename = "linkAccess", default, deserialize_with = "lenient_opt")]
    pub link_access: Option<String>,
    #[serde(rename = "mainFileKey", default, deserialize_with = "lenient_opt")]
    pub main_file_key: Option<String>,
    #[serde(rename = "schemaVersion", default, deserialize_with = "lenient_opt")]
    pub schema_version: Option<u32>,
    #[serde(default, deserialize_with = "lenient_opt")]
    pub branches: Option<Vec<BranchInfo>>,
    pub document: Node,
    #[serde(default, deserialize_with = "lenient_opt")]
    pub components: Option<BTreeMap<String, ComponentInfo>>,
    #[serde(rename = "componentSets", default, deserialize_with = "lenient_opt")]
    pub component_sets: Option<BTreeMap<String, ComponentInfo>>,
}

fn lenient_string<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::String(s) => s,
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    })
}

fn lenient_bool<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(!matches!(Value::deserialize(d)?, Value::Bool(false)))
}

fn lenient_opt<'de, D: Deserializer<'de>, T: serde::de::DeserializeOwned>(d: D) -> Result<Option<T>, D::Error> {
    let v = Value::deserialize(d)?;
    if v.is_null() {
        return Ok(None);
    }
    Ok(serde_json::from_value(v).ok())
}

fn lenient_paints<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Paint>, D::Error> {
    let v = Value::deserialize(d)?;
    let Value::Array(items) = v else { return Ok(Vec::new()) };
    Ok(items
        .into_iter()
        .filter_map(|p| {
            let obj = p.as_object()?;
            Some(Paint {
                kind: obj.get("type").and_then(Value::as_str).unwrap_or("").to_string(),
                image_ref: obj
                    .get("imageRef")
                    .or_else(|| obj.get("gifRef"))
                    .and_then(Value::as_str)
                    .map(str::to_string),
                visible: obj.get("visible").and_then(Value::as_bool).unwrap_or(true),
            })
        })
        .collect())
}

/// Parse a (possibly enormous) file JSON from a reader. Runs on a dedicated
/// thread with a large stack because Figma trees can nest very deeply.
pub fn parse_file_doc<R: Read + Send + 'static>(reader: R) -> Result<FileDoc, String> {
    let handle = std::thread::Builder::new()
        .name("bigma-parse".into())
        .stack_size(256 * 1024 * 1024)
        .spawn(move || {
            let mut de = serde_json::Deserializer::from_reader(std::io::BufReader::with_capacity(1 << 20, reader));
            de.disable_recursion_limit();
            let doc = FileDoc::deserialize(&mut de).map_err(|e| e.to_string())?;
            Ok::<FileDoc, String>(doc)
        })
        .map_err(|e| e.to_string())?;
    handle.join().map_err(|_| "parser crashed".to_string())?
}

/// GET /v1/files/:key/nodes, typed the same lean way (for page-by-page downloads).
#[derive(Debug, Deserialize)]
pub struct NodesDoc {
    #[serde(default, deserialize_with = "lenient_string")]
    pub name: String,
    #[serde(rename = "lastModified", default, deserialize_with = "lenient_opt")]
    pub last_modified: Option<String>,
    #[serde(rename = "editorType", default, deserialize_with = "lenient_opt")]
    pub editor_type: Option<String>,
    #[serde(default, deserialize_with = "lenient_opt")]
    pub version: Option<String>,
    #[serde(default)]
    pub nodes: BTreeMap<String, Option<NodeEntry>>,
}

#[derive(Debug, Deserialize)]
pub struct NodeEntry {
    pub document: Node,
    #[serde(default, deserialize_with = "lenient_opt")]
    pub components: Option<BTreeMap<String, ComponentInfo>>,
    #[serde(rename = "componentSets", default, deserialize_with = "lenient_opt")]
    pub component_sets: Option<BTreeMap<String, ComponentInfo>>,
}

pub fn parse_nodes_doc<R: Read + Send + 'static>(reader: R) -> Result<NodesDoc, String> {
    let handle = std::thread::Builder::new()
        .name("bigma-parse".into())
        .stack_size(256 * 1024 * 1024)
        .spawn(move || {
            let mut de = serde_json::Deserializer::from_reader(std::io::BufReader::with_capacity(1 << 20, reader));
            de.disable_recursion_limit();
            NodesDoc::deserialize(&mut de).map_err(|e| e.to_string())
        })
        .map_err(|e| e.to_string())?;
    handle.join().map_err(|_| "parser crashed".to_string())?
}

impl Node {
    pub fn empty(id: &str, kind: &str, name: &str) -> Node {
        Node {
            id: id.into(),
            name: name.into(),
            kind: kind.into(),
            visible: true,
            children: Vec::new(),
            bbox: None,
            fills: Vec::new(),
            strokes: Vec::new(),
            background: Vec::new(),
            background_color: None,
            characters: None,
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Walk this node and all descendants depth-first (iteratively, so deep
    /// trees can't overflow the stack).
    pub fn walk<'a>(&'a self, mut f: impl FnMut(&'a Node, usize) -> WalkControl) {
        let mut stack: Vec<(&'a Node, usize)> = vec![(self, 0)];
        while let Some((node, depth)) = stack.pop() {
            match f(node, depth) {
                WalkControl::Stop => return,
                WalkControl::SkipChildren => continue,
                WalkControl::Continue => {}
            }
            for child in node.children.iter().rev() {
                stack.push((child, depth + 1));
            }
        }
    }

    pub fn paints(&self) -> impl Iterator<Item = &Paint> {
        self.fills.iter().chain(self.strokes.iter()).chain(self.background.iter())
    }
}

/// Deep trees would overflow the stack if dropped recursively; unwind them
/// iteratively instead.
impl Drop for Node {
    fn drop(&mut self) {
        let mut stack: Vec<Node> = std::mem::take(&mut self.children);
        while let Some(mut n) = stack.pop() {
            stack.append(&mut n.children);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WalkControl {
    Continue,
    SkipChildren,
    Stop,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_forgivingly() {
        let json = r#"{
          "name": "Main App", "lastModified": "2024-01-01T00:00:00Z", "editorType": "figma", "version": "123",
          "document": {"id": "0:0", "name": "Document", "type": "DOCUMENT", "children": [
            {"id": "0:1", "name": "Page 1", "type": "CANVAS", "backgroundColor": {"r": 0.9, "g": 0.9, "b": 0.9, "a": 1},
             "children": [
               {"id": "1:2", "name": "Home", "type": "FRAME", "visible": true,
                "absoluteBoundingBox": {"x": 0, "y": 0, "width": 390, "height": 844},
                "fills": [{"type": "IMAGE", "imageRef": "abc123"}, {"type": "SOLID", "color": {"r":1,"g":1,"b":1,"a":1}}],
                "children": [{"id": "1:3", "name": "Title", "type": "TEXT", "characters": "Welcome back"}]},
               {"id": "1:4", "name": "Weird", "type": "FRAME", "visible": "yes", "absoluteBoundingBox": null, "fills": {}, "unknownField": [1,2,3]}
             ]}
          ]},
          "components": {"1:9": {"key": "k", "name": "Button", "description": "Primary"}},
          "branches": [{"key": "b1", "name": "Experiment", "thumbnail_url": "https://x", "last_modified": "2024"}]
        }"#;
        let doc = parse_file_doc(std::io::Cursor::new(json.as_bytes().to_vec())).unwrap();
        assert_eq!(doc.name, "Main App");
        assert_eq!(doc.editor_type.as_deref(), Some("figma"));
        let page = &doc.document.children[0];
        assert_eq!(page.background_color.unwrap().to_rgba8(), [230, 230, 230, 255]);
        let home = &page.children[0];
        assert_eq!(home.fills[0].image_ref.as_deref(), Some("abc123"));
        assert_eq!(home.children[0].characters.as_deref(), Some("Welcome back"));
        let weird = &page.children[1];
        assert!(weird.visible);
        assert!(weird.bbox.is_none());
        assert!(weird.fills.is_empty());
        assert_eq!(doc.branches.unwrap()[0].thumbnail_url.as_deref(), Some("https://x"));
        assert_eq!(doc.components.unwrap()["1:9"].description.as_deref(), Some("Primary"));
    }

    #[test]
    fn survives_very_deep_nesting() {
        let depth = 3000;
        let mut s = String::from(r#"{"name":"deep","document":{"id":"0:0","type":"DOCUMENT","children":["#);
        for i in 0..depth {
            s.push_str(&format!(r#"{{"id":"{i}","type":"GROUP","children":["#));
        }
        for _ in 0..depth {
            s.push_str("]}");
        }
        s.push_str("]}}");
        let doc = parse_file_doc(std::io::Cursor::new(s.into_bytes())).unwrap();
        let mut max_depth = 0;
        doc.document.walk(|_, d| {
            max_depth = max_depth.max(d);
            WalkControl::Continue
        });
        assert_eq!(max_depth, depth);
        drop(doc); // iterative Drop: must not overflow the (small) test thread stack
    }
}
