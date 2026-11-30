//! PresentationML (`.pptx`) import/export.
//!
//! The importer flattens each slide's shape tree into the shared slide model:
//! text, fills, strokes, preset geometry, rotation, and z-order. The writer
//! produces a minimal but valid presentation package with a master, blank
//! layout, and theme so that PowerPoint and LibreOffice open it cleanly.

use std::collections::{BTreeMap, HashMap};

use office_core::{
    DocColor, DocRect, InlineRun, InlineStyle, Slide, SlideDeck, SlideElement, SlideElementKind,
    SlideSize, TextAlign, TextFrame, VerticalAlign,
};
use quick_xml::Reader;
use quick_xml::events::Event;

use crate::{IoError, IoResult, xml, zip_util};

#[derive(Default)]
struct ShapeDraft {
    kind: SlideElementKind,
    rect: DocRect,
    rotation: f32,
    fill: Option<DocColor>,
    stroke: Option<DocColor>,
    stroke_width: f32,
    text_runs: Vec<InlineRun>,
    text_align: TextAlign,
    vertical_align: VerticalAlign,
    has_text_body: bool,
    in_line: bool,
    in_text_props: bool,
    paragraph: String,
}

impl ShapeDraft {
    fn new() -> Self {
        Self {
            kind: SlideElementKind::Rectangle,
            rect: DocRect::default(),
            stroke_width: 1.5,
            text_align: TextAlign::Left,
            vertical_align: VerticalAlign::Top,
            ..Default::default()
        }
    }

    fn finish(self, deck: &mut SlideDeck) -> SlideElement {
        let id = deck.alloc_id();
        let mut element = SlideElement::new(id, self.kind, self.rect);
        element.rotation = self.rotation;
        element.fill = self.fill;
        element.stroke = self.stroke;
        element.stroke_width = self.stroke_width;
        if self.has_text_body || !self.text_runs.is_empty() {
            let mut frame = TextFrame::default();
            frame.padding = 8.0;
            frame.align = self.text_align;
            frame.vertical_align = self.vertical_align;
            let mut runs = self.text_runs;
            if runs.is_empty() {
                runs.push(InlineRun::plain(""));
            }
            frame.runs = runs;
            element.text = Some(frame);
        }
        element
    }
}

pub fn read(bytes: &[u8]) -> IoResult<SlideDeck> {
    let presentation_xml = zip_util::read_entry(bytes, "ppt/presentation.xml")?;
    let presentation_rels = zip_util::read_entry(bytes, "ppt/_rels/presentation.xml.rels")?;
    let rels = parse_relationships(&presentation_rels)?;
    let (slide_size, slide_ids) = parse_presentation(&presentation_xml)?;
    let mut deck = SlideDeck {
        title: "Presentation".to_string(),
        size: slide_size,
        slides: Vec::new(),
        next_id: 1,
    };

    for rel_id in slide_ids {
        let Some(target) = rels.get(&rel_id) else {
            continue;
        };
        let path = normalize_target(target);
        let slide_xml = match zip_util::read_entry(bytes, &path) {
            Ok(data) => data,
            Err(_) => continue,
        };
        let mut slide = parse_slide(&slide_xml, &mut deck)?;
        slide.id = deck.alloc_id();
        deck.slides.push(slide);
    }

    if deck.slides.is_empty() {
        let id = deck.alloc_id();
        deck.slides.push(Slide::blank(id));
    }
    Ok(deck)
}

fn normalize_target(target: &str) -> String {
    let target = target.trim_start_matches('/');
    if target.starts_with("ppt/") {
        target.to_string()
    } else if target.starts_with("../") {
        format!("ppt/{}", target.trim_start_matches("../"))
    } else {
        format!("ppt/{target}")
    }
}

fn parse_relationships(data: &[u8]) -> IoResult<HashMap<String, String>> {
    let xml_text = std::str::from_utf8(data)
        .map_err(|error| IoError::Corrupt(format!("ppt relationships are not UTF-8: {error}")))?;
    let mut reader = Reader::from_str(xml_text);
    let mut map = HashMap::new();
    loop {
        match reader
            .read_event()
            .map_err(|error| IoError::Corrupt(format!("invalid ppt relationships: {error}")))?
        {
            Event::Start(start) | Event::Empty(start) => {
                if xml::local_name(&start) == "Relationship"
                    && let (Some(id), Some(target)) =
                        (xml::attr(&start, "Id"), xml::attr(&start, "Target"))
                {
                    map.insert(id, target);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(map)
}

fn parse_presentation(data: &[u8]) -> IoResult<(SlideSize, Vec<String>)> {
    let xml_text = std::str::from_utf8(data)
        .map_err(|error| IoError::Corrupt(format!("presentation.xml is not UTF-8: {error}")))?;
    let mut reader = Reader::from_str(xml_text);
    let mut size = SlideSize::default();
    let mut slide_ids = Vec::new();
    loop {
        match reader
            .read_event()
            .map_err(|error| IoError::Corrupt(format!("invalid presentation.xml: {error}")))?
        {
            Event::Start(start) | Event::Empty(start) => match xml::local_name(&start).as_str() {
                "sldSz" => {
                    let width = xml::attr(&start, "cx")
                        .and_then(|value| value.parse::<f32>().ok())
                        .map(xml::emu_to_points);
                    let height = xml::attr(&start, "cy")
                        .and_then(|value| value.parse::<f32>().ok())
                        .map(xml::emu_to_points);
                    if let (Some(width), Some(height)) = (width, height) {
                        size = SlideSize { width, height };
                    }
                }
                "sldId" => {
                    if let Some(rel_id) = xml::attr_qname(&start, "r:id") {
                        slide_ids.push(rel_id);
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    Ok((size, slide_ids))
}

fn parse_slide(data: &[u8], deck: &mut SlideDeck) -> IoResult<Slide> {
    let xml_text = std::str::from_utf8(data)
        .map_err(|error| IoError::Corrupt(format!("slide XML is not UTF-8: {error}")))?;
    let mut reader = Reader::from_str(xml_text);
    let mut slide = Slide::default();
    let mut draft: Option<ShapeDraft> = None;
    let mut in_sp = false;
    let mut in_sp_pr = false;
    let mut in_line = false;
    let mut in_text_body = false;
    let mut in_text_run = false;
    let mut in_run_props = false;
    let mut in_body_pr = false;
    let mut in_background = false;
    let mut run_text = String::new();
    let mut run_style = InlineStyle::default();
    let mut paragraph_align: Option<TextAlign> = None;
    let mut z = 0i32;

    loop {
        match reader
            .read_event()
            .map_err(|error| IoError::Corrupt(format!("invalid slide XML: {error}")))?
        {
            Event::Start(start) | Event::Empty(start) => {
                let local = xml::local_name(&start);
                match local.as_str() {
                    "bg" => in_background = true,
                    "sp" => {
                        in_sp = true;
                        draft = Some(ShapeDraft::new());
                    }
                    "cNvSpPr" => {
                        if xml::attr(&start, "txBox").as_deref() == Some("1")
                            && let Some(shape) = draft.as_mut()
                        {
                            shape.kind = SlideElementKind::TextBox;
                        }
                    }
                    "spPr" => in_sp_pr = true,
                    "ln" if in_sp_pr => {
                        in_line = true;
                        if let Some(width) = xml::attr(&start, "w")
                            .and_then(|value| value.parse::<f32>().ok())
                            .map(xml::emu_to_points)
                            && let Some(shape) = draft.as_mut()
                        {
                            shape.stroke_width = width;
                        }
                    }
                    "off" if in_sp_pr => {
                        if let Some(shape) = draft.as_mut() {
                            shape.rect.x = xml::attr(&start, "x")
                                .and_then(|value| value.parse::<f32>().ok())
                                .map(xml::emu_to_points)
                                .unwrap_or(0.0);
                            shape.rect.y = xml::attr(&start, "y")
                                .and_then(|value| value.parse::<f32>().ok())
                                .map(xml::emu_to_points)
                                .unwrap_or(0.0);
                        }
                    }
                    "ext" if in_sp_pr => {
                        if let Some(shape) = draft.as_mut() {
                            shape.rect.width = xml::attr(&start, "cx")
                                .and_then(|value| value.parse::<f32>().ok())
                                .map(xml::emu_to_points)
                                .unwrap_or(0.0);
                            shape.rect.height = xml::attr(&start, "cy")
                                .and_then(|value| value.parse::<f32>().ok())
                                .map(xml::emu_to_points)
                                .unwrap_or(0.0);
                        }
                    }
                    "xfrm" if in_sp_pr => {
                        if let Some(shape) = draft.as_mut()
                            && let Some(rotation) = xml::attr(&start, "rot")
                                .and_then(|value| value.parse::<f32>().ok())
                        {
                            shape.rotation = rotation / 60_000.0;
                        }
                    }
                    "prstGeom" => {
                        if let Some(shape) = draft.as_mut() {
                            shape.kind = match xml::attr(&start, "prst").as_deref() {
                                Some("ellipse") => SlideElementKind::Ellipse,
                                Some("triangle") => SlideElementKind::Triangle,
                                Some("line") | Some("straightConnector1") => SlideElementKind::Line,
                                Some("rect") | Some("roundRect") => SlideElementKind::Rectangle,
                                _ => SlideElementKind::Rectangle,
                            };
                        }
                    }
                    "solidFill" => {}
                    "srgbClr" => {
                        if let Some(color) = xml::attr(&start, "val").and_then(|value| xml::parse_hex_color(&value)) {
                            if in_text_run {
                                run_style.color = Some(color);
                            } else if let Some(shape) = draft.as_mut() {
                                if in_line {
                                    shape.stroke = Some(color);
                                } else if in_background && !in_sp {
                                    slide.background = color;
                                } else {
                                    shape.fill = Some(color);
                                }
                            } else if in_background {
                                slide.background = color;
                            }
                        }
                    }
                    "noFill" => {
                        if let Some(shape) = draft.as_mut() {
                            if in_line {
                                shape.stroke = None;
                            } else {
                                shape.fill = None;
                            }
                        }
                    }
                    "txBody" => in_text_body = true,
                    "bodyPr" if in_text_body => {
                        in_body_pr = true;
                        if let Some(shape) = draft.as_mut() {
                            shape.vertical_align = match xml::attr(&start, "anchor").as_deref() {
                                Some("ctr") => VerticalAlign::Middle,
                                Some("b") => VerticalAlign::Bottom,
                                _ => VerticalAlign::Top,
                            };
                            if let Some(padding) = xml::attr(&start, "lIns")
                                .and_then(|value| value.parse::<f32>().ok())
                            {
                                let _ = xml::emu_to_points(padding);
                            }
                        }
                    }
                    "pPr" if in_text_body => {
                        if let Some(align) = xml::attr(&start, "algn") {
                            paragraph_align = Some(match align.as_str() {
                                "ctr" => TextAlign::Center,
                                "r" => TextAlign::Right,
                                "just" | "dist" => TextAlign::Justify,
                                _ => TextAlign::Left,
                            });
                        }
                    }
                    "r" if in_text_body => {
                        in_text_run = true;
                        run_text.clear();
                        run_style = InlineStyle::default();
                    }
                    "rPr" if in_text_run => {
                        in_run_props = true;
                        run_style.bold = xml::attr(&start, "b").as_deref() == Some("1");
                        run_style.italic = xml::attr(&start, "i").as_deref() == Some("1");
                        run_style.underline = xml::attr(&start, "u").as_deref() == Some("sng");
                        if let Some(size) = xml::attr(&start, "sz")
                            .and_then(|value| value.parse::<f32>().ok())
                        {
                            run_style.font_size = Some(size / 100.0);
                        }
                    }
                    "t" if in_text_run => {}
                    _ => {}
                }
            }
            Event::End(end) => {
                let local = String::from_utf8_lossy(end.local_name().as_ref()).into_owned();
                match local.as_str() {
                    "sp" => {
                        if let Some(mut shape) = draft.take() {
                            shape.rect.width = shape.rect.width.max(1.0);
                            shape.rect.height = shape.rect.height.max(1.0);
                            let mut element = shape.finish(deck);
                            element.z = z;
                            z += 1;
                            slide.elements.push(element);
                        }
                        in_sp = false;
                        in_sp_pr = false;
                        in_line = false;
                    }
                    "spPr" => {
                        in_sp_pr = false;
                        in_line = false;
                    }
                    "ln" => in_line = false,
                    "bg" => in_background = false,
                    "txBody" => {
                        in_text_body = false;
                        if let Some(shape) = draft.as_mut() {
                            shape.has_text_body = true;
                        }
                    }
                    "bodyPr" => in_body_pr = false,
                    "p" if in_text_body => {
                        if let Some(shape) = draft.as_mut() {
                            if let Some(last) = shape.text_runs.last_mut() {
                                if !last.text.ends_with('\n') {
                                    last.text.push('\n');
                                }
                            }
                            shape.text_align = paragraph_align.unwrap_or(TextAlign::Left);
                        }
                    }
                    "r" if in_text_body => {
                        if in_text_run && !run_text.is_empty()
                            && let Some(shape) = draft.as_mut()
                        {
                            shape.text_runs.push(InlineRun::new(std::mem::take(&mut run_text), run_style.clone()));
                        }
                        in_text_run = false;
                        in_run_props = false;
                    }
                    "rPr" => in_run_props = false,
                    _ => {}
                }
            }
            Event::Text(text) => {
                if in_text_run && !in_run_props {
                    let decoded = text
                        .unescape()
                        .map(|value| value.into_owned())
                        .unwrap_or_else(|_| String::from_utf8_lossy(text.as_ref()).into_owned());
                    run_text.push_str(&decoded);
                }
            }
            Event::CData(text) => {
                if in_text_run {
                    run_text.push_str(&String::from_utf8_lossy(text.as_ref()));
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let _ = in_body_pr;
    for element in &mut slide.elements {
        if let Some(text) = &mut element.text {
            if let Some(last) = text.runs.last_mut() {
                while last.text.ends_with('\n') {
                    last.text.pop();
                }
            }
            office_core::normalize_runs(&mut text.runs);
            if text.runs.iter().all(|run| run.text.is_empty())
                && element.kind != SlideElementKind::TextBox
            {
                element.text = None;
            }
        }
    }
    Ok(slide)
}

// ---------------------------------------------------------------------------
// Writer
// ---------------------------------------------------------------------------

pub fn write(deck: &SlideDeck) -> IoResult<Vec<u8>> {
    let mut entries = BTreeMap::new();
    entries.insert("[Content_Types].xml".to_string(), content_types(deck.slides.len()).into_bytes());
    entries.insert("_rels/.rels".to_string(), root_rels().into_bytes());
    entries.insert("ppt/presentation.xml".to_string(), write_presentation(deck).into_bytes());
    entries.insert(
        "ppt/_rels/presentation.xml.rels".to_string(),
        presentation_rels(deck.slides.len()).into_bytes(),
    );
    entries.insert(
        "ppt/slideMasters/slideMaster1.xml".to_string(),
        slide_master_xml().into_bytes(),
    );
    entries.insert(
        "ppt/slideMasters/_rels/slideMaster1.xml.rels".to_string(),
        master_rels().into_bytes(),
    );
    entries.insert(
        "ppt/slideLayouts/slideLayout1.xml".to_string(),
        slide_layout_xml().into_bytes(),
    );
    entries.insert(
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels".to_string(),
        layout_rels().into_bytes(),
    );
    entries.insert("ppt/theme/theme1.xml".to_string(), theme_xml().into_bytes());
    for (index, slide) in deck.slides.iter().enumerate() {
        entries.insert(
            format!("ppt/slides/slide{}.xml", index + 1),
            write_slide(slide).into_bytes(),
        );
        entries.insert(
            format!("ppt/slides/_rels/slide{}.xml.rels", index + 1),
            empty_rels().into_bytes(),
        );
    }
    entries.insert("docProps/core.xml".to_string(), core_xml(&deck.title).into_bytes());
    zip_util::write_entries(&entries)
}

fn write_presentation(deck: &SlideDeck) -> String {
    let mut xml = String::new();
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n");
    xml.push_str("<p:presentation xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\">");
    xml.push_str("<p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst>");
    xml.push_str("<p:sldIdLst>");
    for index in 0..deck.slides.len() {
        xml.push_str(&format!(
            "<p:sldId id=\"{}\" r:id=\"rId{}\"/>",
            256 + index,
            index + 2
        ));
    }
    xml.push_str("</p:sldIdLst>");
    let width = xml::points_to_emu(deck.size.width.max(1.0)) as i64;
    let height = xml::points_to_emu(deck.size.height.max(1.0)) as i64;
    xml.push_str(&format!(
        "<p:sldSz cx=\"{width}\" cy=\"{height}\" type=\"custom\"/><p:notesSz cx=\"6858000\" cy=\"9144000\"/>"
    ));
    xml.push_str("</p:presentation>");
    xml
}

fn presentation_rels(slide_count: usize) -> String {
    let mut xml = String::new();
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n");
    xml.push_str("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">");
    xml.push_str("<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster\" Target=\"slideMasters/slideMaster1.xml\"/>");
    for index in 0..slide_count {
        xml.push_str(&format!(
            "<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide\" Target=\"slides/slide{}.xml\"/>",
            index + 2,
            index + 1
        ));
    }
    let theme_id = slide_count + 2;
    xml.push_str(&format!(
        "<Relationship Id=\"rId{theme_id}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme\" Target=\"theme/theme1.xml\"/>"
    ));
    xml.push_str("</Relationships>");
    xml
}

fn write_slide(slide: &Slide) -> String {
    let mut xml = String::new();
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n");
    xml.push_str("<p:sld xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\">");
    xml.push_str("<p:cSld>");
    xml.push_str("<p:bg><p:bgPr><a:solidFill>");
    xml.push_str(&color_xml(slide.background));
    xml.push_str("</a:solidFill><a:effectLst/></p:bgPr></p:bg>");
    xml.push_str("<p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>");
    let mut elements: Vec<&SlideElement> = slide.elements.iter().collect();
    elements.sort_by_key(|element| element.z);
    for (index, element) in elements.iter().enumerate() {
        xml.push_str(&shape_xml(element, index + 2));
    }
    xml.push_str("</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>");
    xml
}

fn shape_xml(element: &SlideElement, id: usize) -> String {
    let mut xml = String::new();
    let name = match element.kind {
        SlideElementKind::TextBox => "Text Box",
        SlideElementKind::Rectangle => "Rectangle",
        SlideElementKind::Ellipse => "Ellipse",
        SlideElementKind::Triangle => "Triangle",
        SlideElementKind::Line => "Line",
        SlideElementKind::Image => "Image",
    };
    xml.push_str("<p:sp><p:nvSpPr><p:cNvPr id=\"");
    xml.push_str(&id.to_string());
    xml.push_str("\" name=\"");
    xml.push_str(name);
    xml.push(' ');
    xml.push_str(&id.to_string());
    xml.push_str("\"/>");
    if element.kind == SlideElementKind::TextBox {
        xml.push_str("<p:cNvSpPr txBox=\"1\"/>");
    } else {
        xml.push_str("<p:cNvSpPr/>");
    }
    xml.push_str("<p:nvPr/></p:nvSpPr><p:spPr><a:xfrm");
    if element.rotation.abs() > 0.01 {
        xml.push_str(&format!(" rot=\"{}\"", (element.rotation * 60_000.0) as i32));
    }
    xml.push('>');
    let x = xml::points_to_emu(element.rect.x) as i64;
    let y = xml::points_to_emu(element.rect.y) as i64;
    let cx = xml::points_to_emu(element.rect.width.max(1.0)) as i64;
    let cy = xml::points_to_emu(element.rect.height.max(1.0)) as i64;
    xml.push_str(&format!(
        "<a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm>"
    ));
    let preset = match element.kind {
        SlideElementKind::Ellipse => "ellipse",
        SlideElementKind::Triangle => "triangle",
        SlideElementKind::Line => "line",
        _ => "rect",
    };
    xml.push_str(&format!("<a:prstGeom prst=\"{preset}\"><a:avLst/></a:prstGeom>"));
    match element.fill {
        Some(fill) => {
            xml.push_str("<a:solidFill>");
            xml.push_str(&color_xml(fill));
            xml.push_str("</a:solidFill>");
        }
        None => xml.push_str("<a:noFill/>"),
    }
    if let Some(stroke) = element.stroke {
        xml.push_str(&format!(
            "<a:ln w=\"{}\"><a:solidFill>",
            (xml::points_to_emu(element.stroke_width.max(0.25)) as i64)
        ));
        xml.push_str(&color_xml(stroke));
        xml.push_str("</a:solidFill></a:ln>");
    } else {
        xml.push_str("<a:ln><a:noFill/></a:ln>");
    }
    xml.push_str("</p:spPr>");
    if let Some(frame) = &element.text {
        xml.push_str("<p:txBody><a:bodyPr wrap=\"square\"");
        let anchor = match frame.vertical_align {
            VerticalAlign::Top => "t",
            VerticalAlign::Middle => "ctr",
            VerticalAlign::Bottom => "b",
        };
        xml.push_str(&format!(" anchor=\"{anchor}\"><a:noAutofit/></a:bodyPr><a:lstStyle/>"));
        let align = match frame.align {
            TextAlign::Left => "l",
            TextAlign::Center => "ctr",
            TextAlign::Right => "r",
            TextAlign::Justify => "just",
        };
        xml.push_str(&format!("<a:p><a:pPr algn=\"{align}\"/>"));
        let mut runs: Vec<&InlineRun> = frame.runs.iter().collect();
        if runs.is_empty() {
            runs.push(&EMPTY_RUN);
        }
        for run in runs {
            let mut segments = run.text.split('\n').peekable();
            let mut first_segment = true;
            while let Some(segment) = segments.next() {
                if !first_segment {
                    xml.push_str("<a:br/>");
                }
                first_segment = false;
                xml.push_str("<a:r><a:rPr lang=\"en-US\"");
                if run.style.bold {
                    xml.push_str(" b=\"1\"");
                }
                if run.style.italic {
                    xml.push_str(" i=\"1\"");
                }
                if run.style.underline {
                    xml.push_str(" u=\"sng\"");
                }
                if let Some(size) = run.style.font_size {
                    xml.push_str(&format!(" sz=\"{}\"", (size * 100.0) as i32));
                }
                xml.push('>');
                if let Some(color) = run.style.color {
                    xml.push_str("<a:solidFill>");
                    xml.push_str(&color_xml(color));
                    xml.push_str("</a:solidFill>");
                }
                xml.push_str("</a:rPr><a:t>");
                xml.push_str(&xml::escape_text(segment));
                xml.push_str("</a:t></a:r>");
            }
        }
        xml.push_str("<a:endParaRPr lang=\"en-US\"/></a:p></p:txBody>");
    }
    xml.push_str("</p:sp>");
    xml
}

static EMPTY_RUN: InlineRun = InlineRun {
    text: String::new(),
    style: InlineStyle {
        bold: false,
        italic: false,
        underline: false,
        strikethrough: false,
        font_size: None,
        color: None,
        highlight: None,
        font_family: None,
    },
};

fn color_xml(color: DocColor) -> String {
    format!(
        "<a:srgbClr val=\"{:02X}{:02X}{:02X}\"/>",
        color.r, color.g, color.b
    )
}

fn content_types(slide_count: usize) -> String {
    let mut xml = String::new();
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n");
    xml.push_str("<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">");
    xml.push_str("<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>");
    xml.push_str("<Default Extension=\"xml\" ContentType=\"application/xml\"/>");
    xml.push_str("<Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/>");
    xml.push_str("<Override PartName=\"/ppt/slideMasters/slideMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml\"/>");
    xml.push_str("<Override PartName=\"/ppt/slideLayouts/slideLayout1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml\"/>");
    xml.push_str("<Override PartName=\"/ppt/theme/theme1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/>");
    for index in 1..=slide_count {
        xml.push_str(&format!(
            "<Override PartName=\"/ppt/slides/slide{index}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"
        ));
    }
    xml.push_str("<Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>");
    xml.push_str("</Types>");
    xml
}

fn root_rels() -> String {
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n\
     <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
     <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"ppt/presentation.xml\"/>\
     <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>\
     </Relationships>"
        .to_string()
}

fn master_rels() -> String {
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n\
     <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
     <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout\" Target=\"../slideLayouts/slideLayout1.xml\"/>\
     <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme\" Target=\"../theme/theme1.xml\"/>\
     </Relationships>"
        .to_string()
}

fn layout_rels() -> String {
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n\
     <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
     <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster\" Target=\"../slideMasters/slideMaster1.xml\"/>\
     </Relationships>"
        .to_string()
}

fn empty_rels() -> String {
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n\
     <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"/>"
        .to_string()
}

fn slide_master_xml() -> String {
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n\
     <p:sldMaster xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\">\
     <p:cSld><p:bg><p:bgRef idx=\"1001\"><a:schemeClr val=\"bg1\"/></p:bgRef></p:bg>\
     <p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>\
     <p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>\
     </p:spTree></p:cSld>\
     <p:clrMap accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" bg1=\"lt1\" bg2=\"lt2\" folHlink=\"folHlink\" hlink=\"hlink\" tx1=\"dk1\" tx2=\"dk2\"/>\
     <p:sldLayoutIdLst><p:sldLayoutId id=\"2147483649\" r:id=\"rId1\"/></p:sldLayoutIdLst>\
     <p:txStyles><p:titleStyle><a:lvl1pPr><a:defRPr sz=\"4400\" b=\"1\"/></a:lvl1pPr></p:titleStyle>\
     <p:bodyStyle><a:lvl1pPr><a:defRPr sz=\"2000\"/></a:lvl1pPr></p:bodyStyle>\
     <p:otherStyle><a:lvl1pPr><a:defRPr sz=\"1800\"/></a:lvl1pPr></p:otherStyle></p:txStyles>\
     </p:sldMaster>"
        .to_string()
}

fn slide_layout_xml() -> String {
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n\
     <p:sldLayout xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" type=\"blank\" preserve=\"1\">\
     <p:cSld name=\"Blank\"><p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>\
     <p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>\
     </p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>"
        .to_string()
}

fn theme_xml() -> String {
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n\
     <a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" name=\"Aaykra\">\
     <a:themeElements><a:clrScheme name=\"Aaykra\">\
     <a:dk1><a:sysClr val=\"windowText\" lastClr=\"000000\"/></a:dk1><a:lt1><a:sysClr val=\"window\" lastClr=\"FFFFFF\"/></a:lt1>\
     <a:dk2><a:srgbClr val=\"1B2430\"/></a:dk2><a:lt2><a:srgbClr val=\"F3F0E8\"/></a:lt2>\
     <a:accent1><a:srgbClr val=\"C65F3D\"/></a:accent1><a:accent2><a:srgbClr val=\"3E7C7B\"/></a:accent2>\
     <a:accent3><a:srgbClr val=\"D9A441\"/></a:accent3><a:accent4><a:srgbClr val=\"6B7FA3\"/></a:accent4>\
     <a:accent5><a:srgbClr val=\"8A6E9E\"/></a:accent5><a:accent6><a:srgbClr val=\"5C8A5C\"/></a:accent6>\
     <a:hlink><a:srgbClr val=\"2F6FAD\"/></a:hlink><a:folHlink><a:srgbClr val=\"7A4E8A\"/></a:folHlink></a:clrScheme>\
     <a:fontScheme name=\"Aaykra\"><a:majorFont><a:latin typeface=\"Aptos Display\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:majorFont>\
     <a:minorFont><a:latin typeface=\"Aptos\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:minorFont></a:fontScheme>\
     <a:fmtScheme name=\"Aaykra\"><a:fillStyleLst><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>\
     <a:gradFill rotWithShape=\"1\"><a:gsLst><a:gs pos=\"0\"><a:schemeClr val=\"phClr\"><a:lumMod val=\"110000\"/><a:satMod val=\"105000\"/></a:schemeClr></a:gs>\
     <a:gs pos=\"100000\"><a:schemeClr val=\"phClr\"><a:lumMod val=\"105000\"/><a:satMod val=\"105000\"/></a:schemeClr></a:gs></a:gsLst><a:lin ang=\"5400000\" scaled=\"0\"/></a:gradFill>\
     <a:solidFill><a:schemeClr val=\"phClr\"><a:lumMod val=\"90000\"/></a:schemeClr></a:solidFill></a:fillStyleLst>\
     <a:lnStyleLst><a:ln w=\"6350\" cap=\"flat\" cmpd=\"sng\" algn=\"ctr\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:prstDash val=\"solid\"/></a:ln>\
     <a:ln w=\"12700\" cap=\"flat\" cmpd=\"sng\" algn=\"ctr\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:prstDash val=\"solid\"/></a:ln>\
     <a:ln w=\"19050\" cap=\"flat\" cmpd=\"sng\" algn=\"ctr\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:prstDash val=\"solid\"/></a:ln></a:lnStyleLst>\
     <a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst>\
     <a:bgFillStyleLst><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:bgFillStyleLst>\
     </a:fmtScheme></a:themeElements><a:objectDefaults/><a:extraClrSchemeLst/></a:theme>"
        .to_string()
}

fn core_xml(title: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n\
         <cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:dcterms=\"http://purl.org/dc/terms/\" \
         xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"><dc:title>{}</dc:title>\
         <dc:creator>Aaykra Office</dc:creator><cp:lastModifiedBy>Aaykra Office</cp:lastModifiedBy></cp:coreProperties>",
        xml::escape_text(title)
    )
}
