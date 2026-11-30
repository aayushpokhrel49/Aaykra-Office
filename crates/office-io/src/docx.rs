//! WordprocessingML (`.docx`) import/export.
//!
//! The reader understands paragraphs, runs, inline emphasis, headings, list
//! markers, page setup, and common colour/size properties. The writer emits a
//! small but standards-compliant package that Word and LibreOffice open
//! without repair prompts.

use std::collections::BTreeMap;

use office_core::{
    BlockKind, DocColor, InlineRun, InlineStyle, Orientation, PageSetup, PageSize, TextAlign,
    TextBlock, TextDocument,
};
use quick_xml::Reader;
use quick_xml::events::Event;

use crate::{IoError, IoResult, xml, zip_util};

struct RunDraft {
    text: String,
    style: InlineStyle,
}

struct ParagraphDraft {
    kind: BlockKind,
    align: TextAlign,
    runs: Vec<InlineRun>,
    run: Option<RunDraft>,
    space_before: f32,
    space_after: f32,
    indent: f32,
    is_list: bool,
    list_numbered: bool,
}

impl Default for ParagraphDraft {
    fn default() -> Self {
        Self {
            kind: BlockKind::Paragraph,
            align: TextAlign::Left,
            runs: Vec::new(),
            run: None,
            space_before: 0.0,
            space_after: 8.0,
            indent: 0.0,
            is_list: false,
            list_numbered: false,
        }
    }
}

impl ParagraphDraft {
    fn finish(self, id: u64) -> TextBlock {
        let kind = if self.is_list {
            if self.list_numbered {
                BlockKind::Numbered
            } else {
                BlockKind::Bullet
            }
        } else {
            self.kind
        };
        let mut runs = self.runs;
        office_core::normalize_runs(&mut runs);
        if runs.is_empty() {
            runs.push(InlineRun::plain(""));
        }
        TextBlock {
            id,
            kind,
            align: self.align,
            runs,
            space_before: self.space_before,
            space_after: self.space_after,
            indent: self.indent,
        }
    }
}

pub fn read(bytes: &[u8]) -> IoResult<TextDocument> {
    let document_xml = zip_util::read_entry(bytes, "word/document.xml")?;
    let numbering = zip_util::read_entry_optional(bytes, "word/numbering.xml")?
        .map(|data| parse_numbering(&data))
        .transpose()?
        .unwrap_or_default();
    let xml = std::str::from_utf8(&document_xml)
        .map_err(|error| IoError::Corrupt(format!("document.xml is not UTF-8: {error}")))?;

    let mut reader = Reader::from_str(xml);
    let mut blocks: Vec<TextBlock> = Vec::new();
    let mut next_id = 1u64;
    let mut draft: Option<ParagraphDraft> = None;
    let mut in_para_props = false;
    let mut in_run_props = false;
    let mut in_deleted = false;
    let mut in_text = false;
    let mut page = PageSetup::default();
    let mut page_width_twips: Option<f32> = None;
    let mut page_height_twips: Option<f32> = None;
    let mut orientation_landscape = false;
    let mut margins = office_core::Margins::default();

    loop {
        let event = reader.read_event().map_err(|error| {
            IoError::Corrupt(format!("invalid WordprocessingML: {error}"))
        })?;
        match event {
            Event::Start(start) | Event::Empty(start) => {
                let local = xml::local_name(&start);
                match local.as_str() {
                    "p" => {
                        draft = Some(ParagraphDraft::default());
                    }
                    "pPr" => in_para_props = true,
                    "rPr" => in_run_props = true,
                    "r" => {
                        if let Some(paragraph) = draft.as_mut() {
                            paragraph.run = Some(RunDraft {
                                text: String::new(),
                                style: InlineStyle::default(),
                            });
                        }
                    }
                    "del" => in_deleted = true,
                    "t" | "delText" => in_text = true,
                    "tab" => {
                        if let Some(paragraph) = draft.as_mut()
                            && let Some(run) = paragraph.run.as_mut()
                        {
                            run.text.push('\t');
                        }
                    }
                    "br" | "cr" => {
                        if let Some(paragraph) = draft.as_mut()
                            && let Some(run) = paragraph.run.as_mut()
                        {
                            run.text.push('\n');
                        }
                    }
                    "numPr" => {
                        if let Some(paragraph) = draft.as_mut() {
                            paragraph.is_list = true;
                        }
                    }
                    "numId" => {
                        if let Some(value) = xml::attr(&start, "val")
                            && let Some(paragraph) = draft.as_mut()
                        {
                            paragraph.list_numbered =
                                numbering.get(&value).copied().unwrap_or(false);
                        }
                    }
                    "pStyle" => {
                        if let Some(value) = xml::attr(&start, "val")
                            && let Some(paragraph) = draft.as_mut()
                        {
                            paragraph.kind = match value.as_str() {
                                "Heading1" | "Title" | "Subtitle" => BlockKind::Heading1,
                                "Heading2" => BlockKind::Heading2,
                                "Heading3" => BlockKind::Heading3,
                                "Quote" | "IntenseQuote" => BlockKind::Quote,
                                _ => BlockKind::Paragraph,
                            };
                            if value.starts_with("ListNumber") {
                                paragraph.is_list = true;
                                paragraph.list_numbered = true;
                            }
                        }
                    }
                    "jc" => {
                        if let Some(value) = xml::attr(&start, "val")
                            && let Some(paragraph) = draft.as_mut()
                        {
                            paragraph.align = parse_align(&value);
                        }
                    }
                    "spacing" => {
                        if let Some(paragraph) = draft.as_mut() {
                            if let Some(before) = xml::attr(&start, "before")
                                .and_then(|value| value.parse::<f32>().ok())
                            {
                                paragraph.space_before = xml::twips_to_points(before);
                            }
                            if let Some(after) = xml::attr(&start, "after")
                                .and_then(|value| value.parse::<f32>().ok())
                            {
                                paragraph.space_after = xml::twips_to_points(after);
                            }
                        }
                    }
                    "ind" => {
                        if let Some(paragraph) = draft.as_mut()
                            && let Some(left) = xml::attr(&start, "left")
                                .and_then(|value| value.parse::<f32>().ok())
                        {
                            paragraph.indent = xml::twips_to_points(left);
                        }
                    }
                    "b" | "i" | "u" | "strike" | "dstrike" | "caps" | "smallCaps" => {
                        if in_run_props
                            && let Some(paragraph) = draft.as_mut()
                            && let Some(run) = paragraph.run.as_mut()
                        {
                            let enabled = xml::bool_attr(&start, "val");
                            match local.as_str() {
                                "b" => run.style.bold = enabled,
                                "i" => run.style.italic = enabled,
                                "u" => run.style.underline = enabled,
                                "strike" | "dstrike" => run.style.strikethrough = enabled,
                                _ => {}
                            }
                        }
                    }
                    "sz" => {
                        if let Some(value) = xml::attr(&start, "val")
                            && let Ok(half_points) = value.parse::<f32>()
                            && let Some(paragraph) = draft.as_mut()
                            && let Some(run) = paragraph.run.as_mut()
                        {
                            run.style.font_size = Some(xml::half_points_to_points(half_points));
                        }
                    }
                    "color" => {
                        if let Some(value) = xml::attr(&start, "val")
                            && let Some(color) = xml::parse_hex_color(&value)
                            && let Some(paragraph) = draft.as_mut()
                            && let Some(run) = paragraph.run.as_mut()
                        {
                            run.style.color = Some(color);
                        }
                    }
                    "highlight" => {
                        if let Some(value) = xml::attr(&start, "val")
                            && let Some(color) = highlight_color(&value)
                            && let Some(paragraph) = draft.as_mut()
                            && let Some(run) = paragraph.run.as_mut()
                        {
                            run.style.highlight = Some(color);
                        }
                    }
                    "rFonts" => {
                        if let Some(paragraph) = draft.as_mut()
                            && let Some(run) = paragraph.run.as_mut()
                            && let Some(family) =
                                xml::attr(&start, "ascii").or_else(|| xml::attr(&start, "hAnsi"))
                        {
                            run.style.font_family = Some(family);
                        }
                    }
                    "pgSz" => {
                        page_width_twips = xml::attr(&start, "w")
                            .and_then(|value| value.parse::<f32>().ok());
                        page_height_twips = xml::attr(&start, "h")
                            .and_then(|value| value.parse::<f32>().ok());
                        orientation_landscape =
                            xml::attr(&start, "orient").as_deref() == Some("landscape");
                    }
                    "pgMar" => {
                        if let Some(value) = xml::attr(&start, "top").and_then(|v| v.parse().ok()) {
                            margins.top = xml::twips_to_points(value);
                        }
                        if let Some(value) = xml::attr(&start, "right").and_then(|v| v.parse().ok()) {
                            margins.right = xml::twips_to_points(value);
                        }
                        if let Some(value) = xml::attr(&start, "bottom").and_then(|v| v.parse().ok()) {
                            margins.bottom = xml::twips_to_points(value);
                        }
                        if let Some(value) = xml::attr(&start, "left").and_then(|v| v.parse().ok()) {
                            margins.left = xml::twips_to_points(value);
                        }
                    }
                    _ => {}
                }
            }
            Event::End(end) => {
                let local = String::from_utf8_lossy(end.local_name().as_ref()).into_owned();
                match local.as_str() {
                    "p" => {
                        if let Some(paragraph) = draft.take() {
                            blocks.push(paragraph.finish(next_id));
                            next_id = next_id.saturating_add(1);
                        }
                    }
                    "pPr" => in_para_props = false,
                    "rPr" => in_run_props = false,
                    "t" | "delText" => in_text = false,
                    "r" => {
                        if let Some(paragraph) = draft.as_mut()
                            && let Some(run) = paragraph.run.take()
                        {
                            office_core::normalize_runs(&mut paragraph.runs);
                            if !run.text.is_empty() {
                                paragraph.runs.push(InlineRun::new(run.text, run.style));
                            }
                        }
                    }
                    "del" => in_deleted = false,
                    _ => {}
                }
            }
            Event::Text(text) => {
                if in_deleted || !in_text {
                    continue;
                }
                if let Some(paragraph) = draft.as_mut()
                    && let Some(run) = paragraph.run.as_mut()
                {
                    let decoded = text.unescape().map(|value| value.into_owned()).unwrap_or_else(
                        |_| String::from_utf8_lossy(text.as_ref()).into_owned(),
                    );
                    run.text.push_str(&decoded);
                }
            }
            Event::CData(text) => {
                if !in_deleted
                    && in_text
                    && let Some(paragraph) = draft.as_mut()
                    && let Some(run) = paragraph.run.as_mut()
                {
                    run.text
                        .push_str(&String::from_utf8_lossy(text.as_ref()));
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }

    if let (Some(width), Some(height)) = (page_width_twips, page_height_twips) {
        let width_pt = xml::twips_to_points(width);
        let height_pt = xml::twips_to_points(height);
        let (page_size, landscape) = detect_page_size(width_pt, height_pt);
        page.size = page_size;
        page.orientation = if landscape || orientation_landscape {
            Orientation::Landscape
        } else {
            Orientation::Portrait
        };
        page.margins = margins;
    }

    let mut doc = TextDocument {
        title: "Untitled document".to_string(),
        blocks,
        page,
        next_block_id: next_id,
    };
    if doc.blocks.is_empty() {
        doc.blocks.push(TextBlock::with_text(next_id, ""));
        doc.next_block_id = next_id.saturating_add(1);
    }
    doc.repair_ids();
    if let Some(title) = doc
        .blocks
        .iter()
        .find(|block| block.kind.is_heading())
        .map(TextBlock::plain_text)
        .filter(|text| !text.trim().is_empty())
    {
        doc.title = title;
    }
    Ok(doc)
}

fn parse_numbering(data: &[u8]) -> IoResult<std::collections::HashMap<String, bool>> {
    let xml = std::str::from_utf8(data)
        .map_err(|error| IoError::Corrupt(format!("numbering.xml is not UTF-8: {error}")))?;
    let mut reader = Reader::from_str(xml);
    let mut abstract_formats: std::collections::HashMap<String, bool> = Default::default();
    let mut num_to_abstract: std::collections::HashMap<String, String> = Default::default();
    let mut current_abstract: Option<String> = None;
    let mut current_num: Option<String> = None;
    let mut current_level: Option<String> = None;
    loop {
        let event = reader
            .read_event()
            .map_err(|error| IoError::Corrupt(format!("invalid numbering.xml: {error}")))?;
        match event {
            Event::Start(start) | Event::Empty(start) => {
                let local = xml::local_name(&start);
                match local.as_str() {
                    "abstractNum" => {
                        current_abstract = xml::attr(&start, "abstractNumId");
                    }
                    "num" => {
                        current_num = xml::attr(&start, "numId");
                    }
                    "lvl" => {
                        current_level = xml::attr(&start, "ilvl");
                    }
                    "numFmt" => {
                        // Only level zero matters for our simplified model.
                        if current_level.as_deref() == Some("0")
                            && let Some(abstract_id) = current_abstract.as_ref()
                            && let Some(format) = xml::attr(&start, "val")
                        {
                            let numbered = matches!(
                                format.as_str(),
                                "decimal" | "lowerLetter" | "upperLetter" | "lowerRoman" | "upperRoman"
                            );
                            abstract_formats.insert(abstract_id.clone(), numbered);
                        }
                    }
                    "abstractNumId" => {
                        if let (Some(num), Some(value)) = (current_num.as_ref(), xml::attr(&start, "val")) {
                            num_to_abstract.insert(num.clone(), value);
                        }
                    }
                    _ => {}
                }
            }
            Event::End(end) => {
                let local = String::from_utf8_lossy(end.local_name().as_ref()).into_owned();
                if local == "abstractNum" {
                    current_abstract = None;
                } else if local == "num" {
                    current_num = None;
                } else if local == "lvl" {
                    current_level = None;
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let mut result = std::collections::HashMap::new();
    for (num, abstract_id) in num_to_abstract {
        result.insert(
            num,
            abstract_formats.get(&abstract_id).copied().unwrap_or(false),
        );
    }
    Ok(result)
}

fn detect_page_size(width: f32, height: f32) -> (PageSize, bool) {
    let landscape = width > height;
    let (short, long) = if landscape {
        (height, width)
    } else {
        (width, height)
    };
    let candidates = [
        (PageSize::A4, 595.28f32, 841.89f32),
        (PageSize::Letter, 612.0, 792.0),
        (PageSize::Legal, 612.0, 1008.0),
    ];
    for (size, candidate_short, candidate_long) in candidates {
        if (short - candidate_short).abs() < 4.0 && (long - candidate_long).abs() < 4.0 {
            return (size, landscape);
        }
    }
    (PageSize::A4, landscape)
}

fn parse_align(value: &str) -> TextAlign {
    match value {
        "center" => TextAlign::Center,
        "right" | "end" => TextAlign::Right,
        "both" | "distribute" => TextAlign::Justify,
        _ => TextAlign::Left,
    }
}

fn highlight_color(value: &str) -> Option<DocColor> {
    match value {
        "yellow" => DocColor::from_hex("#FFF59D"),
        "green" => DocColor::from_hex("#C8E6C9"),
        "cyan" => DocColor::from_hex("#B2EBF2"),
        "magenta" => DocColor::from_hex("#F8BBD0"),
        "blue" => DocColor::from_hex("#BBDEFB"),
        "red" => DocColor::from_hex("#FFCDD2"),
        "darkBlue" => DocColor::from_hex("#9FA8DA"),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Writer
// ---------------------------------------------------------------------------

pub fn write(doc: &TextDocument) -> IoResult<Vec<u8>> {
    let mut entries = BTreeMap::new();
    let document = write_document_xml(doc);
    entries.insert("word/document.xml".to_string(), document.into_bytes());
    entries.insert("word/styles.xml".to_string(), styles_xml().into_bytes());
    entries.insert("word/numbering.xml".to_string(), numbering_xml().into_bytes());
    entries.insert(
        "word/_rels/document.xml.rels".to_string(),
        document_rels_xml().into_bytes(),
    );
    entries.insert("_rels/.rels".to_string(), root_rels_xml().into_bytes());
    entries.insert(
        "[Content_Types].xml".to_string(),
        content_types_xml().into_bytes(),
    );
    entries.insert("docProps/core.xml".to_string(), core_xml(doc).into_bytes());
    zip_util::write_entries(&entries)
}

fn write_document_xml(doc: &TextDocument) -> String {
    let mut xml = String::new();
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n");
    xml.push_str("<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">");
    xml.push_str("<w:body>");
    for block in &doc.blocks {
        xml.push_str("<w:p>");
        xml.push_str("<w:pPr>");
        match block.kind {
            BlockKind::Heading1 => xml.push_str("<w:pStyle w:val=\"Heading1\"/>"),
            BlockKind::Heading2 => xml.push_str("<w:pStyle w:val=\"Heading2\"/>"),
            BlockKind::Heading3 => xml.push_str("<w:pStyle w:val=\"Heading3\"/>"),
            BlockKind::Quote => xml.push_str("<w:pStyle w:val=\"Quote\"/>"),
            BlockKind::Bullet => {
                xml.push_str("<w:pStyle w:val=\"ListParagraph\"/>");
                xml.push_str("<w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"1\"/></w:numPr>");
            }
            BlockKind::Numbered => {
                xml.push_str("<w:pStyle w:val=\"ListParagraph\"/>");
                xml.push_str("<w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"2\"/></w:numPr>");
            }
            BlockKind::Paragraph => {}
        }
        let align = match block.align {
            TextAlign::Left => "left",
            TextAlign::Center => "center",
            TextAlign::Right => "right",
            TextAlign::Justify => "both",
        };
        xml.push_str(&format!("<w:jc w:val=\"{align}\"/>"));
        xml.push_str(&format!(
            "<w:spacing w:before=\"{}\" w:after=\"{}\"/>",
            xml::points_to_twips(block.space_before.max(0.0)) as i32,
            xml::points_to_twips(block.space_after.max(0.0)) as i32
        ));
        if block.indent > 0.0 {
            xml.push_str(&format!(
                "<w:ind w:left=\"{}\"/>",
                xml::points_to_twips(block.indent) as i32
            ));
        }
        xml.push_str("</w:pPr>");
        for run in &block.runs {
            xml.push_str("<w:r><w:rPr>");
            if run.style.bold {
                xml.push_str("<w:b/>");
            }
            if run.style.italic {
                xml.push_str("<w:i/>");
            }
            if run.style.underline {
                xml.push_str("<w:u w:val=\"single\"/>");
            }
            if run.style.strikethrough {
                xml.push_str("<w:strike/>");
            }
            if let Some(color) = run.style.color {
                xml.push_str(&format!("<w:color w:val=\"{:02X}{:02X}{:02X}\"/>", color.r, color.g, color.b));
            }
            if let Some(size) = run.style.font_size {
                xml.push_str(&format!("<w:sz w:val=\"{}\"/>", (size * 2.0) as i32));
            }
            if let Some(family) = &run.style.font_family {
                xml.push_str(&format!(
                    "<w:rFonts w:ascii=\"{0}\" w:hAnsi=\"{0}\"/>",
                    xml::escape_attr(family)
                ));
            }
            xml.push_str("</w:rPr>");
            let mut first = true;
            for segment in run.text.split('\n') {
                if !first {
                    xml.push_str("<w:br/>");
                }
                first = false;
                xml.push_str("<w:t xml:space=\"preserve\">");
                xml.push_str(&xml::escape_text(segment));
                xml.push_str("</w:t>");
            }
            xml.push_str("</w:r>");
        }
        xml.push_str("</w:p>");
    }

    let (width, height) = doc.page.page_size_pt();
    let orientation = match doc.page.orientation {
        Orientation::Portrait => "portrait",
        Orientation::Landscape => "landscape",
    };
    xml.push_str("<w:sectPr>");
    xml.push_str(&format!(
        "<w:pgSz w:w=\"{}\" w:h=\"{}\" w:orient=\"{}\"/>",
        xml::points_to_twips(width) as i32,
        xml::points_to_twips(height) as i32,
        orientation
    ));
    xml.push_str(&format!(
        "<w:pgMar w:top=\"{}\" w:right=\"{}\" w:bottom=\"{}\" w:left=\"{}\" w:header=\"720\" w:footer=\"720\" w:gutter=\"0\"/>",
        xml::points_to_twips(doc.page.margins.top) as i32,
        xml::points_to_twips(doc.page.margins.right) as i32,
        xml::points_to_twips(doc.page.margins.bottom) as i32,
        xml::points_to_twips(doc.page.margins.left) as i32,
    ));
    xml.push_str("</w:sectPr>");
    xml.push_str("</w:body></w:document>");
    xml
}

fn content_types_xml() -> String {
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n\
     <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
     <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
     <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
     <Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>\
     <Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/>\
     <Override PartName=\"/word/numbering.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml\"/>\
     <Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>\
     </Types>"
        .to_string()
}

fn root_rels_xml() -> String {
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n\
     <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
     <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/>\
     <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>\
     </Relationships>"
        .to_string()
}

fn document_rels_xml() -> String {
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n\
     <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
     <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>\
     <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering\" Target=\"numbering.xml\"/>\
     </Relationships>"
        .to_string()
}

fn core_xml(doc: &TextDocument) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n\
         <cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:dcterms=\"http://purl.org/dc/terms/\" \
         xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">\
         <dc:title>{}</dc:title><dc:creator>Aaykra Office</dc:creator>\
         <cp:lastModifiedBy>Aaykra Office</cp:lastModifiedBy>\
         </cp:coreProperties>",
        xml::escape_text(&doc.title)
    )
}

fn styles_xml() -> String {
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n\
     <w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\
     <w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"Noto Serif\" w:hAnsi=\"Noto Serif\"/><w:sz w:val=\"22\"/></w:rPr></w:rPrDefault>\
     <w:pPrDefault><w:pPr><w:spacing w:after=\"160\"/></w:pPr></w:pPrDefault></w:docDefaults>\
     <w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/></w:style>\
     <w:style w:type=\"paragraph\" w:styleId=\"Heading1\"><w:name w:val=\"heading 1\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:pPr><w:spacing w:before=\"280\" w:after=\"120\"/><w:outlineLvl w:val=\"0\"/></w:pPr><w:rPr><w:b/><w:sz w:val=\"52\"/></w:rPr></w:style>\
     <w:style w:type=\"paragraph\" w:styleId=\"Heading2\"><w:name w:val=\"heading 2\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:pPr><w:spacing w:before=\"240\" w:after=\"100\"/><w:outlineLvl w:val=\"1\"/></w:pPr><w:rPr><w:b/><w:sz w:val=\"40\"/></w:rPr></w:style>\
     <w:style w:type=\"paragraph\" w:styleId=\"Heading3\"><w:name w:val=\"heading 3\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:pPr><w:spacing w:before=\"200\" w:after=\"80\"/><w:outlineLvl w:val=\"2\"/></w:pPr><w:rPr><w:b/><w:sz w:val=\"30\"/></w:rPr></w:style>\
     <w:style w:type=\"paragraph\" w:styleId=\"Quote\"><w:name w:val=\"Quote\"/><w:basedOn w:val=\"Normal\"/><w:pPr><w:ind w:left=\"567\"/><w:spacing w:before=\"120\" w:after=\"120\"/></w:pPr><w:rPr><w:i/><w:color w:val=\"59636F\"/></w:rPr></w:style>\
     <w:style w:type=\"paragraph\" w:styleId=\"ListParagraph\"><w:name w:val=\"List Paragraph\"/><w:basedOn w:val=\"Normal\"/><w:pPr><w:ind w:left=\"720\"/></w:pPr></w:style>\
     </w:styles>"
        .to_string()
}

fn numbering_xml() -> String {
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n\
     <w:numbering xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\
     <w:abstractNum w:abstractNumId=\"0\"><w:lvl w:ilvl=\"0\"><w:start w:val=\"1\"/><w:numFmt w:val=\"bullet\"/><w:lvlText w:val=\"•\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"720\" w:hanging=\"360\"/></w:pPr></w:lvl></w:abstractNum>\
     <w:abstractNum w:abstractNumId=\"1\"><w:lvl w:ilvl=\"0\"><w:start w:val=\"1\"/><w:numFmt w:val=\"decimal\"/><w:lvlText w:val=\"%1.\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"720\" w:hanging=\"360\"/></w:pPr></w:lvl></w:abstractNum>\
     <w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num>\
     <w:num w:numId=\"2\"><w:abstractNumId w:val=\"1\"/></w:num>\
     </w:numbering>"
        .to_string()
}
