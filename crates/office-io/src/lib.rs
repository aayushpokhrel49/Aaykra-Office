//! All file parsing, serialization, and cross-format conversion for Aaykra
//! Office. This crate is intentionally view-free: callers can run any of these
//! functions on a background executor.

mod csv;
mod docx;
mod markdown;
mod pptx;
mod text;
mod xlsx;
mod xml;
mod zip_util;

pub mod pdf;

use std::path::Path;

use office_core::{FileFormat, SlideDeck, TextDocument, Workbook};
use thiserror::Error;

pub use pdf::PdfDocument;

#[derive(Debug, Error)]
pub enum IoError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("zip error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("XML error: {0}")]
    Xml(#[from] quick_xml::Error),
    #[error("PDF error: {0}")]
    Pdf(String),
    #[error("image error: {0}")]
    Image(#[from] image::ImageError),
    #[error("unsupported file format: {0}")]
    UnsupportedFormat(String),
    #[error("missing archive entry: {0}")]
    MissingEntry(String),
    #[error("corrupt document: {0}")]
    Corrupt(String),
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error("{0}")]
    Other(String),
}

pub type IoResult<T> = Result<T, IoError>;

/// A parsed document. The variant tells the workspace which editor to create.
#[derive(Debug)]
pub enum LoadedDocument {
    Writer(TextDocument),
    Calc(Workbook),
    Slides(SlideDeck),
    Pdf(PdfDocument),
}

impl LoadedDocument {
    pub fn kind(&self) -> office_core::DocKind {
        match self {
            Self::Writer(_) => office_core::DocKind::Writer,
            Self::Calc(_) => office_core::DocKind::Calc,
            Self::Slides(_) => office_core::DocKind::Slides,
            Self::Pdf(_) => office_core::DocKind::Pdf,
        }
    }
}

pub fn load_from_path(path: &Path) -> IoResult<LoadedDocument> {
    let bytes = std::fs::read(path)?;
    let format = FileFormat::from_path(path)
        .ok_or_else(|| IoError::UnsupportedFormat(path.display().to_string()))?;
    load_from_bytes(format, &bytes)
}

pub fn load_from_bytes(format: FileFormat, bytes: &[u8]) -> IoResult<LoadedDocument> {
    match format {
        FileFormat::Markdown => Ok(LoadedDocument::Writer(markdown::parse(
            std::str::from_utf8(bytes)
                .map_err(|error| IoError::Corrupt(format!("markdown is not UTF-8: {error}")))?,
        ))),
        FileFormat::Text => Ok(LoadedDocument::Writer(text::parse(bytes))),
        FileFormat::Docx => Ok(LoadedDocument::Writer(docx::read(bytes)?)),
        FileFormat::Csv => Ok(LoadedDocument::Calc(csv::read(bytes)?)),
        FileFormat::Xlsx => Ok(LoadedDocument::Calc(xlsx::read(bytes)?)),
        FileFormat::Pptx => Ok(LoadedDocument::Slides(pptx::read(bytes)?)),
        FileFormat::Pdf => Ok(LoadedDocument::Pdf(PdfDocument::load(bytes)?)),
    }
}

pub fn save_writer(doc: &TextDocument, format: FileFormat) -> IoResult<Vec<u8>> {
    match format {
        FileFormat::Docx => docx::write(doc),
        FileFormat::Markdown => Ok(markdown::write(doc).into_bytes()),
        FileFormat::Text => Ok(text::write(doc).into_bytes()),
        FileFormat::Pdf => export_writer_pdf(doc),
        _ => Err(IoError::UnsupportedFormat(format.label().to_string())),
    }
}

pub fn save_workbook(workbook: &Workbook, format: FileFormat) -> IoResult<Vec<u8>> {
    match format {
        FileFormat::Xlsx => xlsx::write(workbook),
        FileFormat::Csv => Ok(csv::write(workbook).into_bytes()),
        FileFormat::Pdf => export_workbook_pdf(workbook),
        _ => Err(IoError::UnsupportedFormat(format.label().to_string())),
    }
}

pub fn save_deck(deck: &SlideDeck, format: FileFormat) -> IoResult<Vec<u8>> {
    match format {
        FileFormat::Pptx => pptx::write(deck),
        FileFormat::Pdf => export_deck_pdf(deck),
        _ => Err(IoError::UnsupportedFormat(format.label().to_string())),
    }
}

pub fn export_writer_pdf(doc: &TextDocument) -> IoResult<Vec<u8>> {
    pdf::export::writer_pdf(doc)
}

pub fn export_workbook_pdf(workbook: &Workbook) -> IoResult<Vec<u8>> {
    pdf::export::workbook_pdf(workbook)
}

pub fn export_deck_pdf(deck: &SlideDeck) -> IoResult<Vec<u8>> {
    pdf::export::deck_pdf(deck)
}

/// Write bytes atomically: a sibling temporary file is flushed and renamed.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> IoResult<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| IoError::Invalid("file name is not valid UTF-8".into()))?;
    let temp = parent.join(format!(".{file_name}.tmp"));
    std::fs::write(&temp, bytes)?;
    std::fs::rename(&temp, path)?;
    Ok(())
}
