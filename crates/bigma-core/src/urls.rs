//! Understands every kind of Figma link a person might paste: team pages,
//! folder (formerly project) pages including organization URLs, files of any product, branches,
//! prototypes and embed links. The user never has to extract an ID by hand.

use serde::{Deserialize, Serialize};
use url::Url;

/// Something in Figma that can be archived, identified from a pasted link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum FigmaRef {
    #[serde(rename_all = "camelCase")]
    Team { id: String, name_hint: Option<String> },
    /// A folder (formerly "project"). Folders can be nested since Aug 2026.
    #[serde(rename_all = "camelCase", alias = "project")]
    Folder { id: String, name_hint: Option<String>, team_id: Option<String> },
    #[serde(rename_all = "camelCase")]
    File {
        key: String,
        name_hint: Option<String>,
        branch_key: Option<String>,
        /// The product segment of the URL: design, board, slides, site, make, buzz…
        product: Option<String>,
    },
}

impl FigmaRef {
    /// A stable identity used to de-duplicate sources.
    pub fn identity(&self) -> String {
        match self {
            FigmaRef::Team { id, .. } => format!("team:{id}"),
            FigmaRef::Folder { id, .. } => format!("folder:{id}"),
            FigmaRef::File { key, .. } => format!("file:{key}"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Unrecognized {
    pub input: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedLinks {
    pub refs: Vec<FigmaRef>,
    pub unrecognized: Vec<Unrecognized>,
}

const FILE_PRODUCTS: &[&str] = &[
    "file", "design", "board", "slides", "deck", "proto", "make", "site", "sites", "buzz", "jam",
    "draw", "whiteboard",
];

/// Parse a blob of pasted text that may contain any number of links separated
/// by whitespace, commas or newlines. Duplicates are removed; order is kept.
pub fn parse_links(text: &str) -> ParsedLinks {
    let mut out = ParsedLinks::default();
    let mut seen = std::collections::HashSet::new();
    for token in text.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '<' | '>' | '"' | '\'' | '(' | ')' | '[' | ']')) {
        let token = token.trim().trim_end_matches(['.', ',']);
        if token.is_empty() {
            continue;
        }
        if !token.to_ascii_lowercase().contains("figma.com") {
            // Only complain about tokens that look like links; ignore stray words.
            if token.contains("://") || token.starts_with("www.") {
                out.unrecognized.push(Unrecognized {
                    input: token.to_string(),
                    reason: "This isn't a Figma link.".into(),
                });
            }
            continue;
        }
        match parse_link(token) {
            Ok(r) => {
                if seen.insert(r.identity()) {
                    out.refs.push(r);
                }
            }
            Err(reason) => out.unrecognized.push(Unrecognized { input: token.to_string(), reason }),
        }
    }
    out
}

/// Parse one Figma URL.
pub fn parse_link(input: &str) -> Result<FigmaRef, String> {
    let raw = input.trim();
    let with_scheme = if raw.starts_with("http://") || raw.starts_with("https://") {
        raw.to_string()
    } else {
        format!("https://{raw}")
    };
    let url = Url::parse(&with_scheme).map_err(|_| "This doesn't look like a complete link.".to_string())?;
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    if !(host == "figma.com" || host.ends_with(".figma.com")) {
        return Err("This isn't a figma.com link.".into());
    }

    let segs: Vec<String> = url
        .path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).map(|p| p.to_string()).collect())
        .unwrap_or_default();

    // Embed links carry the real link in ?url=
    if segs.first().map(String::as_str) == Some("embed") {
        if let Some((_, inner)) = url.query_pairs().find(|(k, _)| k == "url") {
            return parse_link(&inner);
        }
        return Err("This embed link doesn't contain a Figma file link.".into());
    }

    let lower: Vec<String> = segs.iter().map(|s| s.to_ascii_lowercase()).collect();

    if lower.first().map(String::as_str) == Some("community") {
        return Err("Community files aren't part of your account. Duplicate it into a team first if you want to keep it.".into());
    }

    // Files: /design/<key>/<name>, /file/<key>/…, /board/<key>/…, optional /branch/<key>/
    if let Some(first) = lower.first() {
        if FILE_PRODUCTS.contains(&first.as_str()) {
            let key = segs.get(1).cloned().ok_or("This file link is missing its file key.")?;
            if !looks_like_file_key(&key) {
                return Err("This file link is missing its file key.".into());
            }
            let mut branch_key = None;
            let mut name_hint = None;
            let mut i = 2;
            while i < segs.len() {
                if lower[i] == "branch" {
                    if let Some(b) = segs.get(i + 1) {
                        if looks_like_file_key(b) {
                            branch_key = Some(b.clone());
                            i += 2;
                            continue;
                        }
                    }
                } else if name_hint.is_none() && lower[i] != "duplicate" {
                    name_hint = slug_to_name(&segs[i]);
                }
                i += 1;
            }
            let product = match first.as_str() {
                "file" | "design" | "proto" => "design",
                "board" | "jam" | "whiteboard" => "figjam",
                "slides" | "deck" => "slides",
                "site" | "sites" => "sites",
                other => other,
            };
            return Ok(FigmaRef::File { key, name_hint, branch_key, product: Some(product.to_string()) });
        }
    }

    // A team's Drafts page looks like a team URL, but team endpoints omit
    // Drafts. The editor's Drafts breadcrumb can provide its folder URL.
    let is_drafts_page = lower.first().map(String::as_str) == Some("files")
        && ((lower.len() == 2 && lower[1] == "drafts")
            || lower.windows(3).any(|parts| parts[0] == "team" && is_numeric_id(&parts[1]) && parts[2] == "drafts"));
    if is_drafts_page {
        return Err("A team Drafts page doesn't include its folder ID. Open any draft, follow the Drafts breadcrumb, and paste that folder URL instead. Individual file links also work.".into());
    }

    // Team and project pages live under /files/…
    let find_id_after = |word: &str| -> Option<(usize, String)> {
        lower.iter().position(|s| s == word).and_then(|i| {
            segs.get(i + 1).filter(|id| is_numeric_id(id)).map(|id| (i, id.clone()))
        })
    };

    if let Some((pi, folder_id)) = find_id_after("folder").or_else(|| find_id_after("project")) {
        let team_id = find_id_after("team").map(|(_, id)| id);
        let name_hint = segs.get(pi + 2).and_then(|s| slug_to_name(s));
        return Ok(FigmaRef::Folder { id: folder_id, name_hint, team_id });
    }
    if let Some((ti, team_id)) = find_id_after("team") {
        let name_hint = segs.get(ti + 2).filter(|s| !is_team_subpage(s)).and_then(|s| slug_to_name(s));
        return Ok(FigmaRef::Team { id: team_id, name_hint });
    }

    if lower.iter().any(|s| s == "recent" || s == "recents" || s == "recents-and-sharing") {
        return Err("That's your Recents page. Open a team from Figma's sidebar and copy that link instead.".into());
    }
    if lower.iter().any(|s| s == "workspace" || s == "workspaces") {
        return Err("Figma's API can't list workspaces. Paste the links of the teams inside it instead.".into());
    }
    if lower.first().map(String::as_str) == Some("files") && segs.len() == 2 && is_numeric_id(&segs[1]) {
        return Err("That's your organization's home page. Open a team (All teams → pick one) and copy that link instead.".into());
    }
    Err("Bigma doesn't recognize this Figma link. Try a team page, folder page or file link.".into())
}

fn is_team_subpage(s: &str) -> bool {
    matches!(
        s.to_ascii_lowercase().as_str(),
        "all-projects" | "all-folders" | "recents-and-sharing" | "members" | "settings" | "libraries" | "project" | "folder" | "admin" | "billing"
    )
}

fn is_numeric_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && s.chars().all(|c| c.is_ascii_digit())
}

fn looks_like_file_key(s: &str) -> bool {
    s.len() >= 10 && s.len() <= 128 && s.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Figma URL slugs replace spaces with dashes: `Main-App` → `Main App`.
fn slug_to_name(s: &str) -> Option<String> {
    let decoded = percent_decode(s);
    let name = decoded.replace('-', " ");
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() || name.chars().all(|c| c.is_ascii_digit()) {
        None
    } else {
        Some(name)
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let hex = |b: u8| -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    };
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The canonical browser URL for a file, used as "original URL" in metadata
/// when Figma's metadata endpoint doesn't return one.
pub fn file_url(key: &str, name: &str, editor_type: Option<&str>) -> String {
    let product = match editor_type.unwrap_or("figma") {
        "figjam" => "board",
        "slides" => "slides",
        "sites" => "site",
        "buzz" => "buzz",
        "make" => "make",
        _ => "design",
    };
    let slug: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if slug.is_empty() {
        format!("https://www.figma.com/{product}/{key}")
    } else {
        format!("https://www.figma.com/{product}/{key}/{slug}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn team(id: &str, name: Option<&str>) -> FigmaRef {
        FigmaRef::Team { id: id.into(), name_hint: name.map(Into::into) }
    }

    #[test]
    fn team_urls() {
        assert_eq!(parse_link("https://www.figma.com/files/team/1234567890/Acme").unwrap(), team("1234567890", Some("Acme")));
        assert_eq!(
            parse_link("https://www.figma.com/files/1100000000000000000/team/1234567890/Acme-Studio?fuid=99").unwrap(),
            team("1234567890", Some("Acme Studio"))
        );
        assert_eq!(parse_link("figma.com/files/team/42/all-projects").unwrap(), team("42", None));
        assert_eq!(parse_link("https://www.figma.com/files/team/42/recents-and-sharing?fuid=1").unwrap(), team("42", None));
    }

    #[test]
    fn folder_urls() {
        assert_eq!(
            parse_link("https://www.figma.com/files/project/98765/Product").unwrap(),
            FigmaRef::Folder { id: "98765".into(), name_hint: Some("Product".into()), team_id: None }
        );
        assert_eq!(
            parse_link("https://www.figma.com/files/1100000000000000000/project/98765/Marketing-Site?fuid=1").unwrap(),
            FigmaRef::Folder { id: "98765".into(), name_hint: Some("Marketing Site".into()), team_id: None }
        );
        assert_eq!(
            parse_link("https://www.figma.com/files/team/11/project/22").unwrap(),
            FigmaRef::Folder { id: "22".into(), name_hint: None, team_id: Some("11".into()) }
        );
        assert_eq!(
            parse_link("https://www.figma.com/files/123/folder/456/Nested-Stuff").unwrap(),
            FigmaRef::Folder { id: "456".into(), name_hint: Some("Nested Stuff".into()), team_id: None }
        );
        assert_eq!(
            parse_link("https://www.figma.com/files/team/11/project/22/Drafts").unwrap(),
            FigmaRef::Folder { id: "22".into(), name_hint: Some("Drafts".into()), team_id: Some("11".into()) }
        );
        assert_eq!(parse_link("https://www.figma.com/project/77/Legacy").unwrap(), FigmaRef::Folder { id: "77".into(), name_hint: Some("Legacy".into()), team_id: None });
    }

    #[test]
    fn file_urls() {
        let r = parse_link("https://www.figma.com/design/AbCdEf1234567890XyZ12/Main-App?node-id=0-1&t=abc").unwrap();
        assert_eq!(
            r,
            FigmaRef::File { key: "AbCdEf1234567890XyZ12".into(), name_hint: Some("Main App".into()), branch_key: None, product: Some("design".into()) }
        );
        let r = parse_link("https://www.figma.com/board/QwErTy1234567890abcd/Brainstorm%20Board").unwrap();
        assert!(matches!(r, FigmaRef::File { ref product, ref name_hint, .. } if product.as_deref() == Some("figjam") && name_hint.as_deref() == Some("Brainstorm Board")));
        let r = parse_link("https://www.figma.com/design/AbCdEf1234567890XyZ12/branch/BrAnCh1234567890abcd/Main-App").unwrap();
        assert!(matches!(r, FigmaRef::File { ref branch_key, ref name_hint, .. } if branch_key.as_deref() == Some("BrAnCh1234567890abcd") && name_hint.as_deref() == Some("Main App")));
        for p in ["file", "proto", "slides", "make", "site", "buzz"] {
            let u = format!("https://www.figma.com/{p}/AbCdEf1234567890XyZ12/Thing");
            assert!(matches!(parse_link(&u).unwrap(), FigmaRef::File { .. }), "{u}");
        }
        assert!(matches!(parse_link("https://www.figma.com/design/AbCdEf1234567890XyZ12/Drafts").unwrap(), FigmaRef::File { .. }));
    }

    #[test]
    fn embed_urls() {
        let u = "https://www.figma.com/embed?embed_host=share&url=https%3A%2F%2Fwww.figma.com%2Fdesign%2FAbCdEf1234567890XyZ12%2FMain-App";
        assert!(matches!(parse_link(u).unwrap(), FigmaRef::File { ref key, .. } if key == "AbCdEf1234567890XyZ12"));
    }

    #[test]
    fn helpful_errors() {
        assert!(parse_link("https://www.figma.com/files/drafts").unwrap_err().contains("Drafts"));
        assert!(parse_link("https://www.figma.com/files/team/949598978762798380/drafts?fuid=123").unwrap_err().contains("Drafts"));
        assert!(parse_link("https://www.figma.com/community/file/123/thing").unwrap_err().contains("Community"));
        assert!(parse_link("https://example.com/files/team/1").is_err());
        assert!(parse_link("https://www.figma.com/files/recents-and-sharing").unwrap_err().contains("Recents"));
        assert!(parse_link("https://www.figma.com/files/1055436674972719015").unwrap_err().contains("organization"));
    }

    #[test]
    fn many_links_at_once() {
        let text = "Here are my teams:\nhttps://www.figma.com/files/team/1/A, https://www.figma.com/files/team/2/B\n\
                    https://www.figma.com/files/team/1/A-again  www.figma.com/design/AbCdEf1234567890XyZ12/X  https://google.com";
        let parsed = parse_links(text);
        assert_eq!(parsed.refs.len(), 3);
        assert_eq!(parsed.unrecognized.len(), 1);
    }

    #[test]
    fn builds_file_urls() {
        assert_eq!(file_url("KEY1234567", "Main App", Some("figma")), "https://www.figma.com/design/KEY1234567/Main-App");
        assert_eq!(file_url("KEY1234567", "🎨", Some("figjam")), "https://www.figma.com/board/KEY1234567");
    }
}
