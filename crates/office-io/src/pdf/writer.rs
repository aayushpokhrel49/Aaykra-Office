//! Low-level PDF writer used by every export path and by PDF flattening.

use std::collections::HashMap;
use std::io::Write;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use image::GenericImageView;
use office_core::{DocColor, DocPoint, DocRect};

use super::{PdfImage, PdfImageFormat};
use super::fonts::{PdfFontFace, to_winansi};
use crate::{IoError, IoResult};

#[derive(Clone, Debug)]
pub enum PdfOp {
    Text {
        x: f32,
        y: f32,
        size: f32,
        color: DocColor,
        font: PdfFontFace,
        text: String,
    },
    Rect {
        rect: DocRect,
        fill: Option<DocColor>,
        stroke: Option<DocColor>,
        stroke_width: f32,
    },
    Line {
        from: DocPoint,
        to: DocPoint,
        color: DocColor,
        width: f32,
    },
    Polygon {
        points: Vec<DocPoint>,
        fill: Option<DocColor>,
        stroke: Option<DocColor>,
        stroke_width: f32,
        closed: bool,
    },
    Ellipse {
        rect: DocRect,
        fill: Option<DocColor>,
        stroke: Option<DocColor>,
        stroke_width: f32,
    },
    Image {
        rect: DocRect,
        image: PdfImage,
    },
}

#[derive(Clone, Debug)]
pub struct PdfPageContent {
    pub width: f32,
    pub height: f32,
    pub ops: Vec<PdfOp>,
}

#[derive(Default)]
pub struct PdfWriter {
    objects: Vec<(u32, Vec<u8>)>,
    next_object: u32,
    font_objects: HashMap<PdfFontFace, u32>,
    image_objects: HashMap<u64, u32>,
}

impl PdfWriter {
    pub fn new() -> Self {
        Self {
            objects: Vec::new(),
            next_object: 1,
            font_objects: HashMap::new(),
            image_objects: HashMap::new(),
        }
    }

    fn add_object(&mut self, body: Vec<u8>) -> u32 {
        let id = self.next_object;
        self.next_object = self.next_object.saturating_add(1);
        self.objects.push((id, body));
        id
    }

    fn font_ref(&mut self, font: PdfFontFace) -> u32 {
        if let Some(id) = self.font_objects.get(&font) {
            return *id;
        }
        let body = format!(
            "<< /Type /Font /Subtype /Type1 /BaseFont /{} /Encoding /WinAnsiEncoding >>",
            font.base_name()
        )
        .into_bytes();
        let id = self.add_object(body);
        self.font_objects.insert(font, id);
        id
    }

    pub fn write_pages(
        &mut self,
        pages: &[PdfPageContent],
        title: &str,
        author: &str,
    ) -> IoResult<Vec<u8>> {
        let mut page_ids = Vec::with_capacity(pages.len());
        let mut all_fonts = Vec::new();
        for font in PdfFontFace::all() {
            all_fonts.push((font, self.font_ref(font)));
        }

        for page in pages {
            let width = page.width.max(1.0);
            let height = page.height.max(1.0);
            let content = self.render_content(page)?;
            let compressed = deflate(&content)?;
            let content_id = self.add_object(stream_object(&compressed, "/Filter /FlateDecode"));
            let mut resources = String::from("<< /Font << ");
            for (font, id) in &all_fonts {
                resources.push_str(&format!("/{} {} 0 R ", font.resource_name(), id));
            }
            resources.push_str(">> >>");
            let page_body = format!(
                "<< /Type /Page /Parent 0 0 R /MediaBox [0 0 {width:.3} {height:.3}] /Contents {content_id} 0 R /Resources {resources} >>"
            )
            .into_bytes();
            let page_id = self.add_object(page_body);
            page_ids.push(page_id);
        }

        let kids = page_ids
            .iter()
            .map(|id| format!("{id} 0 R"))
            .collect::<Vec<_>>()
            .join(" ");
        let pages_id = self.add_object(
            format!(
                "<< /Type /Pages /Kids [{}] /Count {} >>",
                kids,
                page_ids.len().max(1)
            )
            .into_bytes(),
        );
        for (id, body) in &mut self.objects {
            if page_ids.contains(id) {
                let text = String::from_utf8_lossy(body).replace("/Parent 0 0 R", &format!("/Parent {pages_id} 0 R"));
                *body = text.into_bytes();
            }
        }
        let catalog_id = self.add_object(
            format!("<< /Type /Catalog /Pages {pages_id} 0 R >>").into_bytes(),
        );
        let info_id = self.add_object(
            format!(
                "<< /Title ({}) /Author ({}) /Producer (Aaykra Office) /Creator (Aaykra Office) >>",
                escape_literal(title),
                escape_literal(author)
            )
            .into_bytes(),
        );
        self.finish(catalog_id, info_id)
    }

    fn render_content(&mut self, page: &PdfPageContent) -> IoResult<Vec<u8>> {
        let mut out = Vec::new();
        for op in &page.ops {
            match op {
                PdfOp::Text {
                    x,
                    y,
                    size,
                    color,
                    font,
                    text,
                } => {
                    if text.is_empty() {
                        continue;
                    }
                    let encoded = to_winansi(text);
                    if encoded.is_empty() {
                        continue;
                    }
                    let baseline = page.height - *y;
                    let _ = write!(
                        out,
                        "BT /{} {:.2} Tf {:.4} {:.4} {:.4} rg 1 0 0 1 {:.3} {:.3} Tm (",
                        font.resource_name(),
                        size.max(0.1),
                        color.r as f32 / 255.0,
                        color.g as f32 / 255.0,
                        color.b as f32 / 255.0,
                        x,
                        baseline
                    );
                    write_literal(&mut out, &encoded);
                    out.extend_from_slice(b") Tj ET\n");
                }
                PdfOp::Rect {
                    rect,
                    fill,
                    stroke,
                    stroke_width,
                } => {
                    out.extend_from_slice(b"q ");
                    if let Some(fill) = fill {
                        color_fill(&mut out, *fill);
                    }
                    out.extend_from_slice(
                        format!(
                            "{:.3} {:.3} {:.3} {:.3} re ",
                            rect.x,
                            page.height - rect.bottom(),
                            rect.width.max(0.0),
                            rect.height.max(0.0)
                        )
                        .as_bytes(),
                    );
                    if fill.is_some() {
                        out.extend_from_slice(b"f ");
                    }
                    if let Some(stroke) = stroke {
                        color_stroke(&mut out, *stroke);
                        out.extend_from_slice(
                            format!("{:.2} w S ", stroke_width.max(0.1)).as_bytes(),
                        );
                    }
                    out.extend_from_slice(b"Q\n");
                }
                PdfOp::Line {
                    from,
                    to,
                    color,
                    width,
                } => {
                    color_stroke(&mut out, *color);
                    out.extend_from_slice(
                        format!(
                            "{:.2} w {:.3} {:.3} m {:.3} {:.3} l S\n",
                            width.max(0.1),
                            from.x,
                            page.height - from.y,
                            to.x,
                            page.height - to.y
                        )
                        .as_bytes(),
                    );
                }
                PdfOp::Polygon {
                    points,
                    fill,
                    stroke,
                    stroke_width,
                    closed,
                } => {
                    if points.len() < 2 {
                        continue;
                    }
                    out.extend_from_slice(b"q ");
                    if let Some(fill) = fill {
                        color_fill(&mut out, *fill);
                    }
                    if let Some(first) = points.first() {
                        out.extend_from_slice(
                            format!("{:.3} {:.3} m ", first.x, page.height - first.y).as_bytes(),
                        );
                    }
                    for point in points.iter().skip(1) {
                        out.extend_from_slice(
                            format!("{:.3} {:.3} l ", point.x, page.height - point.y).as_bytes(),
                        );
                    }
                    if *closed {
                        out.extend_from_slice(b"h ");
                    }
                    if fill.is_some() {
                        out.extend_from_slice(b"f ");
                    }
                    if let Some(stroke) = stroke {
                        color_stroke(&mut out, *stroke);
                        out.extend_from_slice(
                            format!("{:.2} w S ", stroke_width.max(0.1)).as_bytes(),
                        );
                    }
                    out.extend_from_slice(b"Q\n");
                }
                PdfOp::Ellipse {
                    rect,
                    fill,
                    stroke,
                    stroke_width,
                } => {
                    out.extend_from_slice(b"q ");
                    if let Some(fill) = fill {
                        color_fill(&mut out, *fill);
                    }
                    let cx = rect.x + rect.width * 0.5;
                    let cy = page.height - (rect.y + rect.height * 0.5);
                    let rx = rect.width.abs() * 0.5;
                    let ry = rect.height.abs() * 0.5;
                    let k = 0.552_284_8;
                    out.extend_from_slice(
                        format!(
                            "{:.3} {:.3} m {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c h ",
                            cx + rx, cy,
                            cx + rx, cy + ry * k, cx + rx * k, cy + ry, cx, cy + ry,
                            cx - rx * k, cy + ry, cx - rx, cy + ry * k, cx - rx, cy,
                            cx - rx, cy - ry * k, cx - rx * k, cy - ry, cx, cy - ry,
                            cx + rx * k, cy - ry, cx + rx, cy - ry * k, cx + rx, cy
                        )
                        .as_bytes(),
                    );
                    if fill.is_some() {
                        out.extend_from_slice(b"f ");
                    }
                    if let Some(stroke) = stroke {
                        color_stroke(&mut out, *stroke);
                        out.extend_from_slice(
                            format!("{:.2} w S ", stroke_width.max(0.1)).as_bytes(),
                        );
                    }
                    out.extend_from_slice(b"Q\n");
                }
                PdfOp::Image { rect, image } => {
                    let image_id = self.image_ref(image)?;
                    out.extend_from_slice(
                        format!(
                            "q {:.3} 0 0 {:.3} {:.3} {:.3} cm /Im{} Do Q\n",
                            rect.width.max(0.0),
                            rect.height.max(0.0),
                            rect.x,
                            page.height - rect.bottom(),
                            image_id
                        )
                        .as_bytes(),
                    );
                }
            }
        }
        Ok(out)
    }

    fn image_ref(&mut self, image: &PdfImage) -> IoResult<u32> {
        let key = image_key(&image.data);
        if let Some(id) = self.image_objects.get(&key) {
            return Ok(*id);
        }
        let id = match image.format {
            PdfImageFormat::Jpeg => {
                let decoded = image::load_from_memory(&image.data)?;
                let (width, height) = decoded.dimensions();
                let mut body = Vec::new();
                body.extend_from_slice(
                    format!(
                        "<< /Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
                        image.data.len()
                    )
                    .as_bytes(),
                );
                body.extend_from_slice(&image.data);
                body.extend_from_slice(b"\nendstream");
                self.add_object(body)
            }
            PdfImageFormat::Png | PdfImageFormat::Raw => {
                let decoded = image::load_from_memory(&image.data)?;
                let (width, height) = decoded.dimensions();
                let rgba = decoded.to_rgba8();
                let mut rgb = Vec::with_capacity((width * height * 3) as usize);
                for pixel in rgba.pixels() {
                    let alpha = pixel[3] as f32 / 255.0;
                    let blend = |value: u8| {
                        ((value as f32 * alpha + 255.0 * (1.0 - alpha)).clamp(0.0, 255.0))
                            as u8
                    };
                    rgb.push(blend(pixel[0]));
                    rgb.push(blend(pixel[1]));
                    rgb.push(blend(pixel[2]));
                }
                let compressed = deflate(&rgb)?;
                let mut body = Vec::new();
                body.extend_from_slice(
                    format!(
                        "<< /Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>\nstream\n",
                        compressed.len()
                    )
                    .as_bytes(),
                );
                body.extend_from_slice(&compressed);
                body.extend_from_slice(b"\nendstream");
                self.add_object(body)
            }
        };
        self.image_objects.insert(key, id);
        Ok(id)
    }

    fn finish(&mut self, catalog_id: u32, info_id: u32) -> IoResult<Vec<u8>> {
        let mut out = Vec::new();
        out.extend_from_slice(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n");
        let mut offsets = HashMap::new();
        self.objects.sort_by_key(|(id, _)| *id);
        for (id, body) in &self.objects {
            offsets.insert(*id, out.len());
            out.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref_offset = out.len();
        let max_id = self.next_object.saturating_sub(1).max(1);
        out.extend_from_slice(format!("xref\n0 {}\n", max_id + 1).as_bytes());
        out.extend_from_slice(b"0000000000 65535 f \n");
        for id in 1..=max_id {
            match offsets.get(&id) {
                Some(offset) => out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes()),
                None => out.extend_from_slice(b"0000000000 65535 f \n"),
            }
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root {catalog_id} 0 R /Info {info_id} 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
                max_id + 1
            )
            .as_bytes(),
        );
        Ok(out)
    }
}

fn color_fill(out: &mut Vec<u8>, color: DocColor) {
    out.extend_from_slice(
        format!(
            "{:.4} {:.4} {:.4} rg ",
            color.r as f32 / 255.0,
            color.g as f32 / 255.0,
            color.b as f32 / 255.0
        )
        .as_bytes(),
    );
}

fn color_stroke(out: &mut Vec<u8>, color: DocColor) {
    out.extend_from_slice(
        format!(
            "{:.4} {:.4} {:.4} RG ",
            color.r as f32 / 255.0,
            color.g as f32 / 255.0,
            color.b as f32 / 255.0
        )
        .as_bytes(),
    );
}

fn stream_object(data: &[u8], extra: &str) -> Vec<u8> {
    let mut body = Vec::with_capacity(data.len() + 96);
    body.extend_from_slice(format!("<< /Length {} {extra} >>\nstream\n", data.len()).as_bytes());
    body.extend_from_slice(data);
    body.extend_from_slice(b"\nendstream");
    body
}

pub fn deflate(data: &[u8]) -> IoResult<Vec<u8>> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data)?;
    encoder.finish().map_err(IoError::Io)
}

fn write_literal(out: &mut Vec<u8>, data: &[u8]) {
    for &byte in data {
        match byte {
            b'(' | b')' | b'\\' => {
                out.push(b'\\');
                out.push(byte);
            }
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\t' => out.extend_from_slice(b"\\t"),
            0x20..=0x7E | 0x80..=0xFF => out.push(byte),
            _ => out.extend_from_slice(format!("\\{:03o}", byte).as_bytes()),
        }
    }
}

fn escape_literal(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        match ch {
            '(' | ')' | '\\' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

fn image_key(data: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in data.iter().take(4096) {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash ^= data.len() as u64;
    hash
}
