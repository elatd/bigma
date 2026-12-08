//! Small filesystem helpers. Everything that writes to the archive goes through
//! [`atomic_write`] or a temp-file-then-rename download so an interrupted run
//! never leaves a half-written file under its final name.

use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

pub fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

pub fn now_ms() -> u64 {
    chrono::Utc::now().timestamp_millis().max(0) as u64
}

/// A sibling temp path that is unique per call and easy to clean up later.
pub fn temp_sibling(path: &Path) -> PathBuf {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = format!(".{}.bigma-tmp-{:08x}", truncate_for_tmp(&name), fastrand::u32(..));
    path.with_file_name(tmp)
}

fn truncate_for_tmp(name: &str) -> String {
    name.chars().take(40).collect()
}

pub fn is_temp_name(name: &str) -> bool {
    name.contains(".bigma-tmp-")
}

/// Write bytes to `path` atomically: temp file, fsync, rename.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = temp_sibling(path);
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    match fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

pub fn atomic_write_json<T: Serialize + ?Sized>(path: &Path, value: &T) -> io::Result<()> {
    let mut bytes = serde_json::to_vec_pretty(value).map_err(io::Error::other)?;
    bytes.push(b'\n');
    atomic_write(path, &bytes)
}

pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<T> {
    let bytes = fs::read(path)?;
    serde_json::from_slice(&bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn sha256_bytes(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub fn sha256_file(path: &Path) -> io::Result<(u64, String)> {
    let mut f = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut total = 0u64;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((total, hex::encode(hasher.finalize())))
}

/// Identify a downloaded file from its first bytes. Returns the conventional
/// extension, or None if the content isn't recognizable.
pub fn sniff_ext(head: &[u8]) -> Option<&'static str> {
    if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some("png");
    }
    if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("jpg");
    }
    if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        return Some("gif");
    }
    if head.len() >= 12 && &head[0..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        return Some("webp");
    }
    if head.starts_with(b"%PDF") {
        return Some("pdf");
    }
    if head.len() >= 12 && &head[4..8] == b"ftyp" {
        let brand = &head[8..12];
        if brand == b"heic" || brand == b"heix" || brand == b"mif1" || brand == b"msf1" {
            return Some("heic");
        }
        if brand == b"avif" {
            return Some("avif");
        }
        return Some("mp4");
    }
    if head.starts_with(b"II*\0") || head.starts_with(b"MM\0*") {
        return Some("tiff");
    }
    if head.starts_with(b"BM") {
        return Some("bmp");
    }
    let text = String::from_utf8_lossy(&head[..head.len().min(512)]).to_ascii_lowercase();
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    if trimmed.starts_with("<svg") || (trimmed.starts_with("<?xml") && text.contains("<svg")) {
        return Some("svg");
    }
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        return Some("json");
    }
    None
}

/// Does the file at `path` look like a valid, complete file of kind `ext`?
/// Cheap structural checks only (signature + trailer), never a full decode.
pub fn looks_valid(path: &Path, ext: &str) -> Result<(), String> {
    let meta = fs::metadata(path).map_err(|_| "missing".to_string())?;
    if meta.len() == 0 {
        return Err("empty (0 bytes)".into());
    }
    let mut f = fs::File::open(path).map_err(|e| format!("unreadable: {e}"))?;
    let mut head = [0u8; 512];
    let n = read_up_to(&mut f, &mut head).map_err(|e| format!("unreadable: {e}"))?;
    let head = &head[..n];
    let tail = read_tail(path, 64).unwrap_or_default();
    let ext = ext.to_ascii_lowercase();
    let ok = match ext.as_str() {
        "png" => head.starts_with(b"\x89PNG\r\n\x1a\n") && tail.windows(4).any(|w| w == b"IEND"),
        "jpg" | "jpeg" => head.starts_with(&[0xFF, 0xD8, 0xFF]) && tail.windows(2).any(|w| w == [0xFF, 0xD9]),
        "gif" => head.starts_with(b"GIF8") && tail.last() == Some(&0x3B),
        "pdf" => head.starts_with(b"%PDF") && String::from_utf8_lossy(&tail).contains("%%EOF"),
        "svg" => {
            let t = String::from_utf8_lossy(&tail).to_ascii_lowercase();
            sniff_ext(head) == Some("svg") && t.contains("</svg>")
        }
        "json" => {
            let t = String::from_utf8_lossy(&tail);
            let t = t.trim_end();
            (head.first() == Some(&b'{') && t.ends_with('}')) || (head.first() == Some(&b'[') && t.ends_with(']'))
        }
        "webp" => head.len() >= 12 && &head[0..4] == b"RIFF" && &head[8..12] == b"WEBP",
        _ => true,
    };
    if ok {
        Ok(())
    } else {
        Err(format!("not a complete .{ext} file"))
    }
}

fn read_up_to(f: &mut fs::File, buf: &mut [u8]) -> io::Result<usize> {
    let mut total = 0;
    while total < buf.len() {
        let n = f.read(&mut buf[total..])?;
        if n == 0 {
            break;
        }
        total += n;
    }
    Ok(total)
}

fn read_tail(path: &Path, n: u64) -> io::Result<Vec<u8>> {
    use std::io::{Seek, SeekFrom};
    let mut f = fs::File::open(path)?;
    let len = f.metadata()?.len();
    let start = len.saturating_sub(n);
    f.seek(SeekFrom::Start(start))?;
    let mut buf = Vec::with_capacity(n as usize);
    f.read_to_end(&mut buf)?;
    Ok(buf)
}

/// Path of `p` relative to `base`, with forward slashes (stable across OSes).
pub fn rel_path(base: &Path, p: &Path) -> String {
    let rel = p.strip_prefix(base).unwrap_or(p);
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// Join a forward-slash relative path onto a base directory.
pub fn join_rel(base: &Path, rel: &str) -> PathBuf {
    let mut p = base.to_path_buf();
    for part in rel.split('/').filter(|s| !s.is_empty()) {
        p.push(part);
    }
    p
}

pub fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["bytes", "KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} bytes");
    }
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1000.0 && u < UNITS.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    if v >= 100.0 {
        format!("{:.0} {}", v, UNITS[u])
    } else {
        format!("{:.1} {}", v, UNITS[u])
    }
}

/// Remove leftover temp files from interrupted runs inside `dir` (recursive).
pub fn clean_temp_files(dir: &Path) -> usize {
    let mut removed = 0;
    let Ok(entries) = fs::read_dir(dir) else { return 0 };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Ok(ft) = entry.file_type() {
            if ft.is_dir() {
                removed += clean_temp_files(&path);
            } else if is_temp_name(&name) && fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

/// Free space on the volume holding `path`, when the platform tells us.
pub fn is_disk_full(err: &io::Error) -> bool {
    // ENOSPC on Unix (28), ERROR_DISK_FULL (112) / ERROR_HANDLE_DISK_FULL (39) on Windows.
    matches!(err.raw_os_error(), Some(28) | Some(112) | Some(39)) || err.kind() == io::ErrorKind::StorageFull
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniffs_common_formats() {
        assert_eq!(sniff_ext(b"\x89PNG\r\n\x1a\n...."), Some("png"));
        assert_eq!(sniff_ext(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("jpg"));
        assert_eq!(sniff_ext(b"GIF89a...."), Some("gif"));
        assert_eq!(sniff_ext(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
        assert_eq!(sniff_ext(b"%PDF-1.4"), Some("pdf"));
        assert_eq!(sniff_ext(b"<?xml version=\"1.0\"?><svg xmlns"), Some("svg"));
        assert_eq!(sniff_ext(b"  <svg width=\"1\""), Some("svg"));
        assert_eq!(sniff_ext(b"\0\0\0\x18ftypheic"), Some("heic"));
        assert_eq!(sniff_ext(b"hello"), None);
    }

    #[test]
    fn atomic_write_and_validate() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a").join("b.json");
        atomic_write(&p, b"{\"x\": 1}\n").unwrap();
        assert!(looks_valid(&p, "json").is_ok());
        let bad = dir.path().join("bad.json");
        atomic_write(&bad, b"{\"x\": ").unwrap();
        assert!(looks_valid(&bad, "json").is_err());
        let empty = dir.path().join("e.png");
        atomic_write(&empty, b"").unwrap();
        assert!(looks_valid(&empty, "png").is_err());
        assert_eq!(clean_temp_files(dir.path()), 0);
    }

    #[test]
    fn relative_paths() {
        let base = Path::new("/a/b");
        assert_eq!(rel_path(base, Path::new("/a/b/c/d.png")), "c/d.png");
        assert_eq!(join_rel(base, "c/d.png"), Path::new("/a/b/c/d.png"));
    }

    #[test]
    fn formats_bytes() {
        assert_eq!(human_bytes(12), "12 bytes");
        assert_eq!(human_bytes(6_800_000_000), "6.8 GB");
        assert_eq!(human_bytes(123_456_789), "123 MB");
    }
}
