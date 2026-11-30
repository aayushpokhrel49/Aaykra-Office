//! Raster-free PDF exporters for Writer, Calc, Slides, and the PDF flattener.

use office_core::{
    BlockKind, CellValue, DocColor, DocPoint, DocRect, InlineRun, InlineStyle, Orientation,
    PageSize, SlideElementKind, TextAlign, TextDocument, TextFrame, VerticalAlign, Workbook,
    SlideDeck,
};

use super::fonts::{PdfFontFace, measure_text};
use super::writer::{PdfOp, PdfPageContent, PdfWriter};
use super::{PdfAnnotation, PdfDocument, PdfItem};
use crate::{IoError, IoResult};

// ---------------------------------------------------------------------------
// Writer
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct Segment {
    text: String,
    style: InlineStyle,
    size: f32,
    bold: bool,
}

impl Segment {
    fn font(&self) -> PdfFontFace {
        PdfFontFace::from_style(
            self.bold || self.style.bold,
            self.style.italic,
            self.style.font_family.as_deref(),
        )
    }

    fn width(&self) -> f32 {
        self.font().measure(&self.text, self.size)
    }
}

struct TextLine {
    segments: Vec<Segment>,
    width: f32,
    height: f32,
}

fn layout_runs(
    runs: &[InlineRun],
    max_width: f32,
    default_size: f32,
    force_bold: bool,
) -> Vec<TextLine> {
    let mut pieces: Vec<Segment> = Vec::new();
    for run in runs {
        let size = run.style.font_size.unwrap_or(default_size);
        let mut word = String::new();
        let mut word_style = run.style.clone();
        let mut in_word = false;
        for ch in run.text.chars() {
            if ch == '\n' {
                if !word.is_empty() {
                    pieces.push(Segment {
                        text: std::mem::take(&mut word),
                        style: word_style.clone(),
                        size,
                        bold: force_bold,
                    });
                }
                in_word = false;
                pieces.push(Segment {
                    text: "\n".to_string(),
                    style: word_style.clone(),
                    size,
                    bold: force_bold,
                });
            } else if ch.is_whitespace() {
                if in_word && !word.is_empty() {
                    pieces.push(Segment {
                        text: std::mem::take(&mut word),
                        style: word_style.clone(),
                        size,
                        bold: force_bold,
                    });
                }
                in_word = false;
                pieces.push(Segment {
                    text: ch.to_string(),
                    style: word_style.clone(),
                    size,
                    bold: force_bold,
                });
            } else {
                if !in_word {
                    word_style = run.style.clone();
                }
                in_word = true;
                word.push(ch);
            }
        }
        if !word.is_empty() {
            pieces.push(Segment {
                text: word,
                style: word_style,
                size,
                bold: force_bold,
            });
        }
    }
    if pieces.is_empty() {
        pieces.push(Segment {
            text: String::new(),
            style: InlineStyle::default(),
            size: default_size,
            bold: force_bold,
        });
    }

    let mut lines: Vec<TextLine> = Vec::new();
    let mut current: Vec<Segment> = Vec::new();
    let mut current_width = 0.0f32;
    let mut line_height = default_size * 1.35;
    for piece in pieces {
        if piece.text == "\n" {
            lines.push(TextLine {
                segments: std::mem::take(&mut current),
                width: current_width,
                height: line_height,
            });
            current_width = 0.0;
            line_height = piece.size * 1.35;
            continue;
        }
        let is_space = piece.text.chars().all(char::is_whitespace);
        if is_space {
            if current.is_empty() {
                continue;
            }
            current.push(piece);
            continue;
        }
        let width = piece.width();
        if current_width + width > max_width && !current.is_empty() {
            while current
                .last()
                .map(|segment| segment.text.chars().all(char::is_whitespace))
                .unwrap_or(false)
            {
                current.pop();
            }
            lines.push(TextLine {
                segments: std::mem::take(&mut current),
                width: current_width,
                height: line_height,
            });
            current_width = 0.0;
            line_height = piece.size * 1.35;
        }
        if width > max_width && current.is_empty() {
            // Break an overlong word at character boundaries.
            let mut chunk = String::new();
            let mut chunk_width = 0.0f32;
            for ch in piece.text.chars() {
                let mut candidate = chunk.clone();
                candidate.push(ch);
                let candidate_width = piece.font().measure(&candidate, piece.size);
                if candidate_width > max_width && !chunk.is_empty() {
                    lines.push(TextLine {
                        segments: vec![Segment {
                            text: std::mem::take(&mut chunk),
                            style: piece.style.clone(),
                            size: piece.size,
                            bold: piece.bold,
                        }],
                        width: chunk_width,
                        height: line_height,
                    });
                    chunk_width = 0.0;
                    line_height = piece.size * 1.35;
                }
                chunk.push(ch);
                chunk_width = piece.font().measure(&chunk, piece.size);
            }
            if !chunk.is_empty() {
                current.push(Segment {
                    text: chunk,
                    style: piece.style.clone(),
                    size: piece.size,
                    bold: piece.bold,
                });
                current_width = chunk_width;
            }
        } else {
            current_width += width;
            line_height = line_height.max(piece.size * 1.35);
            current.push(piece);
        }
    }
    while current
        .last()
        .map(|segment| segment.text.chars().all(char::is_whitespace))
        .unwrap_or(false)
    {
        current.pop();
    }
    lines.push(TextLine {
        segments: current,
        width: current_width,
        height: line_height,
    });
    lines
}

pub fn writer_pdf(document: &TextDocument) -> IoResult<Vec<u8>> {
    let (page_width, page_height) = document.page.page_size_pt();
    let margins = document.page.margins;
    let content_width = (page_width - margins.left - margins.right).max(24.0);
    let content_bottom = page_height - margins.bottom;
    let mut pages: Vec<PdfPageContent> = Vec::new();
    let mut page = PdfPageContent {
        width: page_width,
        height: page_height,
        ops: Vec::new(),
    };
    let mut y = margins.top;
    let mut number_counter = 0u32;

    for block in &document.blocks {
        let default_size = block.kind.font_size_pt();
        let before = block.space_before.max(0.0);
        let after = block.space_after.max(0.0);
        if y + before > content_bottom && !page.ops.is_empty() {
            pages.push(std::mem::replace(
                &mut page,
                PdfPageContent {
                    width: page_width,
                    height: page_height,
                    ops: Vec::new(),
                },
            ));
            y = margins.top;
        }
        y += before;
        let indent = block.indent.max(0.0);
        let marker_width = if block.kind.is_list() { 20.0 } else { 0.0 };
        let quote_indent = if matches!(block.kind, BlockKind::Quote) { 14.0 } else { 0.0 };
        let text_x = margins.left + indent + marker_width + quote_indent;
        let max_width = (page_width - margins.right - text_x).max(40.0);
        let force_bold = block.kind.is_heading();
        let lines = layout_runs(&block.runs, max_width, default_size, force_bold);
        if block.kind.is_list() {
            if matches!(block.kind, BlockKind::Numbered) {
                number_counter = number_counter.saturating_add(1);
            } else {
                number_counter = 0;
            }
        } else if !matches!(block.kind, BlockKind::Numbered) {
            number_counter = 0;
        }
        if matches!(block.kind, BlockKind::Quote) {
            // The quote rule spans the paragraph height.
            let total_height: f32 = lines.iter().map(|line| line.height).sum();
            page.ops.push(PdfOp::Rect {
                rect: DocRect::new(margins.left + 2.0, y, 2.0, total_height.max(12.0)),
                fill: Some(DocColor::from_hex("#C9C1B0").unwrap_or(DocColor::BLACK)),
                stroke: None,
                stroke_width: 0.0,
            });
        }
        let mut first_line = true;
        for line in lines {
            let line_height = line.height.max(default_size * 1.1);
            if y + line_height > content_bottom && !page.ops.is_empty() {
                pages.push(std::mem::replace(
                    &mut page,
                    PdfPageContent {
                        width: page_width,
                        height: page_height,
                        ops: Vec::new(),
                    },
                ));
                y = margins.top;
            }
            if first_line && block.kind.is_list() {
                let marker = if matches!(block.kind, BlockKind::Numbered) {
                    format!("{number_counter}.")
                } else {
                    "•".to_string()
                };
                let style = line
                    .segments
                    .first()
                    .map(|segment| segment.style.clone())
                    .unwrap_or_default();
                let size = line
                    .segments
                    .first()
                    .map(|segment| segment.size)
                    .unwrap_or(default_size);
                let font = PdfFontFace::from_style(force_bold || style.bold, style.italic, style.font_family.as_deref());
                page.ops.push(PdfOp::Text {
                    x: margins.left + indent,
                    y: y + size * 0.82,
                    size,
                    color: DocColor::from_hex("#7A4E3C").unwrap_or(DocColor::BLACK),
                    font,
                    text: marker,
                });
            }
            let align = block.align;
            let start_x = match align {
                TextAlign::Center => text_x + (max_width - line.width).max(0.0) * 0.5,
                TextAlign::Right => text_x + (max_width - line.width).max(0.0),
                TextAlign::Left | TextAlign::Justify => text_x,
            };
            let baseline = y + line
                .segments
                .first()
                .map(|segment| segment.size)
                .unwrap_or(default_size)
                * 0.82;
            let mut x = start_x;
            for segment in &line.segments {
                if segment.text.is_empty() {
                    continue;
                }
                let font = segment.font();
                page.ops.push(PdfOp::Text {
                    x,
                    y: baseline,
                    size: segment.size,
                    color: segment
                        .style
                        .color
                        .unwrap_or_else(|| {
                            if matches!(block.kind, BlockKind::Quote) {
                                DocColor::from_hex("#59636F").unwrap_or(DocColor::BLACK)
                            } else {
                                DocColor::BLACK
                            }
                        }),
                    font,
                    text: segment.text.clone(),
                });
                x += segment.width();
            }
            y += line_height;
            first_line = false;
        }
        y += after;
        if block.kind.is_heading() {
            y = y.max(margins.top);
        }
    }
    pages.push(page);
    add_footers(&mut pages, &document.title);
    let mut writer = PdfWriter::new();
    writer.write_pages(&pages, &document.title, "Aaykra Office")
}

fn add_footers(pages: &mut [PdfPageContent], title: &str) {
    let count = pages.len();
    for (index, page) in pages.iter_mut().enumerate() {
        let color = DocColor::from_hex("#8C8578").unwrap_or(DocColor::BLACK);
        if !title.trim().is_empty() {
            page.ops.push(PdfOp::Text {
                x: 36.0,
                y: page.height - 18.0,
                size: 7.5,
                color,
                font: PdfFontFace::Helvetica,
                text: title.chars().take(90).collect(),
            });
        }
        let label = format!("{} / {}", index + 1, count);
        let width = PdfFontFace::Helvetica.measure(&label, 7.5);
        page.ops.push(PdfOp::Text {
            x: page.width - 36.0 - width,
            y: page.height - 18.0,
            size: 7.5,
            color,
            font: PdfFontFace::Helvetica,
            text: label,
        });
    }
}

// ---------------------------------------------------------------------------
// Workbook
// ---------------------------------------------------------------------------

pub fn workbook_pdf(workbook: &Workbook) -> IoResult<Vec<u8>> {
    let width = PageSize::A4.portrait_points().1;
    let height = PageSize::A4.portrait_points().0;
    let mut pages = Vec::new();
    let mut overall_page = 0usize;
    for (sheet_index, sheet) in workbook.sheets.iter().enumerate() {
        let bounds = sheet.used_bounds();
        let (min_col, min_row, max_col, max_row) = bounds.unwrap_or((0, 0, 8, 24));
        let cols = (min_col..=max_col.min(min_col.saturating_add(80))).collect::<Vec<_>>();
        let rows = (min_row..=max_row.min(min_row.saturating_add(400))).collect::<Vec<_>>();
        let margin = 34.0f32;
        let header_width = 28.0f32;
        let header_height = 18.0f32;
        let content_width = width - margin * 2.0 - header_width;
        let content_height = height - margin * 2.0 - header_height - 18.0;
        let col_width = |col: u32| (sheet.column_width(col) * 0.72).clamp(30.0, 170.0);
        let mut col_chunks: Vec<Vec<u32>> = Vec::new();
        let mut current = Vec::new();
        let mut used = 0.0f32;
        for col in cols {
            let width = col_width(col);
            if !current.is_empty() && used + width > content_width {
                col_chunks.push(std::mem::take(&mut current));
                used = 0.0;
            }
            if current.is_empty() {
                used = 0.0;
            }
            current.push(col);
            used += width;
        }
        if !current.is_empty() {
            col_chunks.push(current);
        }
        if col_chunks.is_empty() {
            col_chunks.push(vec![0]);
        }
        let mut row_chunks: Vec<Vec<u32>> = Vec::new();
        let mut current = Vec::new();
        let mut used = 0.0f32;
        let row_height = 20.0f32;
        for row in rows {
            if !current.is_empty() && used + row_height > content_height {
                row_chunks.push(std::mem::take(&mut current));
                used = 0.0;
            }
            current.push(row);
            used += row_height;
        }
        if !current.is_empty() {
            row_chunks.push(current);
        }
        if row_chunks.is_empty() {
            row_chunks.push(vec![0]);
        }

        for row_chunk in &row_chunks {
            for col_chunk in &col_chunks {
                overall_page += 1;
                let mut page = PdfPageContent {
                    width,
                    height,
                    ops: Vec::new(),
                };
                let mut x = margin;
                let top = margin + 10.0;
                let header_y = top + header_height;
                let table_width: f32 = col_chunk.iter().map(|col| col_width(*col)).sum();
                page.ops.push(PdfOp::Text {
                    x,
                    y: top + 8.0,
                    size: 11.0,
                    color: DocColor::BLACK,
                    font: PdfFontFace::HelveticaBold,
                    text: sheet.name.clone(),
                });
                page.ops.push(PdfOp::Rect {
                    rect: DocRect::new(x, top, header_width + table_width, header_height),
                    fill: Some(DocColor::from_hex("#E8E2D5").unwrap_or(DocColor::WHITE)),
                    stroke: Some(DocColor::from_hex("#C9C1B0").unwrap_or(DocColor::BLACK)),
                    stroke_width: 0.5,
                });
                page.ops.push(PdfOp::Text {
                    x: x + 4.0,
                    y: top + 12.5,
                    size: 7.5,
                    color: DocColor::from_hex("#6E6558").unwrap_or(DocColor::BLACK),
                    font: PdfFontFace::Helvetica,
                    text: format!("{}:{}", sheet_index + 1, row_chunk.first().copied().unwrap_or(0) + 1),
                });
                let mut cx = x + header_width;
                for col in col_chunk {
                    let cw = col_width(*col);
                    page.ops.push(PdfOp::Text {
                        x: cx + cw * 0.5 - 3.0,
                        y: top + 12.5,
                        size: 7.5,
                        color: DocColor::from_hex("#6E6558").unwrap_or(DocColor::BLACK),
                        font: PdfFontFace::HelveticaBold,
                        text: office_core::column_label(*col),
                    });
                    cx += cw;
                }
                let mut row_y = header_y;
                for row in row_chunk {
                    page.ops.push(PdfOp::Rect {
                        rect: DocRect::new(x, row_y, header_width, row_height),
                        fill: Some(DocColor::from_hex("#F4F0E6").unwrap_or(DocColor::WHITE)),
                        stroke: Some(DocColor::from_hex("#DDD6C8").unwrap_or(DocColor::BLACK)),
                        stroke_width: 0.4,
                    });
                    page.ops.push(PdfOp::Text {
                        x: x + 8.0,
                        y: row_y + 13.0,
                        size: 7.0,
                        color: DocColor::from_hex("#6E6558").unwrap_or(DocColor::BLACK),
                        font: PdfFontFace::Helvetica,
                        text: format!("{}", row + 1),
                    });
                    let mut cell_x = x + header_width;
                    for col in col_chunk {
                        let cw = col_width(*col);
                        let cell = sheet.cell((*col, *row));
                        if let Some(cell) = cell {
                            if let Some(fill) = cell.style.fill {
                                page.ops.push(PdfOp::Rect {
                                    rect: DocRect::new(cell_x, row_y, cw, row_height),
                                    fill: Some(fill),
                                    stroke: None,
                                    stroke_width: 0.0,
                                });
                            }
                            page.ops.push(PdfOp::Rect {
                                rect: DocRect::new(cell_x, row_y, cw, row_height),
                                fill: None,
                                stroke: Some(DocColor::from_hex("#DDD6C8").unwrap_or(DocColor::BLACK)),
                                stroke_width: 0.4,
                            });
                            let text = cell.value.display(cell.style.number_format);
                            if !text.is_empty() {
                                let font = PdfFontFace::from_style(cell.style.bold, cell.style.italic, None);
                                let size = 8.0;
                                let available = cw - 6.0;
                                let display = ellipsize(&text, font, size, available);
                                let text_width = font.measure(&display, size);
                                let tx = match cell.style.align {
                                    TextAlign::Center => cell_x + (cw - text_width) * 0.5,
                                    TextAlign::Right => cell_x + cw - text_width - 3.0,
                                    _ => cell_x + 3.0,
                                };
                                page.ops.push(PdfOp::Text {
                                    x: tx,
                                    y: row_y + 13.5,
                                    size,
                                    color: match cell.value {
                                        CellValue::Error(_) => DocColor::from_hex("#B3402E").unwrap_or(DocColor::BLACK),
                                        _ => cell.style.text_color.unwrap_or(DocColor::BLACK),
                                    },
                                    font,
                                    text: display,
                                });
                            }
                        } else {
                            page.ops.push(PdfOp::Rect {
                                rect: DocRect::new(cell_x, row_y, cw, row_height),
                                fill: None,
                                stroke: Some(DocColor::from_hex("#DDD6C8").unwrap_or(DocColor::BLACK)),
                                stroke_width: 0.4,
                            });
                        }
                        cell_x += cw;
                    }
                    row_y += row_height;
                }
                let label = format!("{} • page {overall_page}", sheet.name);
                page.ops.push(PdfOp::Text {
                    x: margin,
                    y: height - 18.0,
                    size: 7.5,
                    color: DocColor::from_hex("#8C8578").unwrap_or(DocColor::BLACK),
                    font: PdfFontFace::Helvetica,
                    text: label,
                });
                pages.push(page);
                if pages.len() > 400 {
                    break;
                }
            }
            if pages.len() > 400 {
                break;
            }
        }
        if pages.len() > 400 {
            break;
        }
    }
    if pages.is_empty() {
        pages.push(PdfPageContent {
            width,
            height,
            ops: Vec::new(),
        });
    }
    let mut writer = PdfWriter::new();
    writer.write_pages(&pages, &workbook.title, "Aaykra Office")
}

fn ellipsize(text: &str, font: PdfFontFace, size: f32, max_width: f32) -> String {
    if font.measure(text, size) <= max_width {
        return text.to_string();
    }
    let mut out = String::new();
    for ch in text.chars() {
        let mut candidate = out.clone();
        candidate.push(ch);
        candidate.push('…');
        if font.measure(&candidate, size) > max_width {
            break;
        }
        out.push(ch);
    }
    if out.is_empty() {
        text.chars().next().map(|ch| ch.to_string()).unwrap_or_default()
    } else {
        format!("{out}…")
    }
}

// ---------------------------------------------------------------------------
// Slides
// ---------------------------------------------------------------------------

pub fn deck_pdf(deck: &SlideDeck) -> IoResult<Vec<u8>> {
    let mut pages = Vec::new();
    for slide in &deck.slides {
        let mut page = PdfPageContent {
            width: deck.size.width.max(1.0),
            height: deck.size.height.max(1.0),
            ops: vec![PdfOp::Rect {
                rect: DocRect::new(0.0, 0.0, deck.size.width.max(1.0), deck.size.height.max(1.0)),
                fill: Some(slide.background),
                stroke: None,
                stroke_width: 0.0,
            }],
        };
        let mut elements = slide.elements.iter().collect::<Vec<_>>();
        elements.sort_by_key(|element| element.z);
        for element in elements {
            let rect = element.rect;
            match element.kind {
                SlideElementKind::Rectangle => {
                    page.ops.push(PdfOp::Rect {
                        rect,
                        fill: element.fill,
                        stroke: element.stroke,
                        stroke_width: element.stroke_width,
                    });
                }
                SlideElementKind::Ellipse => {
                    page.ops.push(PdfOp::Ellipse {
                        rect,
                        fill: element.fill,
                        stroke: element.stroke,
                        stroke_width: element.stroke_width,
                    });
                }
                SlideElementKind::Triangle => {
                    let points = vec![
                        DocPoint::new(rect.x + rect.width * 0.5, rect.y),
                        DocPoint::new(rect.right(), rect.bottom()),
                        DocPoint::new(rect.x, rect.bottom()),
                    ];
                    page.ops.push(PdfOp::Polygon {
                        points,
                        fill: element.fill,
                        stroke: element.stroke,
                        stroke_width: element.stroke_width,
                        closed: true,
                    });
                }
                SlideElementKind::Line => {
                    page.ops.push(PdfOp::Line {
                        from: DocPoint::new(rect.x, rect.y),
                        to: DocPoint::new(rect.right(), rect.bottom()),
                        color: element.stroke.unwrap_or(DocColor::BLACK),
                        width: element.stroke_width.max(1.0),
                    });
                }
                SlideElementKind::Image => {
                    page.ops.push(PdfOp::Rect {
                        rect,
                        fill: Some(DocColor::from_hex("#D8D2C4").unwrap_or(DocColor::WHITE)),
                        stroke: Some(DocColor::from_hex("#A89F8F").unwrap_or(DocColor::BLACK)),
                        stroke_width: 1.0,
                    });
                }
                SlideElementKind::TextBox => {
                    if let Some(fill) = element.fill {
                        page.ops.push(PdfOp::Rect {
                            rect,
                            fill: Some(fill),
                            stroke: element.stroke,
                            stroke_width: element.stroke_width,
                        });
                    } else if let Some(stroke) = element.stroke {
                        page.ops.push(PdfOp::Rect {
                            rect,
                            fill: None,
                            stroke: Some(stroke),
                            stroke_width: element.stroke_width,
                        });
                    }
                }
            }
            if let Some(frame) = &element.text {
                if let Some(text_ops) = text_frame_ops(frame, rect, element.fill) {
                    page.ops.extend(text_ops);
                }
            }
        }
        pages.push(page);
    }
    if pages.is_empty() {
        pages.push(PdfPageContent {
            width: deck.size.width,
            height: deck.size.height,
            ops: Vec::new(),
        });
    }
    let mut writer = PdfWriter::new();
    writer.write_pages(&pages, &deck.title, "Aaykra Office")
}

fn text_frame_ops(frame: &TextFrame, rect: DocRect, background: Option<DocColor>) -> Option<Vec<PdfOp>> {
    let padding = frame.padding.max(2.0);
    let max_width = (rect.width - padding * 2.0).max(20.0);
    let default_size = frame
        .runs
        .first()
        .and_then(|run| run.style.font_size)
        .unwrap_or(20.0);
    let lines = layout_runs(&frame.runs, max_width, default_size, false);
    let line_height = default_size * frame.line_height.max(1.0);
    let total_height = line_height * lines.len() as f32;
    let start_y = match frame.vertical_align {
        VerticalAlign::Top => rect.y + padding,
        VerticalAlign::Middle => rect.y + (rect.height - total_height).max(0.0) * 0.5,
        VerticalAlign::Bottom => rect.bottom() - padding - total_height,
    };
    let mut ops = Vec::new();
    let mut y = start_y;
    for line in lines {
        let start_x = match frame.align {
            TextAlign::Center => rect.x + padding + (max_width - line.width).max(0.0) * 0.5,
            TextAlign::Right => rect.x + padding + (max_width - line.width).max(0.0),
            _ => rect.x + padding,
        };
        let mut x = start_x;
        for segment in &line.segments {
            if segment.text.is_empty() {
                continue;
            }
            ops.push(PdfOp::Text {
                x,
                y: y + segment.size * 0.8,
                size: segment.size,
                color: segment
                    .style
                    .color
                    .unwrap_or_else(|| background.map(DocColor::readable_text).unwrap_or(DocColor::BLACK)),
                font: segment.font(),
                text: segment.text.clone(),
            });
            x += segment.width();
        }
        y += line_height;
    }
    Some(ops)
}

// ---------------------------------------------------------------------------
// Flattening
// ---------------------------------------------------------------------------

pub fn flatten_pdf(document: &PdfDocument, annotations: &[PdfAnnotation]) -> IoResult<Vec<u8>> {
    if document.pages.is_empty() {
        return Err(IoError::Pdf("nothing to export".to_string()));
    }
    let mut pages = Vec::new();
    for (page_index, page) in document.pages.iter().enumerate() {
        let mut ops = Vec::new();
        for item in &page.items {
            match item {
                PdfItem::Text(text) => {
                    ops.push(PdfOp::Text {
                        x: text.x,
                        y: text.y,
                        size: text.size,
                        color: text.color,
                        font: text.font,
                        text: text.text.clone(),
                    });
                }
                PdfItem::Path(path) => {
                    if path.points.len() >= 2 {
                        ops.push(PdfOp::Polygon {
                            points: path.points.clone(),
                            fill: path.fill,
                            stroke: path.stroke,
                            stroke_width: path.stroke_width,
                            closed: path.closed,
                        });
                    }
                }
                PdfItem::Image(image) => {
                    ops.push(PdfOp::Image {
                        rect: image.rect,
                        image: image.image.clone(),
                    });
                }
            }
        }
        for annotation in annotations.iter().filter(|annotation| annotation.page() == page_index) {
            match annotation {
                PdfAnnotation::Highlight { rects, color, .. } => {
                    let light = DocColor::rgb(
                        (color.r as f32 * 0.35 + 255.0 * 0.65) as u8,
                        (color.g as f32 * 0.35 + 255.0 * 0.65) as u8,
                        (color.b as f32 * 0.35 + 255.0 * 0.65) as u8,
                    );
                    for rect in rects {
                        ops.push(PdfOp::Rect {
                            rect: *rect,
                            fill: Some(light),
                            stroke: None,
                            stroke_width: 0.0,
                        });
                    }
                }
                PdfAnnotation::Ink { points, color, width, .. } => {
                    for pair in points.windows(2) {
                        if let [a, b] = pair {
                            ops.push(PdfOp::Line {
                                from: *a,
                                to: *b,
                                color: *color,
                                width: *width,
                            });
                        }
                    }
                }
                PdfAnnotation::Note { position, text, color, .. } => {
                    ops.push(PdfOp::Rect {
                        rect: DocRect::new(position.x, position.y, 18.0, 18.0),
                        fill: Some(*color),
                        stroke: Some(DocColor::BLACK),
                        stroke_width: 0.8,
                    });
                    ops.push(PdfOp::Text {
                        x: position.x + 22.0,
                        y: position.y + 12.0,
                        size: 8.0,
                        color: DocColor::BLACK,
                        font: PdfFontFace::Helvetica,
                        text: text.chars().take(120).collect(),
                    });
                }
            }
        }
        pages.push(PdfPageContent {
            width: page.width,
            height: page.height,
            ops,
        });
    }
    let mut writer = PdfWriter::new();
    writer.write_pages(&pages, &document.title, "Aaykra Office")
}
