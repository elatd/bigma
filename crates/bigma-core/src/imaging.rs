//! Local image work: browse thumbnails, page preview composites, and JPEG
//! pages for the overview PDF. Runs on blocking threads; never touches the network.

use image::{imageops, DynamicImage, GenericImageView, ImageReader, Rgb, RgbImage, Rgba, RgbaImage};
use std::io::Cursor;
use std::path::Path;

/// Thumbnails are sized for a 2× display grid cell.
pub const THUMB_MAX_W: u32 = 520;
/// Very tall screens (landing pages) are cropped from the top so the grid stays tidy.
pub const THUMB_MAX_H: u32 = 1400;

fn open_image(path: &Path) -> Result<DynamicImage, String> {
    let mut reader = ImageReader::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    reader = reader.with_guessed_format().map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(1024 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().map_err(|e| format!("decode {}: {e}", path.display()))
}

/// Composite an image with alpha over a solid background.
fn flatten(img: &DynamicImage, bg: [u8; 3]) -> RgbImage {
    match img {
        DynamicImage::ImageRgb8(rgb) => rgb.clone(),
        _ => {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            let mut out = RgbImage::new(w, h);
            for (x, y, p) in rgba.enumerate_pixels() {
                let a = p[3] as u32;
                let blend = |c: u8, b: u8| -> u8 { ((c as u32 * a + b as u32 * (255 - a) + 127) / 255) as u8 };
                out.put_pixel(x, y, Rgb([blend(p[0], bg[0]), blend(p[1], bg[1]), blend(p[2], bg[2])]));
            }
            out
        }
    }
}

fn encode_jpeg(img: &RgbImage, quality: u8) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(Cursor::new(&mut buf), quality);
    enc.encode_image(img).map_err(|e| e.to_string())?;
    Ok(buf)
}

pub struct Thumb {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub source_width: u32,
    pub source_height: u32,
}

/// Make a JPEG browse thumbnail from a render (PNG/JPEG).
pub fn make_thumbnail(src: &Path) -> Result<Thumb, String> {
    make_thumbnail_sized(src, THUMB_MAX_W, THUMB_MAX_H)
}

/// Thumbnail at most `max_w` wide; anything taller than `max_h` is cropped
/// from the top (the part people recognize a screen by).
pub fn make_thumbnail_sized(src: &Path, max_w: u32, max_h: u32) -> Result<Thumb, String> {
    let img = open_image(src)?;
    let (sw, sh) = img.dimensions();
    let mut t = if sw > max_w { img.resize(max_w, u32::MAX, imageops::FilterType::Triangle) } else { img };
    if t.height() > max_h {
        t = t.crop_imm(0, 0, t.width(), max_h);
    }
    let rgb = flatten(&t, [255, 255, 255]);
    let bytes = encode_jpeg(&rgb, 82)?;
    Ok(Thumb { width: rgb.width(), height: rgb.height(), bytes, source_width: sw, source_height: sh })
}

/// Re-encode a render as a JPEG page for the overview PDF, bounded so one
/// enormous screen can't balloon the PDF.
pub fn jpeg_for_pdf(src: &Path, max_edge: u32) -> Result<(Vec<u8>, u32, u32), String> {
    let img = open_image(src)?;
    let (w, h) = img.dimensions();
    let img = if w.max(h) > max_edge { img.resize(max_edge, max_edge, imageops::FilterType::Triangle) } else { img };
    let rgb = flatten(&img, [255, 255, 255]);
    let bytes = encode_jpeg(&rgb, 88)?;
    Ok((bytes, rgb.width(), rgb.height()))
}

/// One placed image in a page composite, in canvas coordinates.
pub struct Placed<'a> {
    pub path: &'a Path,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Lay renders out exactly where they sit on the Figma canvas and save the
/// result as a PNG preview of the whole page.
pub fn compose_page_preview(items: &[Placed], bg: [u8; 4], dst: &Path, max_edge: u32) -> Result<(u32, u32), String> {
    if items.is_empty() {
        return Err("nothing to compose".into());
    }
    let min_x = items.iter().map(|i| i.x).fold(f64::INFINITY, f64::min);
    let min_y = items.iter().map(|i| i.y).fold(f64::INFINITY, f64::min);
    let max_x = items.iter().map(|i| i.x + i.w).fold(f64::NEG_INFINITY, f64::max);
    let max_y = items.iter().map(|i| i.y + i.h).fold(f64::NEG_INFINITY, f64::max);
    let (cw, ch) = ((max_x - min_x).max(1.0), (max_y - min_y).max(1.0));
    let margin = (cw.max(ch) * 0.03).clamp(16.0, 400.0);
    let total_w = cw + margin * 2.0;
    let total_h = ch + margin * 2.0;
    let scale = (max_edge as f64 / total_w.max(total_h)).min(1.0);
    let out_w = ((total_w * scale).round() as u32).max(1);
    let out_h = ((total_h * scale).round() as u32).max(1);

    let mut canvas = RgbaImage::from_pixel(out_w, out_h, Rgba(bg));
    for item in items {
        let tw = (item.w * scale).round() as u32;
        let th = (item.h * scale).round() as u32;
        if tw < 1 || th < 1 {
            continue;
        }
        let Ok(img) = open_image(item.path) else { continue };
        let resized = img.resize_exact(tw, th, imageops::FilterType::Triangle).to_rgba8();
        let px = ((item.x - min_x + margin) * scale).round() as i64;
        let py = ((item.y - min_y + margin) * scale).round() as i64;
        imageops::overlay(&mut canvas, &resized, px, py);
    }
    let mut buf = Vec::new();
    DynamicImage::ImageRgba8(canvas)
        .write_to(&mut Cursor::new(&mut buf), image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    crate::util::atomic_write(dst, &buf).map_err(|e| e.to_string())?;
    Ok((out_w, out_h))
}

/// A render placed on a page, with its title for the PDF bookmark.
pub struct PageItem<'a> {
    pub path: &'a Path,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub title: String,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct PageOutputs {
    pub preview: Option<(u32, u32)>,
    pub pdf_pages: usize,
}

/// One pass over a page's renders (each decoded once): a composite preview
/// of the canvas and an overview PDF with one page per screen.
pub fn page_outputs(
    items: &[PageItem],
    bg: [u8; 4],
    preview_dst: Option<&Path>,
    pdf_dst: Option<&Path>,
    pdf_title: &str,
    preview_max_edge: u32,
    pdf_max_edge: u32,
) -> Result<PageOutputs, String> {
    if items.is_empty() {
        return Err("nothing to compose".into());
    }
    let min_x = items.iter().map(|i| i.x).fold(f64::INFINITY, f64::min);
    let min_y = items.iter().map(|i| i.y).fold(f64::INFINITY, f64::min);
    let max_x = items.iter().map(|i| i.x + i.w).fold(f64::NEG_INFINITY, f64::max);
    let max_y = items.iter().map(|i| i.y + i.h).fold(f64::NEG_INFINITY, f64::max);
    let (cw, ch) = ((max_x - min_x).max(1.0), (max_y - min_y).max(1.0));
    let margin = (cw.max(ch) * 0.03).clamp(16.0, 400.0);
    let (total_w, total_h) = (cw + margin * 2.0, ch + margin * 2.0);
    let scale = (preview_max_edge as f64 / total_w.max(total_h)).min(1.0);
    let (out_w, out_h) = (((total_w * scale).round() as u32).max(1), ((total_h * scale).round() as u32).max(1));
    let mut canvas = preview_dst.map(|_| RgbaImage::from_pixel(out_w, out_h, Rgba(bg)));

    let pdf_tmp = pdf_dst.map(crate::util::temp_sibling);
    let mut pdf = match &pdf_tmp {
        Some(p) => Some(crate::pdf::PdfWriter::create(p, pdf_title).map_err(|e| e.to_string())?),
        None => None,
    };

    for item in items {
        let Ok(img) = open_image(item.path) else { continue };
        if let Some(c) = canvas.as_mut() {
            let tw = (item.w * scale).round() as u32;
            let th = (item.h * scale).round() as u32;
            if tw >= 1 && th >= 1 {
                let resized = img.resize_exact(tw, th, imageops::FilterType::Triangle).to_rgba8();
                let px = ((item.x - min_x + margin) * scale).round() as i64;
                let py = ((item.y - min_y + margin) * scale).round() as i64;
                imageops::overlay(c, &resized, px, py);
            }
        }
        if let Some(w) = pdf.as_mut() {
            let (iw, ih) = img.dimensions();
            let sized = if iw.max(ih) > pdf_max_edge { img.resize(pdf_max_edge, pdf_max_edge, imageops::FilterType::Triangle) } else { img };
            let rgb = flatten(&sized, [255, 255, 255]);
            let jpeg = encode_jpeg(&rgb, 88)?;
            w.add_page(&crate::pdf::PdfImagePage {
                jpeg,
                px_width: rgb.width(),
                px_height: rgb.height(),
                width_pt: item.w.max(1.0),
                height_pt: item.h.max(1.0),
                title: item.title.clone(),
            })
            .map_err(|e| e.to_string())?;
        }
    }

    let mut out = PageOutputs::default();
    if let (Some(c), Some(dst)) = (canvas, preview_dst) {
        let mut buf = Vec::new();
        DynamicImage::ImageRgba8(c).write_to(&mut Cursor::new(&mut buf), image::ImageFormat::Png).map_err(|e| e.to_string())?;
        crate::util::atomic_write(dst, &buf).map_err(|e| e.to_string())?;
        out.preview = Some((out_w, out_h));
    }
    if let (Some(w), Some(tmp), Some(dst)) = (pdf, pdf_tmp, pdf_dst) {
        out.pdf_pages = w.page_count();
        if out.pdf_pages > 0 {
            w.finish().map_err(|e| e.to_string())?;
            std::fs::rename(&tmp, dst).map_err(|e| e.to_string())?;
        } else {
            drop(w);
            let _ = std::fs::remove_file(&tmp);
        }
    }
    Ok(out)
}

/// Pixel dimensions of an image file without decoding all of it.
pub fn dimensions(path: &Path) -> Option<(u32, u32)> {
    ImageReader::open(path).ok()?.with_guessed_format().ok()?.into_dimensions().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_png(path: &Path, w: u32, h: u32, color: [u8; 4]) {
        let img = RgbaImage::from_pixel(w, h, Rgba(color));
        img.save(path).unwrap();
    }

    #[test]
    fn thumbnails_and_composites() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.png");
        let b = dir.path().join("b.png");
        write_png(&a, 1200, 4000, [200, 40, 40, 255]);
        write_png(&b, 400, 400, [40, 40, 200, 128]);

        let t = make_thumbnail(&a).unwrap();
        assert_eq!(t.width, THUMB_MAX_W);
        assert_eq!(t.height, THUMB_MAX_H);
        assert_eq!((t.source_width, t.source_height), (1200, 4000));
        assert!(t.bytes.starts_with(&[0xFF, 0xD8, 0xFF]));

        let (jpeg, w, h) = jpeg_for_pdf(&a, 2000).unwrap();
        assert_eq!((w, h), (600, 2000));
        assert!(!jpeg.is_empty());

        let dst = dir.path().join("preview.png");
        let (w, h) = compose_page_preview(
            &[Placed { path: &a, x: 0.0, y: 0.0, w: 600.0, h: 1500.0 }, Placed { path: &b, x: 800.0, y: 100.0, w: 200.0, h: 200.0 }],
            [240, 240, 240, 255],
            &dst,
            1000,
        )
        .unwrap();
        assert!(w <= 1000 && h <= 1000);
        assert_eq!(dimensions(&dst), Some((w, h)));
    }
}
