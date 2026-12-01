//! Pure-Rust PDF reading, rendering, annotation, and writing.
//!
//! PDFs are parsed into a compact display list (text, vector paths, and
//! images) so the editor can paint them through the shared canvas. Original
//! bytes are retained so ordinary annotation saves can append an incremental
//! update instead of rewriting the document.

pub mod export;
pub mod fonts;
pub mod ops;
mod parser;
pub mod writer;

use std::sync::Arc;

use office_core::{DocColor, DocPoint, DocRect};
use serde::{Deserialize, Serialize};

use crate::{IoError, IoResult};

pub use fonts::PdfFontFace;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PdfImageFormat {
    Jpeg,
    Png,
    Raw,
}

#[derive(Clone, Debug)]
pub struct PdfImage {
    pub data: Arc<Vec<u8>>,
    pub format: PdfImageFormat,
}

#[derive(Clone, Debug)]
pub struct PdfText {
    /// Left edge of the text, measured from the top-left of the page.
    pub x: f32,
    /// Baseline, measured from the top-left of the page.
    pub y: f32,
    pub size: f32,
    pub color: DocColor,
    pub font: PdfFontFace,
    pub text: String,
    /// Clockwise rotation in degrees. Most PDFs use zero.
    pub rotation: f32,
}

#[derive(Clone, Debug)]
pub struct PdfPath {
    pub points: Vec<DocPoint>,
    pub closed: bool,
    pub fill: Option<DocColor>,
    pub stroke: Option<DocColor>,
    pub stroke_width: f32,
}

#[derive(Clone, Debug)]
pub enum PdfItem {
    Text(PdfText),
    Path(PdfPath),
    Image(PdfImageRect),
}

#[derive(Clone, Debug)]
pub struct PdfImageRect {
    pub rect: DocRect,
    pub image: PdfImage,
}

#[derive(Clone, Debug)]
pub(crate) struct PageSource {
    pub object: (u32, u16),
    pub dict: parser::Value,
}

#[derive(Clone, Debug)]
pub struct PdfPage {
    pub width: f32,
    pub height: f32,
    pub rotation: i32,
    pub items: Vec<PdfItem>,
    pub(crate) source: Option<PageSource>,
}

#[derive(Clone, Debug, Default)]
pub struct PdfDocument {
    pub title: String,
    pub version: String,
    pub pages: Vec<PdfPage>,
    pub original: Option<Arc<Vec<u8>>>,
    pub(crate) startxref: usize,
    pub(crate) root: Option<(u32, u16)>,
    pub(crate) max_object: u32,
    pub encrypted: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PdfAnnotation {
    Highlight {
        page: usize,
        rects: Vec<DocRect>,
        color: DocColor,
    },
    Ink {
        page: usize,
        points: Vec<DocPoint>,
        color: DocColor,
        width: f32,
    },
    Note {
        page: usize,
        position: DocPoint,
        text: String,
        color: DocColor,
    },
}

impl PdfAnnotation {
    pub fn page(&self) -> usize {
        match self {
            Self::Highlight { page, .. } | Self::Ink { page, .. } | Self::Note { page, .. } => {
                *page
            }
        }
    }
}

impl PdfDocument {
    pub fn load(bytes: &[u8]) -> IoResult<Self> {
        parser::parse(bytes)
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    pub fn page(&self, index: usize) -> Option<&PdfPage> {
        self.pages.get(index)
    }

    /// Flatten the display list and annotations into a brand-new PDF.
    pub fn export_flattened(&self, annotations: &[PdfAnnotation]) -> IoResult<Vec<u8>> {
        export::flatten_pdf(self, annotations)
    }

    /// Preserve the original document and append an incremental update with
    /// annotation objects. Falls back to a flattened export when the source
    /// package cannot be updated safely.
    pub fn save_incremental(&self, annotations: &[PdfAnnotation]) -> IoResult<Vec<u8>> {
        match self.original.as_ref() {
            Some(original) if !self.encrypted => {
                parser::append_annotations(original, self, annotations)
                    .or_else(|_| self.export_flattened(annotations))
            }
            _ => self.export_flattened(annotations),
        }
    }

    pub fn blank_page(width: f32, height: f32) -> Self {
        Self {
            title: "Untitled PDF".to_string(),
            version: "1.7".to_string(),
            pages: vec![PdfPage {
                width,
                height,
                rotation: 0,
                items: Vec::new(),
                source: None,
            }],
            original: None,
            startxref: 0,
            root: None,
            max_object: 0,
            encrypted: false,
        }
    }
}

impl PdfPage {
    pub fn plain_text(&self) -> String {
        let mut text = String::new();
        let mut last_y: Option<f32> = None;
        for item in &self.items {
            if let PdfItem::Text(item) = item {
                if last_y.map(|y| (y - item.y).abs() > item.size * 0.9).unwrap_or(true) {
                    if !text.ends_with('\n') && !text.is_empty() {
                        text.push('\n');
                    }
                } else if !text.ends_with(' ') && !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(&item.text);
                last_y = Some(item.y);
            }
        }
        text
    }
}

pub(crate) fn normalize_rotation(degrees: i32) -> i32 {
    degrees.rem_euclid(360)
}

pub fn blank_pdf_document(width: f32, height: f32) -> PdfDocument {
    PdfDocument::blank_page(width, height)
}

pub fn merge_documents(documents: &[PdfDocument], title: &str) -> IoResult<PdfDocument> {
    let mut pages = Vec::new();
    for document in documents {
        pages.extend(document.pages.iter().cloned());
    }
    if pages.is_empty() {
        return Err(IoError::Invalid("no PDF pages to merge".to_string()));
    }
    Ok(PdfDocument {
        title: title.to_string(),
        version: "1.7".to_string(),
        pages,
        original: None,
        startxref: 0,
        root: None,
        max_object: 0,
        encrypted: false,
    })
}

pub fn split_document(document: &PdfDocument) -> IoResult<Vec<PdfDocument>> {
    if document.pages.is_empty() {
        return Err(IoError::Invalid("PDF has no pages".to_string()));
    }
    Ok(document
        .pages
        .iter()
        .enumerate()
        .map(|(index, page)| PdfDocument {
            title: format!("{} — page {}", document.title, index + 1),
            version: "1.7".to_string(),
            pages: vec![page.clone()],
            original: None,
            startxref: 0,
            root: None,
            max_object: 0,
            encrypted: false,
        })
        .collect())
}

pub fn images_to_pdf(images: &[(Vec<u8>, f32, f32)]) -> IoResult<Vec<u8>> {
    let mut writer = writer::PdfWriter::new();
    let mut pages = Vec::new();
    for (data, width, height) in images {
        let image = PdfImage {
            data: Arc::new(data.clone()),
            format: detect_image_format(data),
        };
        let size = fit_size(*width, *height, 595.28, 841.89);
        pages.push(writer::PdfPageContent {
            width: 595.28,
            height: 841.89,
            ops: vec![writer::PdfOp::Image {
                rect: DocRect::new(0.0, 0.0, size.0, size.1),
                image,
            }],
        });
    }
    if pages.is_empty() {
        return Err(IoError::Invalid("no images to export".to_string()));
    }
    writer.write_pages(&pages, "Images", "Aaykra Office")
}

fn detect_image_format(data: &[u8]) -> PdfImageFormat {
    if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        PdfImageFormat::Jpeg
    } else if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        PdfImageFormat::Png
    } else {
        PdfImageFormat::Raw
    }
}

fn fit_size(width: f32, height: f32, max_width: f32, max_height: f32) -> (f32, f32) {
    if width <= 0.0 || height <= 0.0 {
        return (max_width, max_height);
    }
    let scale = (max_width / width).min(max_height / height);
    (width * scale, height * scale)
}

#[cfg(test)]
mod tests;
