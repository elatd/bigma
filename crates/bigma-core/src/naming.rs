//! Human-readable, cross-platform safe names for folders and files.
//!
//! Every name that lands on disk goes through [`sanitize`], which produces a
//! component that is valid on macOS (APFS/HFS+) and Windows (NTFS), and
//! [`UniqueNamer`], which resolves collisions the way the filesystem sees them
//! (case-insensitively).

use std::collections::{HashMap, HashSet};

/// Longest name we emit for a single path component, in characters. Keeps deep
/// archive paths comfortably inside Windows limits and Finder columns readable.
pub const MAX_COMPONENT_CHARS: usize = 72;

const WINDOWS_RESERVED: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9", "conin$",
    "conout$",
];

/// Turn an arbitrary Figma name into a safe single path component.
///
/// * path separators and characters Windows forbids are replaced with look-alike
///   safe punctuation (`Home / Mobile` → `Home - Mobile`, `"Hero"` → `'Hero'`)
/// * control and zero-width characters are removed, whitespace is collapsed
/// * leading dots (hidden files) and trailing dots/spaces (invalid on Windows) are dropped
/// * reserved device names (`CON`, `NUL`, `COM1`…) get a suffix
/// * the result is never empty and at most [`MAX_COMPONENT_CHARS`] characters
pub fn sanitize(name: &str) -> String {
    sanitize_with_limit(name, MAX_COMPONENT_CHARS)
}

pub fn sanitize_with_limit(name: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(name.len());
    let mut chars = name.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            // "Page: Home" reads better as "Page - Home" than "Page- Home".
            ':' => {
                if chars.peek() == Some(&' ') && !out.ends_with(' ') {
                    out.push_str(" -");
                } else {
                    out.push('-');
                }
            }
            '/' | '\\' | '|' => out.push('-'),
            '"' => out.push('\''),
            '<' => out.push('('),
            '>' => out.push(')'),
            '*' | '?' => {}
            '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{2060}' | '\u{FEFF}' => {}
            c if c.is_control() => out.push(' '),
            c if c.is_whitespace() => out.push(' '),
            c => out.push(c),
        }
    }

    // Collapse runs of spaces.
    let mut collapsed = String::with_capacity(out.len());
    let mut prev_space = false;
    for c in out.chars() {
        if c == ' ' {
            if !prev_space {
                collapsed.push(' ');
            }
            prev_space = true;
        } else {
            collapsed.push(c);
            prev_space = false;
        }
    }

    let mut s = collapsed.trim().trim_start_matches('.').trim().to_string();
    s = truncate_chars(&s, max_chars);
    // Windows rejects trailing dots and spaces.
    while s.ends_with('.') || s.ends_with(' ') {
        s.pop();
    }
    if s.is_empty() {
        s = "Untitled".to_string();
    }
    let stem = s.split('.').next().unwrap_or("").trim().to_lowercase();
    if WINDOWS_RESERVED.contains(&stem.as_str()) {
        s.push('_');
    }
    s
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut t: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    t = t.trim_end().to_string();
    t.push('…');
    t
}

/// A Figma name split on `/` into safe folder components, e.g. component names
/// like `Icons/Arrow/Left` → `["Icons", "Arrow", "Left"]`. Empty segments are
/// dropped and depth is capped so pathological names can't create deep trees.
pub fn sanitize_path_segments(name: &str, max_depth: usize) -> Vec<String> {
    let parts: Vec<&str> = name.split('/').map(str::trim).filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return vec![sanitize("")];
    }
    let mut segs: Vec<String> = Vec::new();
    if parts.len() > max_depth {
        for p in &parts[..max_depth - 1] {
            segs.push(sanitize(p));
        }
        segs.push(sanitize(&parts[max_depth - 1..].join(" - ")));
    } else {
        for p in parts {
            segs.push(sanitize(p));
        }
    }
    segs
}

/// Case-insensitive collision key: two names that map to the same key would
/// overwrite each other on a default macOS or Windows volume.
pub fn collision_key(name: &str) -> String {
    name.to_lowercase()
}

/// Hands out unique file or folder names within one directory.
#[derive(Debug, Default, Clone)]
pub struct UniqueNamer {
    used: HashSet<String>,
}

impl UniqueNamer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Mark `full_name` (including any extension) as taken. Returns false if it
    /// was already taken.
    pub fn reserve(&mut self, full_name: &str) -> bool {
        self.used.insert(collision_key(full_name))
    }

    pub fn is_taken(&self, full_name: &str) -> bool {
        self.used.contains(&collision_key(full_name))
    }

    /// Claim a unique name built from an (already sanitized) base and an
    /// optional extension: `Frame 1.png`, then `Frame 1 (2).png`, …
    pub fn claim(&mut self, base: &str, ext: Option<&str>) -> String {
        let make = |suffix: Option<usize>| -> String {
            let b = match suffix {
                None => base.to_string(),
                Some(n) => format!("{base} ({n})"),
            };
            match ext {
                Some(e) if !e.is_empty() => format!("{b}.{e}"),
                _ => b,
            }
        };
        let first = make(None);
        if self.reserve(&first) {
            return first;
        }
        let mut n = 2;
        loop {
            let candidate = make(Some(n));
            if self.reserve(&candidate) {
                return candidate;
            }
            n += 1;
        }
    }
}

/// Keeps a previously assigned name when it's still consistent with the
/// node's current name, so re-runs don't shuffle files around.
pub fn name_matches_base(name: &str, base: &str) -> bool {
    if name.eq_ignore_ascii_case(base) {
        return name == base;
    }
    if let Some(rest) = name.strip_prefix(base) {
        if let Some(num) = rest.strip_prefix(" (").and_then(|r| r.strip_suffix(')')) {
            return !num.is_empty() && num.chars().all(|c| c.is_ascii_digit());
        }
    }
    false
}

/// Assign unique names (within one folder) to `(id, desired_base)` items,
/// reusing previous names where possible.
pub fn assign_unique(items: &[(String, String)], prev: &HashMap<String, String>, reserved: &mut UniqueNamer) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for (id, base) in items {
        if let Some(p) = prev.get(id) {
            if name_matches_base(p, base) && reserved.reserve(p) {
                out.insert(id.clone(), p.clone());
            }
        }
    }
    for (id, base) in items {
        if !out.contains_key(id) {
            out.insert(id.clone(), reserved.claim(base, None));
        }
    }
    out
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_forbidden_characters() {
        assert_eq!(sanitize("Home / Mobile"), "Home - Mobile");
        assert_eq!(sanitize("Page: Home"), "Page - Home");
        assert_eq!(sanitize("a:b"), "a-b");
        assert_eq!(sanitize("What's new?"), "What's new");
        assert_eq!(sanitize("\"Hero\" <v2>"), "'Hero' (v2)");
        assert_eq!(sanitize("tab\there\nnewline"), "tab here newline");
        assert_eq!(sanitize("back\\slash|pipe*star"), "back-slash-pipestar");
    }

    #[test]
    fn trims_dots_and_spaces() {
        assert_eq!(sanitize("  .hidden file  "), "hidden file");
        assert_eq!(sanitize("Final..."), "Final");
        assert_eq!(sanitize("..."), "Untitled");
        assert_eq!(sanitize(""), "Untitled");
        assert_eq!(sanitize("   "), "Untitled");
    }

    #[test]
    fn avoids_windows_reserved_names() {
        assert_eq!(sanitize("CON"), "CON_");
        assert_eq!(sanitize("nul"), "nul_");
        assert_eq!(sanitize("Com1.txt"), "Com1.txt_");
        assert_eq!(sanitize("Console"), "Console");
    }

    #[test]
    fn keeps_unicode_and_emoji() {
        assert_eq!(sanitize("🎨 Design System — v2"), "🎨 Design System — v2");
        assert_eq!(sanitize("Café Olé"), "Café Olé");
        assert_eq!(sanitize("zero\u{200B}width"), "zerowidth");
    }

    #[test]
    fn truncates_long_names() {
        let long = "x".repeat(200);
        let s = sanitize(&long);
        assert_eq!(s.chars().count(), MAX_COMPONENT_CHARS);
        assert!(s.ends_with('…'));
    }

    #[test]
    fn unique_names_are_case_insensitive() {
        let mut n = UniqueNamer::new();
        assert_eq!(n.claim("Frame 1", Some("png")), "Frame 1.png");
        assert_eq!(n.claim("frame 1", Some("png")), "frame 1 (2).png");
        assert_eq!(n.claim("Frame 1", Some("png")), "Frame 1 (3).png");
        assert_eq!(n.claim("Frame 1", Some("svg")), "Frame 1.svg");
        assert_eq!(n.claim("Folder", None), "Folder");
        assert_eq!(n.claim("FOLDER", None), "FOLDER (2)");
    }

    #[test]
    fn splits_component_paths() {
        assert_eq!(sanitize_path_segments("Icons/Arrow/Left", 4), vec!["Icons", "Arrow", "Left"]);
        assert_eq!(sanitize_path_segments(" / Button / ", 4), vec!["Button"]);
        assert_eq!(sanitize_path_segments("a/b/c/d/e/f", 3), vec!["a", "b", "c - d - e - f"]);
        assert_eq!(sanitize_path_segments("///", 3), vec!["Untitled"]);
    }
}
