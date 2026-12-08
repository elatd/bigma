//! A tiny, dependency-free PDF writer used to bind a page's screens into one
//! `overview.pdf`. Each screen becomes one PDF page sized to the design (1 px =
//! 1 pt) with a bookmark carrying the screen's name. Images are embedded as
//! JPEG (DCTDecode), which every PDF reader supports.
//!
//! The writer streams to disk so a page with hundreds of screens never has to
//! be held in memory at once.

use std::fs;
use std::io::{self, BufWriter, Write};
use std::path::Path;

/// Largest page edge in points. Acrobat's classic limit is 14,400 pt (200 in).
const MAX_PAGE_PT: f64 = 14_400.0;
const MIN_PAGE_PT: f64 = 3.0;

pub struct PdfImagePage {
    /// Baseline JPEG bytes (RGB).
    pub jpeg: Vec<u8>,
    pub px_width: u32,
    pub px_height: u32,
    /// Intended page size in points (usually the design size in px).
    pub width_pt: f64,
    pub height_pt: f64,
    pub title: String,
}

struct Counter<W: Write> {
    inner: W,
    pos: u64,
}

impl<W: Write> Write for Counter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.pos += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Streaming PDF writer. Call [`PdfWriter::add_page`] for each page, then
/// [`PdfWriter::finish`].
pub struct PdfWriter {
    out: Counter<BufWriter<fs::File>>,
    offsets: Vec<u64>, // index = object number
    page_ids: Vec<(u32, String)>,
    title: String,
}

// Fixed object numbers.
const CATALOG: u32 = 1;
const PAGES: u32 = 2;
const OUTLINES: u32 = 3;
const INFO: u32 = 4;
const FIRST_DYNAMIC: u32 = 5;

impl PdfWriter {
    pub fn create(path: &Path, title: &str) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let f = fs::File::create(path)?;
        let mut w = PdfWriter {
            out: Counter { inner: BufWriter::with_capacity(1 << 20, f), pos: 0 },
            offsets: vec![0; FIRST_DYNAMIC as usize],
            page_ids: Vec::new(),
            title: title.to_string(),
        };
        w.out.write_all(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n")?;
        Ok(w)
    }

    fn begin_obj(&mut self, id: u32) -> io::Result<()> {
        let idx = id as usize;
        if self.offsets.len() <= idx {
            self.offsets.resize(idx + 1, 0);
        }
        self.offsets[idx] = self.out.pos;
        write!(self.out, "{id} 0 obj\n")
    }

    fn next_id(&self) -> u32 {
        (self.offsets.len() as u32).max(FIRST_DYNAMIC)
    }

    pub fn add_page(&mut self, page: &PdfImagePage) -> io::Result<()> {
        let (mut w, mut h) = (page.width_pt.max(MIN_PAGE_PT), page.height_pt.max(MIN_PAGE_PT));
        let biggest = w.max(h);
        if biggest > MAX_PAGE_PT {
            let s = MAX_PAGE_PT / biggest;
            w = (w * s).max(MIN_PAGE_PT);
            h = (h * s).max(MIN_PAGE_PT);
        }
        let page_id = self.next_id();
        let contents_id = page_id + 1;
        let image_id = page_id + 2;

        self.begin_obj(page_id)?;
        write!(
            self.out,
            "<< /Type /Page /Parent {PAGES} 0 R /MediaBox [0 0 {w:.2} {h:.2}] /Resources << /XObject << /Im0 {image_id} 0 R >> >> /Contents {contents_id} 0 R >>\nendobj\n"
        )?;

        let content = format!("q\n{w:.2} 0 0 {h:.2} 0 0 cm\n/Im0 Do\nQ\n");
        self.begin_obj(contents_id)?;
        write!(self.out, "<< /Length {} >>\nstream\n", content.len())?;
        self.out.write_all(content.as_bytes())?;
        self.out.write_all(b"\nendstream\nendobj\n")?;

        self.begin_obj(image_id)?;
        write!(
            self.out,
            "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
            page.px_width,
            page.px_height,
            page.jpeg.len()
        )?;
        self.out.write_all(&page.jpeg)?;
        self.out.write_all(b"\nendstream\nendobj\n")?;

        self.page_ids.push((page_id, page.title.clone()));
        Ok(())
    }

    pub fn page_count(&self) -> usize {
        self.page_ids.len()
    }

    /// Write the page tree, bookmarks, metadata and cross-reference table.
    pub fn finish(mut self) -> io::Result<u64> {
        let kids: Vec<String> = self.page_ids.iter().map(|(id, _)| format!("{id} 0 R")).collect();
        self.begin_obj(PAGES)?;
        write!(self.out, "<< /Type /Pages /Kids [{}] /Count {} >>\nendobj\n", kids.join(" "), self.page_ids.len())?;

        // Outline (bookmarks): one entry per page.
        let first_item = self.next_id();
        let n = self.page_ids.len() as u32;
        self.begin_obj(OUTLINES)?;
        if n == 0 {
            write!(self.out, "<< /Type /Outlines /Count 0 >>\nendobj\n")?;
        } else {
            write!(self.out, "<< /Type /Outlines /First {} 0 R /Last {} 0 R /Count {} >>\nendobj\n", first_item, first_item + n - 1, n)?;
        }
        let pages = self.page_ids.clone();
        for (i, (page_id, title)) in pages.iter().enumerate() {
            let id = first_item + i as u32;
            self.begin_obj(id)?;
            let mut dict = format!("<< /Title {} /Parent {OUTLINES} 0 R /Dest [{page_id} 0 R /Fit]", pdf_text(title));
            if i > 0 {
                dict.push_str(&format!(" /Prev {} 0 R", id - 1));
            }
            if (i as u32) + 1 < n {
                dict.push_str(&format!(" /Next {} 0 R", id + 1));
            }
            dict.push_str(" >>\nendobj\n");
            self.out.write_all(dict.as_bytes())?;
        }

        let date = chrono::Utc::now().format("D:%Y%m%d%H%M%SZ").to_string();
        self.begin_obj(INFO)?;
        write!(self.out, "<< /Title {} /Producer (Bigma) /Creator (Bigma Figma archiver) /CreationDate ({date}) >>\nendobj\n", pdf_text(&self.title))?;

        self.begin_obj(CATALOG)?;
        write!(self.out, "<< /Type /Catalog /Pages {PAGES} 0 R /Outlines {OUTLINES} 0 R /PageMode /UseOutlines >>\nendobj\n")?;

        let xref_pos = self.out.pos;
        let count = self.offsets.len();
        write!(self.out, "xref\n0 {count}\n0000000000 65535 f \n")?;
        for off in self.offsets.iter().skip(1) {
            write!(self.out, "{off:010} 00000 n \n")?;
        }
        write!(self.out, "trailer\n<< /Size {count} /Root {CATALOG} 0 R /Info {INFO} 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n")?;
        self.out.flush()?;
        self.out.inner.get_ref().sync_all()?;
        Ok(self.out.pos)
    }
}

/// Encode text as a PDF text string (UTF-16BE with BOM, hex form) so any
/// Unicode name — emoji included — survives.
fn pdf_text(s: &str) -> String {
    let mut out = String::from("<FEFF");
    for unit in s.encode_utf16() {
        out.push_str(&format!("{unit:04X}"));
    }
    out.push('>');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny_jpeg(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x * 7) as u8, (y * 5) as u8, 128]));
        let mut buf = Vec::new();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 85);
        enc.encode_image(&img).unwrap();
        buf
    }

    #[test]
    fn writes_a_valid_looking_pdf() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("overview.pdf");
        let mut w = PdfWriter::create(&path, "Dashboard — Main App").unwrap();
        for (i, (pw, ph)) in [(390.0, 844.0), (1440.0, 900.0), (1440.0, 20000.0)].iter().enumerate() {
            w.add_page(&PdfImagePage {
                jpeg: tiny_jpeg(40, 30),
                px_width: 40,
                px_height: 30,
                width_pt: *pw,
                height_pt: *ph,
                title: format!("Screen {i} 🎨"),
            })
            .unwrap();
        }
        assert_eq!(w.page_count(), 3);
        w.finish().unwrap();
        let bytes = fs::read(&path).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.starts_with("%PDF-1.4"));
        assert!(text.trim_end().ends_with("%%EOF"));
        assert!(text.contains("/Count 3"));
        // Oversized page is scaled into the 14,400 pt limit.
        assert!(text.contains("14400.00"));
        // Each xref offset must point at "N 0 obj".
        let xref_at = text.rfind("\nxref\n").unwrap() + 1;
        let table = &text[xref_at..];
        for (i, line) in table.lines().skip(3).take_while(|l| l.ends_with(" n ")).enumerate() {
            let off: usize = line[..10].parse().unwrap();
            let expected = format!("{} 0 obj", i + 1);
            assert!(bytes[off..].starts_with(expected.as_bytes()), "object {} offset wrong", i + 1);
        }
        assert!(crate::util::looks_valid(&path, "pdf").is_ok());
    }
}
