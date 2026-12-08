//! Decides *what is worth exporting* from a Figma document and *where it goes*.
//!
//! * Screens: top-level frames, big components, slides, and the frames inside
//!   sections — the things a person thinks of as "a design". Rendered as PNG.
//! * Components & component sets: exported as SVG assets (icons, UI kit).
//! * Naturally-vector screens (no images, no text): also exported as SVG.
//! * Pages with no screens at all (FigJam boards, sketch pages): their loose
//!   top-level objects are rendered small and composited into a page preview.
//!
//! Names are human-readable, unique per folder, and stable across runs: a
//! screen keeps its file name as long as its Figma name doesn't change.

use crate::model::{FileDoc, Node, WalkControl};
use crate::naming::{assign_unique, sanitize, sanitize_path_segments, UniqueNamer};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

pub const MAX_SCREENS_PER_FILE: usize = 5000;
pub const MAX_COMPONENT_SVGS: usize = 2000;
pub const MAX_LOOSE_PER_PAGE: usize = 300;
pub const MAX_TEXT_CHARS: usize = 1200;
const MAX_SECTION_DEPTH: usize = 4;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScreenPlan {
    pub id: String,
    pub name: String,
    pub kind: String,
    /// Section names from the page down to this screen (for grouping).
    #[serde(default)]
    pub section: Vec<String>,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// Render scale requested from Figma for the PNG.
    pub scale: f64,
    /// Also export as SVG (vector-only content).
    pub vector: bool,
    pub has_images: bool,
    #[serde(default)]
    pub text: String,
    /// PNG path relative to the file folder.
    pub png: String,
    /// SVG path relative to the file folder, when `vector`.
    #[serde(default)]
    pub svg: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LoosePlan {
    pub id: String,
    pub kind: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PagePlan {
    pub id: String,
    pub name: String,
    /// Folder relative to the file folder, e.g. `pages/Dashboard`.
    pub folder: String,
    pub bg: [u8; 4],
    pub screens: Vec<ScreenPlan>,
    /// Loose objects rendered only to build the preview of a page without screens.
    #[serde(default)]
    pub loose: Vec<LoosePlan>,
    #[serde(default)]
    pub loose_scale: f64,
    pub top_level: usize,
    pub hidden: usize,
    /// Section id → folder path (relative to file folder), for stable naming.
    #[serde(default)]
    pub sections: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ComponentPlan {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub page: String,
    pub w: f64,
    pub h: f64,
    /// SVG path relative to the file folder.
    pub svg: String,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ImageUse {
    pub node_id: String,
    pub node_name: String,
    pub uses: usize,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct FilePlan {
    pub pages: Vec<PagePlan>,
    pub components: Vec<ComponentPlan>,
    pub image_refs: BTreeMap<String, ImageUse>,
    pub node_count: usize,
    #[serde(default)]
    pub notes: Vec<String>,
}

impl FilePlan {
    pub fn screen_count(&self) -> usize {
        self.pages.iter().map(|p| p.screens.len()).sum()
    }
    pub fn screens(&self) -> impl Iterator<Item = (&PagePlan, &ScreenPlan)> {
        self.pages.iter().flat_map(|p| p.screens.iter().map(move |s| (p, s)))
    }
}

/// Pick a PNG scale: crisp 2× for normal screens, stepping down so huge
/// canvases stay under ~16 MP and 8k px per edge (Figma caps renders anyway).
pub fn choose_scale(w: f64, h: f64) -> f64 {
    const MAX_PIXELS: f64 = 16_000_000.0;
    const MAX_EDGE: f64 = 8192.0;
    let (w, h) = (w.max(1.0), h.max(1.0));
    for s in [2.0, 1.5, 1.0, 0.75, 0.5, 0.35, 0.25, 0.15, 0.1, 0.05, 0.02] {
        if w * h * s * s <= MAX_PIXELS && w.max(h) * s <= MAX_EDGE {
            return s;
        }
    }
    0.01
}

const LEAF_KINDS: &[&str] = &[
    "RECTANGLE", "ELLIPSE", "LINE", "VECTOR", "STAR", "REGULAR_POLYGON", "BOOLEAN_OPERATION", "TEXT",
    "STICKY", "SHAPE_WITH_TEXT", "CONNECTOR", "STAMP", "WIDGET", "EMBED", "LINK_UNFURL", "MEDIA",
    "HIGHLIGHT", "WASHI_TAPE", "CODE_BLOCK", "TEXT_PATH", "SLICE", "TABLE_CELL", "TRANSFORM_GROUP",
];

fn is_screen_sized(w: f64, h: f64) -> bool {
    w.max(h) >= 100.0 && w.min(h) >= 40.0
}

fn is_big_component(w: f64, h: f64) -> bool {
    w.max(h) >= 200.0 && w.min(h) >= 64.0
}

/// Reading order: rows top-to-bottom, then left-to-right within a row.
fn reading_order(nodes: &[Node]) -> Vec<&Node> {
    let mut with_box: Vec<&Node> = nodes.iter().filter(|n| n.bbox.is_some()).collect();
    with_box.sort_by(|a, b| {
        let (ra, rb) = (a.bbox.unwrap(), b.bbox.unwrap());
        ra.y.partial_cmp(&rb.y).unwrap_or(std::cmp::Ordering::Equal).then(ra.x.partial_cmp(&rb.x).unwrap_or(std::cmp::Ordering::Equal))
    });
    // Group into rows: a node joins the current row if its top is within half
    // of the row's shortest height from the row's top.
    let mut rows: Vec<Vec<&Node>> = Vec::new();
    let mut row_top = f64::NEG_INFINITY;
    let mut row_min_h = 0.0;
    for n in with_box {
        let r = n.bbox.unwrap();
        if rows.is_empty() || r.y > row_top + (row_min_h * 0.5_f64).max(1.0) {
            rows.push(vec![n]);
            row_top = r.y;
            row_min_h = r.height.max(1.0);
        } else {
            row_min_h = f64::min(row_min_h, r.height.max(1.0));
            rows.last_mut().unwrap().push(n);
        }
    }
    let mut out = Vec::new();
    for mut row in rows {
        row.sort_by(|a, b| a.bbox.unwrap().x.partial_cmp(&b.bbox.unwrap().x).unwrap_or(std::cmp::Ordering::Equal));
        out.extend(row);
    }
    // Nodes without a bounding box keep document order at the end.
    out.extend(nodes.iter().filter(|n| n.bbox.is_none()));
    out
}

struct SubtreeFacts {
    has_images: bool,
    has_text: bool,
    nodes: usize,
    text: String,
}

fn subtree_facts(node: &Node) -> SubtreeFacts {
    let mut f = SubtreeFacts { has_images: false, has_text: false, nodes: 0, text: String::new() };
    node.walk(|n, _| {
        if !n.visible {
            return WalkControl::SkipChildren;
        }
        f.nodes += 1;
        if n.paints().any(|p| p.visible && matches!(p.kind.as_str(), "IMAGE" | "VIDEO" | "GIF")) {
            f.has_images = true;
        }
        if n.kind == "TEXT" {
            f.has_text = true;
        }
        if let Some(chars) = &n.characters {
            let t = chars.split_whitespace().collect::<Vec<_>>().join(" ");
            if !t.is_empty() && f.text.chars().count() < MAX_TEXT_CHARS {
                if !f.text.is_empty() {
                    f.text.push_str(" · ");
                }
                f.text.push_str(&t);
            }
        }
        WalkControl::Continue
    });
    if f.text.chars().count() > MAX_TEXT_CHARS {
        f.text = f.text.chars().take(MAX_TEXT_CHARS).collect::<String>() + "…";
    }
    f
}

struct RawScreen<'a> {
    node: &'a Node,
    /// (section id, section name) from outermost to innermost.
    chain: Vec<(String, String)>,
}

struct PageCollect<'a> {
    screens: Vec<RawScreen<'a>>,
    loose: Vec<&'a Node>,
    hidden: usize,
}

fn collect_container<'a>(nodes: &'a [Node], chain: &[(String, String)], depth: usize, top: bool, out: &mut PageCollect<'a>) {
    for node in reading_order(nodes) {
        if !node.visible {
            if top {
                out.hidden += 1;
            }
            continue;
        }
        let Some(b) = node.bbox else { continue };
        let kind = node.kind.as_str();
        match kind {
            "SECTION" => {
                let has_inner = node.children.iter().any(|c| c.visible && is_screen_candidate(c));
                if has_inner && depth < MAX_SECTION_DEPTH {
                    let mut next = chain.to_vec();
                    next.push((node.id.clone(), node.name.clone()));
                    collect_container(&node.children, &next, depth + 1, false, out);
                } else if b.area() > 0.0 {
                    out.screens.push(RawScreen { node, chain: chain.to_vec() });
                }
            }
            "SLIDE_GRID" | "SLIDE_ROW" => collect_container(&node.children, chain, depth + 1, false, out),
            "SLIDE" | "INTERACTIVE_SLIDE_ELEMENT" => out.screens.push(RawScreen { node, chain: chain.to_vec() }),
            "COMPONENT" | "COMPONENT_SET" => {
                if is_big_component(b.width, b.height) {
                    out.screens.push(RawScreen { node, chain: chain.to_vec() });
                } else if top {
                    out.loose.push(node);
                }
            }
            _ if is_screen_candidate(node) => out.screens.push(RawScreen { node, chain: chain.to_vec() }),
            _ => {
                if top {
                    out.loose.push(node);
                }
            }
        }
    }
}

fn is_screen_candidate(node: &Node) -> bool {
    let Some(b) = node.bbox else { return false };
    match node.kind.as_str() {
        "FRAME" | "INSTANCE" | "GROUP" | "TABLE" => is_screen_sized(b.width, b.height),
        "COMPONENT" | "COMPONENT_SET" => is_big_component(b.width, b.height),
        "SLIDE" | "INTERACTIVE_SLIDE_ELEMENT" | "SECTION" => true,
        k if LEAF_KINDS.contains(&k) => false,
        // Unknown container types (new Figma products): treat big ones as screens.
        _ => !node.children.is_empty() && is_screen_sized(b.width, b.height),
    }
}

fn last_segment(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_string()
}

fn strip_ext(name: &str) -> String {
    match name.rfind('.') {
        Some(i) if i > 0 => name[..i].to_string(),
        _ => name.to_string(),
    }
}

/// Build the archive plan for a parsed document.
pub fn plan_file(doc: &FileDoc, prev: Option<&FilePlan>) -> FilePlan {
    let mut plan = FilePlan::default();

    // Previous assignments, for stable names.
    let mut prev_page_folder: HashMap<String, String> = HashMap::new();
    let mut prev_section_folder: HashMap<String, String> = HashMap::new();
    let mut prev_screen_base: HashMap<String, String> = HashMap::new();
    let mut prev_component_file: HashMap<String, String> = HashMap::new();
    if let Some(p) = prev {
        for page in &p.pages {
            prev_page_folder.insert(page.id.clone(), last_segment(&page.folder));
            for (sid, folder) in &page.sections {
                prev_section_folder.insert(sid.clone(), last_segment(folder));
            }
            for s in &page.screens {
                prev_screen_base.insert(s.id.clone(), strip_ext(&last_segment(&s.png)));
            }
        }
        for c in &p.components {
            prev_component_file.insert(c.id.clone(), strip_ext(&last_segment(&c.svg)));
        }
    }

    // Count nodes and collect image fill usage across the whole document.
    let mut node_count = 0usize;
    doc.document.walk(|n, _| {
        node_count += 1;
        for p in n.paints() {
            if let Some(r) = &p.image_ref {
                let e = plan.image_refs.entry(r.clone()).or_default();
                e.uses += 1;
                if e.node_name.is_empty() && !n.name.trim().is_empty() {
                    e.node_name = n.name.clone();
                    e.node_id = n.id.clone();
                }
            }
        }
        WalkControl::Continue
    });
    plan.node_count = node_count;

    // Page folders.
    let pages: Vec<&Node> = doc.document.children.iter().filter(|p| p.kind == "CANVAS" || !p.children.is_empty()).collect();
    let page_items: Vec<(String, String)> = pages
        .iter()
        .filter(|p| !p.children.is_empty())
        .map(|p| (p.id.clone(), sanitize(&p.name)))
        .collect();
    let mut page_namer = UniqueNamer::new();
    let page_names = assign_unique(&page_items, &prev_page_folder, &mut page_namer);

    let mut total_screens = 0usize;
    for page in pages {
        let Some(folder_name) = page_names.get(&page.id) else { continue }; // empty divider pages
        let folder = format!("pages/{folder_name}");
        let mut collected = PageCollect { screens: Vec::new(), loose: Vec::new(), hidden: 0 };
        collect_container(&page.children, &[], 0, true, &mut collected);

        if total_screens + collected.screens.len() > MAX_SCREENS_PER_FILE {
            let keep = MAX_SCREENS_PER_FILE.saturating_sub(total_screens);
            plan.notes.push(format!(
                "Page “{}” has {} screens; only the first {} were rendered to stay within limits. Everything is still in document.json.",
                page.name,
                collected.screens.len(),
                keep
            ));
            collected.screens.truncate(keep);
        }
        total_screens += collected.screens.len();

        // Section folders, assigned level by level.
        let mut section_folders: BTreeMap<String, String> = BTreeMap::new();
        let mut folder_namers: HashMap<String, UniqueNamer> = HashMap::new();
        let mut seen_sections: HashSet<String> = HashSet::new();
        for raw in &collected.screens {
            let mut parent = format!("{folder}/frames");
            for (sid, sname) in &raw.chain {
                if seen_sections.insert(sid.clone()) {
                    let namer = folder_namers.entry(format!("dir:{parent}")).or_default();
                    let assigned = assign_unique(&[(sid.clone(), sanitize(sname))], &prev_section_folder, namer);
                    section_folders.insert(sid.clone(), format!("{parent}/{}", assigned[sid]));
                }
                parent = section_folders[sid].clone();
            }
        }

        // Screen file bases, unique within their folder.
        let mut by_dir: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
        for raw in &collected.screens {
            let dir = match raw.chain.last() {
                Some((sid, _)) => section_folders[sid].clone(),
                None => format!("{folder}/frames"),
            };
            by_dir.entry(dir).or_default().push((raw.node.id.clone(), sanitize(&raw.node.name)));
        }
        let mut screen_paths: HashMap<String, (String, String)> = HashMap::new();
        for (dir, items) in &by_dir {
            let namer = folder_namers.entry(format!("file:{dir}")).or_default();
            for (id, base) in assign_unique(items, &prev_screen_base, namer) {
                screen_paths.insert(id, (dir.clone(), base));
            }
        }

        let mut screens = Vec::with_capacity(collected.screens.len());
        for raw in &collected.screens {
            let n = raw.node;
            let b = n.bbox.unwrap_or_default();
            let facts = subtree_facts(n);
            let (dir, base) = screen_paths[&n.id].clone();
            let is_component = matches!(n.kind.as_str(), "COMPONENT" | "COMPONENT_SET");
            let vector = !facts.has_images
                && !facts.has_text
                && facts.nodes > 1
                && facts.nodes <= 5000
                && b.max_edge() <= 4096.0
                && !is_component
                && !matches!(n.kind.as_str(), "SLIDE" | "SECTION" | "INTERACTIVE_SLIDE_ELEMENT");
            screens.push(ScreenPlan {
                id: n.id.clone(),
                name: if n.name.trim().is_empty() { "Untitled".into() } else { n.name.clone() },
                kind: n.kind.clone(),
                section: raw.chain.iter().map(|(_, name)| name.clone()).collect(),
                x: b.x,
                y: b.y,
                w: b.width,
                h: b.height,
                scale: choose_scale(b.width, b.height),
                vector,
                has_images: facts.has_images,
                text: facts.text,
                png: format!("{dir}/{base}.png"),
                svg: vector.then(|| format!("{dir}/{base}.svg")),
            });
        }

        // Pages with nothing screen-like: render loose objects for a preview.
        let (loose, loose_scale) = if screens.is_empty() && !collected.loose.is_empty() {
            let mut items: Vec<&Node> = collected.loose.iter().copied().filter(|n| n.bbox.map(|b| b.area() > 0.0).unwrap_or(false)).collect();
            if items.len() > MAX_LOOSE_PER_PAGE {
                let mut by_area = items.clone();
                by_area.sort_by(|a, b| b.bbox.unwrap().area().partial_cmp(&a.bbox.unwrap().area()).unwrap_or(std::cmp::Ordering::Equal));
                let keep: HashSet<&str> = by_area.iter().take(MAX_LOOSE_PER_PAGE).map(|n| n.id.as_str()).collect();
                items.retain(|n| keep.contains(n.id.as_str()));
                plan.notes.push(format!(
                    "Page “{}” has {} loose objects; the preview shows the largest {}.",
                    page.name,
                    collected.loose.len(),
                    MAX_LOOSE_PER_PAGE
                ));
            }
            // Keep z-order (document order) for compositing.
            let order: HashMap<&str, usize> = page.children.iter().enumerate().map(|(i, c)| (c.id.as_str(), i)).collect();
            items.sort_by_key(|n| order.get(n.id.as_str()).copied().unwrap_or(usize::MAX));
            let min_x = items.iter().map(|n| n.bbox.unwrap().x).fold(f64::INFINITY, f64::min);
            let min_y = items.iter().map(|n| n.bbox.unwrap().y).fold(f64::INFINITY, f64::min);
            let max_x = items.iter().map(|n| n.bbox.unwrap().x + n.bbox.unwrap().width).fold(f64::NEG_INFINITY, f64::max);
            let max_y = items.iter().map(|n| n.bbox.unwrap().y + n.bbox.unwrap().height).fold(f64::NEG_INFINITY, f64::max);
            let edge = (max_x - min_x).max(max_y - min_y).max(1.0);
            // Render at roughly 2× the resolution of a 2400 px preview.
            let scale = ((4800.0 / edge) * 100.0).floor() / 100.0;
            let scale = scale.clamp(0.02, 2.0);
            let loose = items
                .iter()
                .map(|n| {
                    let b = n.bbox.unwrap();
                    LoosePlan { id: n.id.clone(), kind: n.kind.clone(), x: b.x, y: b.y, w: b.width, h: b.height }
                })
                .collect();
            (loose, scale)
        } else {
            (Vec::new(), 0.0)
        };

        plan.pages.push(PagePlan {
            id: page.id.clone(),
            name: page.name.clone(),
            folder,
            bg: page.background_color.map(|c| c.to_rgba8()).unwrap_or([245, 245, 245, 255]),
            screens,
            loose,
            loose_scale,
            top_level: page.children.len(),
            hidden: collected.hidden,
            sections: section_folders,
        });
    }

    // Components and component sets → SVG assets.
    let descriptions: HashMap<String, String> = doc
        .components
        .iter()
        .flatten()
        .chain(doc.component_sets.iter().flatten())
        .filter_map(|(id, info)| info.description.clone().filter(|d| !d.trim().is_empty()).map(|d| (id.clone(), d)))
        .collect();
    let mut comps: Vec<(&Node, String)> = Vec::new();
    let mut truncated = 0usize;
    for page in &doc.document.children {
        page.walk(|n, _| {
            if !n.visible {
                return WalkControl::SkipChildren;
            }
            match n.kind.as_str() {
                "INSTANCE" => WalkControl::SkipChildren,
                "COMPONENT_SET" | "COMPONENT" => {
                    let ok = n.bbox.map(|b| b.area() > 0.0 && b.max_edge() <= 8000.0).unwrap_or(false);
                    if ok {
                        if comps.len() < MAX_COMPONENT_SVGS {
                            comps.push((n, page.name.clone()));
                        } else {
                            truncated += 1;
                        }
                    }
                    WalkControl::SkipChildren
                }
                _ => WalkControl::Continue,
            }
        });
    }
    if truncated > 0 {
        plan.notes.push(format!(
            "This file has more than {MAX_COMPONENT_SVGS} components; {truncated} weren't exported as SVG. They are still in document.json."
        ));
    }
    let mut comp_dirs: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for (n, _) in &comps {
        let mut segs = sanitize_path_segments(&n.name, 3);
        let base = segs.pop().unwrap_or_else(|| "Untitled".into());
        let dir = if segs.is_empty() { "assets/svg".to_string() } else { format!("assets/svg/{}", segs.join("/")) };
        comp_dirs.entry(dir).or_default().push((n.id.clone(), base));
    }
    let mut comp_paths: HashMap<String, String> = HashMap::new();
    for (dir, items) in &comp_dirs {
        let mut namer = UniqueNamer::new();
        for (id, base) in assign_unique(items, &prev_component_file, &mut namer) {
            comp_paths.insert(id, format!("{dir}/{base}.svg"));
        }
    }
    for (n, page_name) in &comps {
        let b = n.bbox.unwrap_or_default();
        plan.components.push(ComponentPlan {
            id: n.id.clone(),
            name: n.name.clone(),
            kind: n.kind.clone(),
            page: page_name.clone(),
            w: b.width,
            h: b.height,
            svg: comp_paths[&n.id].clone(),
            description: descriptions.get(&n.id).cloned(),
        });
    }

    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::parse_file_doc;

    fn doc(json: &str) -> FileDoc {
        parse_file_doc(std::io::Cursor::new(json.as_bytes().to_vec())).unwrap()
    }

    fn frame(id: &str, name: &str, kind: &str, x: f64, y: f64, w: f64, h: f64, children: &str) -> String {
        format!(
            r#"{{"id":"{id}","name":"{name}","type":"{kind}","absoluteBoundingBox":{{"x":{x},"y":{y},"width":{w},"height":{h}}},"children":[{children}]}}"#
        )
    }

    fn sample() -> String {
        let text = r#"{"id":"9:1","name":"t","type":"TEXT","characters":"Hello   world","absoluteBoundingBox":{"x":0,"y":0,"width":10,"height":10}}"#;
        let img = r#"{"id":"9:2","name":"Hero photo","type":"RECTANGLE","fills":[{"type":"IMAGE","imageRef":"ref1"}],"absoluteBoundingBox":{"x":0,"y":0,"width":10,"height":10}}"#;
        let vec = r#"{"id":"9:3","name":"v","type":"VECTOR","absoluteBoundingBox":{"x":0,"y":0,"width":10,"height":10}}"#;
        let page1 = format!(
            r#"{{"id":"0:1","name":"Dashboard","type":"CANVAS","backgroundColor":{{"r":1,"g":1,"b":1,"a":1}},"children":[{},{},{},{},{},{}]}}"#,
            frame("1:2", "Settings", "FRAME", 500.0, 0.0, 390.0, 844.0, text),
            frame("1:1", "Home", "FRAME", 0.0, 4.0, 390.0, 844.0, img),
            frame("1:3", "Home", "FRAME", 0.0, 1000.0, 390.0, 844.0, ""),
            frame("1:4", "Logo", "FRAME", 1000.0, 0.0, 300.0, 120.0, vec),
            frame("1:5", "Icon/Arrow", "COMPONENT", 2000.0, 0.0, 24.0, 24.0, vec),
            frame(
                "1:6",
                "Onboarding",
                "SECTION",
                0.0,
                3000.0,
                2000.0,
                1000.0,
                &format!("{},{}", frame("1:7", "Step 1", "FRAME", 0.0, 3000.0, 390.0, 844.0, ""), frame("1:8", "Step 2", "FRAME", 500.0, 3000.0, 390.0, 844.0, ""))
            ),
        );
        let divider = r#"{"id":"0:2","name":"---","type":"CANVAS","children":[]}"#;
        let board = format!(
            r#"{{"id":"0:3","name":"Ideas","type":"CANVAS","children":[{},{}]}}"#,
            r#"{"id":"3:1","name":"sticky","type":"STICKY","characters":"idea","absoluteBoundingBox":{"x":0,"y":0,"width":200,"height":200}}"#,
            r#"{"id":"3:2","name":"note","type":"STICKY","characters":"another","absoluteBoundingBox":{"x":300,"y":0,"width":200,"height":200}}"#
        );
        format!(r#"{{"name":"Main App","document":{{"id":"0:0","type":"DOCUMENT","children":[{page1},{divider},{board}]}}}}"#)
    }

    #[test]
    fn plans_screens_components_and_loose_pages() {
        let d = doc(&sample());
        let plan = plan_file(&d, None);
        assert_eq!(plan.pages.len(), 2, "empty divider page is skipped");
        let p = &plan.pages[0];
        assert_eq!(p.folder, "pages/Dashboard");
        let names: Vec<&str> = p.screens.iter().map(|s| s.png.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "pages/Dashboard/frames/Home.png",
                "pages/Dashboard/frames/Settings.png",
                "pages/Dashboard/frames/Logo.png",
                "pages/Dashboard/frames/Home (2).png",
                "pages/Dashboard/frames/Onboarding/Step 1.png",
                "pages/Dashboard/frames/Onboarding/Step 2.png",
            ]
        );
        let settings = p.screens.iter().find(|s| s.id == "1:2").unwrap();
        assert_eq!(settings.text, "Hello world");
        assert!(!settings.vector);
        let home = p.screens.iter().find(|s| s.id == "1:1").unwrap();
        assert!(home.has_images && !home.vector);
        let logo = p.screens.iter().find(|s| s.id == "1:4").unwrap();
        assert!(logo.vector);
        assert_eq!(logo.svg.as_deref(), Some("pages/Dashboard/frames/Logo.svg"));
        assert_eq!(p.screens.iter().find(|s| s.id == "1:7").unwrap().section, vec!["Onboarding".to_string()]);

        assert_eq!(plan.components.len(), 1);
        assert_eq!(plan.components[0].svg, "assets/svg/Icon/Arrow.svg");
        assert_eq!(plan.image_refs["ref1"].node_name, "Hero photo");

        let board = &plan.pages[1];
        assert!(board.screens.is_empty());
        assert_eq!(board.loose.len(), 2);
        assert!(board.loose_scale > 0.0);
    }

    #[test]
    fn names_are_stable_across_runs() {
        let d = doc(&sample());
        let first = plan_file(&d, None);
        // Simulate the first "Home" being deleted: the second keeps "Home (2)".
        let modified = sample().replace(r#""id":"1:1","name":"Home""#, r#""id":"1:1","name":"Welcome""#);
        let second = plan_file(&doc(&modified), Some(&first));
        let find = |plan: &FilePlan, id: &str| plan.pages[0].screens.iter().find(|s| s.id == id).unwrap().png.clone();
        assert_eq!(find(&second, "1:3"), "pages/Dashboard/frames/Home (2).png");
        assert_eq!(find(&second, "1:1"), "pages/Dashboard/frames/Welcome.png");
        assert_eq!(find(&second, "1:2"), find(&first, "1:2"));
    }

    #[test]
    fn scales() {
        assert_eq!(choose_scale(390.0, 844.0), 2.0);
        assert_eq!(choose_scale(1440.0, 900.0), 2.0);
        assert_eq!(choose_scale(1440.0, 8000.0), 1.0);
        assert!(choose_scale(20000.0, 20000.0) <= 0.2);
    }

    #[test]
    fn reading_order_groups_rows() {
        let d = doc(&sample());
        let order: Vec<&str> = reading_order(&d.document.children[0].children).iter().map(|n| n.id.as_str()).collect();
        assert_eq!(order, vec!["1:1", "1:2", "1:4", "1:5", "1:3", "1:6"]);
    }
}
