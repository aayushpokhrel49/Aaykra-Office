//! Round-trip tests for the pure-Rust PDF stack.

use office_core::{DocColor, DocPoint, DocRect};

use super::writer::{PdfOp, PdfPageContent, PdfWriter};
use super::{PdfAnnotation, PdfDocument, PdfImageFormat};

fn sample_pdf() -> Vec<u8> {
    let mut writer = PdfWriter::new();
    let page = PdfPageContent {
        width: 200.0,
        height: 200.0,
        ops: vec![
            PdfOp::Text {
                x: 20.0,
                y: 40.0,
                size: 12.0,
                color: DocColor::BLACK,
                font: super::PdfFontFace::Helvetica,
                text: "Hello Aaykra".to_string(),
            },
            PdfOp::Rect {
                rect: DocRect::new(10.0, 10.0, 40.0, 20.0),
                fill: Some(DocColor::rgb(200, 100, 50)),
                stroke: None,
                stroke_width: 0.0,
            },
        ],
    };
    writer
        .write_pages(&[page], "Sample", "Aaykra Office")
        .expect("writer should produce a PDF")
}

#[test]
fn parse_writer_output() {
    let bytes = sample_pdf();
    let document = PdfDocument::load(&bytes).expect("PDF should parse");
    assert_eq!(document.page_count(), 1);
    let page = document.page(0).expect("page exists");
    assert!((page.width - 200.0).abs() < 0.1);
    assert!(page.plain_text().contains("Hello Aaykra"));
}

#[test]
fn flatten_annotations() {
    let bytes = sample_pdf();
    let document = PdfDocument::load(&bytes).expect("PDF should parse");
    let annotation = PdfAnnotation::Note {
        page: 0,
        position: DocPoint::new(30.0, 30.0),
        text: "Review this".to_string(),
        color: DocColor::rgb(255, 200, 0),
    };
    let flattened = document
        .export_flattened(&[annotation])
        .expect("flatten should work");
    let reparsed = PdfDocument::load(&flattened).expect("flattened PDF should parse");
    assert!(reparsed.page(0).expect("page").plain_text().contains("Review this"));
}

#[test]
fn merge_and_split_pages() {
    let first = sample_pdf();
    let second = sample_pdf();
    let merged = crate::merge_pdfs(&[first, second]).expect("merge should work");
    let document = PdfDocument::load(&merged).expect("merged PDF should parse");
    assert_eq!(document.page_count(), 2);
    let parts = crate::split_pdf(&merged).expect("split should work");
    assert_eq!(parts.len(), 2);
    for part in parts {
        let split = PdfDocument::load(&part).expect("part should parse");
        assert_eq!(split.page_count(), 1);
    }
}

#[test]
fn incremental_save_preserves_original_prefix() {
    let bytes = sample_pdf();
    let document = PdfDocument::load(&bytes).expect("PDF should parse");
    let annotation = PdfAnnotation::Highlight {
        page: 0,
        rects: vec![DocRect::new(20.0, 35.0, 60.0, 12.0)],
        color: DocColor::rgb(255, 220, 0),
    };
    let saved = document
        .save_incremental(&[annotation])
        .expect("incremental save should work");
    assert!(saved.starts_with(&bytes));
    let reparsed = PdfDocument::load(&saved).expect("saved PDF should parse");
    assert_eq!(reparsed.page_count(), 1);
}

#[test]
fn image_format_detection() {
    use super::detect_image_format;
    assert_eq!(detect_image_format(&[0xFF, 0xD8, 0xFF]), PdfImageFormat::Jpeg);
    assert_eq!(
        detect_image_format(b"\x89PNG\r\n\x1a\nmore"),
        PdfImageFormat::Png
    );
    assert_eq!(detect_image_format(b"raw"), PdfImageFormat::Raw);
}

