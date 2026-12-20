#![forbid(unsafe_code)]

//! Pure-Rust PDF inspection and bounded rasterization backed by `hayro`.

use std::sync::Arc;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::{LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};

use super::{MAX_PDF_PAGES, MAX_PDF_RENDER_PIXELS, MAX_PDF_RENDER_SIDE, ReaderError};

/// Parsed PDF metadata and backing bytes ready for off-thread page rasterization.
#[derive(Clone)]
pub struct PdfDocument {
    bytes: Arc<Vec<u8>>,
    page_count: usize,
    page_sizes: Vec<(f32, f32)>,
}

impl PdfDocument {
    pub fn open(bytes: Vec<u8>) -> Result<Self, ReaderError> {
        let shared = Arc::new(bytes);
        let pdf = parse_pdf(Arc::clone(&shared))?;
        let pages = pdf.pages();
        let page_count = pages.len();
        if page_count == 0 {
            return Err(ReaderError::Empty("PDF"));
        }
        if page_count > MAX_PDF_PAGES {
            return Err(ReaderError::ResourceLimit("too many PDF pages"));
        }
        let page_sizes = pages
            .iter()
            .map(|page| {
                let (w, h) = page.render_dimensions();
                (w.max(1.0), h.max(1.0))
            })
            .collect();
        Ok(Self {
            bytes: shared,
            page_count,
            page_sizes,
        })
    }

    pub fn page_count(&self) -> usize {
        self.page_count
    }

    pub fn page_dimensions(&self, page_index: usize) -> (f32, f32) {
        self.page_sizes
            .get(page_index)
            .copied()
            .unwrap_or((612.0, 792.0))
    }

    pub fn shared_bytes(&self) -> Arc<Vec<u8>> {
        Arc::clone(&self.bytes)
    }

    /// Rasterizes one page to straight-alpha RGBA8 pixels on a white paper background, clamping
    /// scale so output stays within [`MAX_PDF_RENDER_SIDE`] and [`MAX_PDF_RENDER_PIXELS`].
    pub fn render_page_rgba(
        &self,
        page_index: usize,
        requested_scale: f32,
    ) -> Result<(u32, u32, Vec<u8>), ReaderError> {
        let pdf = parse_pdf(Arc::clone(&self.bytes))?;
        let cache = RenderCache::new();
        render_pdf_page(&pdf, &cache, page_index, requested_scale)
    }
}

pub(crate) fn parse_pdf(bytes: Arc<Vec<u8>>) -> Result<Pdf, ReaderError> {
    Pdf::new(bytes).map_err(|err| match err {
        LoadPdfError::Decryption(_) => ReaderError::Encrypted("PDF"),
        LoadPdfError::Invalid => ReaderError::Corrupt("invalid or damaged PDF".into()),
    })
}

pub(crate) fn clamped_pdf_scale(width: f32, height: f32, requested_scale: f32) -> f32 {
    let base_w = width.max(1.0);
    let base_h = height.max(1.0);
    let scale = if requested_scale.is_finite() {
        requested_scale.clamp(0.5, 4.0)
    } else {
        1.5
    };
    let side_cap = (MAX_PDF_RENDER_SIDE as f32 / base_w).min(MAX_PDF_RENDER_SIDE as f32 / base_h);
    let area_cap = ((MAX_PDF_RENDER_PIXELS as f32) / (base_w * base_h)).sqrt();
    scale.min(side_cap).min(area_cap).max(0.1)
}

pub(crate) fn render_pdf_page<'a>(
    pdf: &'a Pdf,
    cache: &RenderCache<'a>,
    page_index: usize,
    requested_scale: f32,
) -> Result<(u32, u32, Vec<u8>), ReaderError> {
    let page = pdf
        .pages()
        .get(page_index)
        .ok_or_else(|| ReaderError::Corrupt("PDF page out of range".into()))?;
    let (w, h) = page.render_dimensions();
    let scale = clamped_pdf_scale(w, h, requested_scale);
    let interpreter = InterpreterSettings::default();
    let render_settings = RenderSettings::default();
    let pixmap_settings = PixmapSettings {
        x_scale: scale,
        y_scale: scale,
        bg_color: WHITE,
    };
    let pixmap = render(
        page,
        cache,
        &interpreter,
        &render_settings,
        &pixmap_settings,
    );
    let out_w = u32::from(pixmap.width());
    let out_h = u32::from(pixmap.height());
    if out_w == 0 || out_h == 0 {
        return Err(ReaderError::Corrupt("PDF page rendered empty".into()));
    }
    let mut rgba = Vec::with_capacity(out_w as usize * out_h as usize * 4);
    for px in pixmap.data() {
        rgba.extend_from_slice(&[px.r, px.g, px.b, px.a]);
    }
    Ok((out_w, out_h, rgba))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_pdf() -> Vec<u8> {
        // Minimal valid single-page PDF 1.4 document.
        let mut pdf = Vec::new();
        pdf.extend_from_slice(b"%PDF-1.4\n");
        let mut offsets = Vec::new();
        let objs: &[&[u8]] = &[
            b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
            b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n",
            b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 300] /Contents 4 0 R /Resources << >> >>\nendobj\n",
            b"4 0 obj\n<< /Length 26 >>\nstream\n0.2 0.4 0.8 rg 20 20 100 100 re f\nendstream\nendobj\n",
        ];
        for obj in objs {
            offsets.push(pdf.len());
            pdf.extend_from_slice(obj);
        }
        let xref_pos = pdf.len();
        pdf.extend_from_slice(b"xref\n0 5\n0000000000 65535 f \n");
        for off in offsets {
            pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        pdf.extend_from_slice(
            format!("trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n")
                .as_bytes(),
        );
        pdf
    }

    #[test]
    fn renders_valid_pdf_page_within_bounds_and_rejects_corrupt() {
        let doc = PdfDocument::open(minimal_pdf()).unwrap();
        assert_eq!(doc.page_count(), 1);
        let (w, h) = doc.page_dimensions(0);
        assert_eq!((w, h), (200.0, 300.0));
        let (rw, rh, rgba) = doc.render_page_rgba(0, 1.0).unwrap();
        assert_eq!((rw, rh), (200, 300));
        assert_eq!(rgba.len(), 200 * 300 * 4);

        let huge_scale = clamped_pdf_scale(4000.0, 4000.0, 4.0);
        assert!(4000.0 * huge_scale <= MAX_PDF_RENDER_SIDE as f32 + 0.01);

        assert!(matches!(
            PdfDocument::open(b"not a pdf".to_vec()),
            Err(ReaderError::Corrupt(_))
        ));
    }
}
