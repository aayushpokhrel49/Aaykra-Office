//! Excel Workbook (`.xlsx`) import and export.
//!
//! The reader walks the OOXML spreadsheet package directly so that it can
//! preserve formulas, cached values, shared strings and the most common cell
//! styles without pulling in a large spreadsheet dependency.  The writer emits
//! a compact package accepted by Excel, LibreOffice and Google Sheets.

use std::collections::BTreeMap;

use office_core::{
    Cell, CellValue, NumberFormat, Sheet, TextAlign, Workbook, cell_ref, parse_cell_ref,
};
use quick_xml::Reader;
use quick_xml::events::Event;

use crate::{IoError, IoResult, xml, zip_util};

#[derive(Default)]
struct SharedStrings {
    strings: Vec<String>,
    pending: Option<String>,
    in_text: bool,
}

struct XfStyle {
    number_format: NumberFormat,
    bold: bool,
    italic: bool,
    text_color: Option<office_core::DocColor>,
    fill: Option<office_core::DocColor>,
    align: TextAlign,
}

impl Default for XfStyle {
    fn default() -> Self {
        Self {
            number_format: NumberFormat::General,
            bold: false,
            italic: false,
            text_color: None,
            fill: None,
            align: TextAlign::Left,
        }
    }
}

pub fn read(bytes: &[u8]) -> IoResult<Workbook> {
    let workbook_xml = zip_util::read_entry(bytes, "xl/workbook.xml")?;
    let rels_xml = zip_util::read_entry_optional(bytes, "xl/_rels/workbook.xml.rels")?;
    let shared_xml = zip_util::read_entry_optional(bytes, "xl/sharedStrings.xml")?;
    let styles_xml = zip_util::read_entry_optional(bytes, "xl/styles.xml")?;

    let shared = match shared_xml {
        Some(data) => read_shared_strings(&data)?,
        None => Vec::new(),
    };
    let styles = match styles_xml {
        Some(data) => read_styles(&data)?,
        None => Vec::new(),
    };
    let relationships = match rels_xml {
        Some(data) => read_relationships(&data)?,
        None => BTreeMap::new(),
    };

    let sheet_entries = read_workbook_sheets(&workbook_xml)?;
    if sheet_entries.is_empty() {
        return Err(IoError::Corrupt("workbook has no sheets".into()));
    }

    let mut workbook = Workbook {
        title: "Workbook".into(),
        sheets: Vec::new(),
        active_sheet: 0,
        named_ranges: Vec::new(),
    };

    for (index, (name, relationship_id, sheet_path)) in sheet_entries.iter().enumerate() {
        let path = sheet_path
            .clone()
            .or_else(|| relationships.get(relationship_id.as_str()).cloned())
            .unwrap_or_else(|| {
                if index == 0 {
                    "xl/worksheets/sheet1.xml".to_string()
                } else {
                    format!("xl/worksheets/sheet{}.xml", index + 1)
                }
            });
        let path = normalize_sheet_path(&path);
        let data = match zip_util::read_entry_optional(bytes, &path)? {
            Some(data) => data,
            None => continue,
        };
        let mut sheet = read_sheet(&data, &shared, &styles)?;
        sheet.name = name.clone();
        workbook.sheets.push(sheet);
    }

    if workbook.sheets.is_empty() {
        return Err(IoError::Corrupt("workbook contains no readable sheets".into()));
    }
    workbook.title = "Workbook".into();
    Ok(workbook)
}

fn normalize_sheet_path(path: &str) -> String {
    if path.starts_with('/') {
        path.trim_start_matches('/').to_string()
    } else if path.starts_with("xl/") {
        path.to_string()
    } else {
        format!("xl/{}", path.trim_start_matches('/'))
    }
}

fn read_workbook_sheets(bytes: &[u8]) -> IoResult<Vec<(String, String, Option<String>)>> {
    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().trim_text(false);
    let mut buffer = Vec::new();
    let mut sheets = Vec::new();
    loop {
        match reader.read_event_into(&mut buffer) {
            Ok(Event::Start(event)) | Ok(Event::Empty(event)) => {
                if xml::local_name(&event) == "sheet" {
                    let name = xml::attr(&event, "name").unwrap_or_else(|| "Sheet".into());
                    let rid = xml::attr(&event, "id")
                        .or_else(|| xml::attr(&event, "r:id"))
                        .unwrap_or_default();
                    let path = xml::attr(&event, "sheetPath");
                    sheets.push((name, rid, path));
                }
            }
            Ok(Event::Eof) => break,
            Err(error) => return Err(error.into()),
            _ => {}
        }
        buffer.clear();
    }
    Ok(sheets)
}

fn read_relationships(bytes: &[u8]) -> IoResult<BTreeMap<String, String>> {
    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().trim_text(false);
    let mut buffer = Vec::new();
    let mut out = BTreeMap::new();
    loop {
        match reader.read_event_into(&mut buffer) {
            Ok(Event::Start(event)) | Ok(Event::Empty(event)) => {
                if xml::local_name(&event) == "Relationship" {
                    if let (Some(id), Some(target)) =
                        (xml::attr(&event, "Id"), xml::attr(&event, "Target"))
                    {
                        out.insert(id, normalize_sheet_path(&target));
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(error) => return Err(error.into()),
            _ => {}
        }
        buffer.clear();
    }
    Ok(out)
}

fn read_shared_strings(bytes: &[u8]) -> IoResult<Vec<String>> {
    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().trim_text(false);
    let mut buffer = Vec::new();
    let mut strings = Vec::new();
    let mut current = String::new();
    let mut in_item = false;
    let mut in_text = false;
    loop {
        match reader.read_event_into(&mut buffer) {
            Ok(Event::Start(event)) => match xml::local_name(&event).as_str() {
                "si" => {
                    in_item = true;
                    current.clear();
                }
                "t" if in_item => in_text = true,
                _ => {}
            },
            Ok(Event::End(event)) => match xml::local_name_end(&event).as_str() {
                "si" if in_item => {
                    strings.push(current.clone());
                    in_item = false;
                }
                "t" => in_text = false,
                _ => {}
            },
            Ok(Event::Text(event)) if in_text => {
                current.push_str(&xml::text_of(&event));
            }
            Ok(Event::CData(event)) if in_text => {
                current.push_str(&String::from_utf8_lossy(event.as_ref()));
            }
            Ok(Event::Eof) => break,
            Err(error) => return Err(error.into()),
            _ => {}
        }
        buffer.clear();
    }
    Ok(strings)
}

fn read_styles(bytes: &[u8]) -> IoResult<Vec<XfStyle>> {
    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().trim_text(true);
    let mut buffer = Vec::new();

    #[derive(Clone, Debug, Default)]
    struct FontDraft {
        bold: bool,
        italic: bool,
        color: Option<office_core::DocColor>,
    }

    let mut fonts: Vec<FontDraft> = Vec::new();
    let mut fills: Vec<Option<office_core::DocColor>> = Vec::new();
    let mut xfs: Vec<XfStyle> = Vec::new();
    let mut in_cell_xfs = false;
    let mut current_font = FontDraft::default();
    let mut in_font = false;
    let mut current_fill: Option<office_core::DocColor> = None;
    let mut in_fill = false;

    loop {
        match reader.read_event_into(&mut buffer) {
            Ok(Event::Start(event)) | Ok(Event::Empty(event)) => {
                let name = xml::local_name(&event);
                match name.as_str() {
                    "font" => {
                        in_font = true;
                        current_font = FontDraft::default();
                    }
                    "b" if in_font => current_font.bold = xml::bool_attr(&event, "val"),
                    "i" if in_font => current_font.italic = xml::bool_attr(&event, "val"),
                    "color" if in_font => {
                        if let Some(rgb) = xml::attr(&event, "rgb") {
                            current_font.color = office_core::DocColor::from_hex(&rgb);
                        }
                    }
                    "fgColor" if in_fill => {
                        if let Some(rgb) = xml::attr(&event, "rgb") {
                            current_fill = office_core::DocColor::from_hex(&rgb);
                        }
                    }
                    "fill" => {
                        in_fill = true;
                        current_fill = None;
                    }
                    "cellXfs" => in_cell_xfs = true,
                    "xf" if in_cell_xfs => {
                        let num_fmt = xml::attr(&event, "numFmtId")
                            .and_then(|value| value.parse::<u32>().ok())
                            .unwrap_or(0);
                        let font_id = xml::attr(&event, "fontId")
                            .and_then(|value| value.parse::<usize>().ok())
                            .unwrap_or(0);
                        let fill_id = xml::attr(&event, "fillId")
                            .and_then(|value| value.parse::<usize>().ok())
                            .unwrap_or(0);
                        let font = fonts.get(font_id).cloned().unwrap_or_default();
                        let fill = fills.get(fill_id).copied().flatten();
                        xfs.push(XfStyle {
                            number_format: match num_fmt {
                                9 | 10 | 38 | 39 | 40 => NumberFormat::Percent,
                                5 | 6 | 7 | 8 | 42 | 43 | 44 => {
                                    NumberFormat::Currency
                                }
                                1 | 2 | 3 | 4 | 37 => NumberFormat::Number,
                                _ => NumberFormat::General,
                            },
                            bold: font.bold,
                            italic: font.italic,
                            text_color: font.color,
                            fill,
                            align: TextAlign::Left,
                        });
                    }
                    _ => {}
                }
            }
            Ok(Event::End(event)) => match xml::local_name_end(&event).as_str() {
                "font" if in_font => {
                    in_font = false;
                    fonts.push(std::mem::take(&mut current_font));
                }
                "fill" if in_fill => {
                    in_fill = false;
                    fills.push(current_fill.take());
                }
                "cellXfs" => in_cell_xfs = false,
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(error) => return Err(error.into()),
            _ => {}
        }
        buffer.clear();
    }
    Ok(xfs)
}

fn read_sheet(bytes: &[u8], shared: &[String], styles: &[XfStyle]) -> IoResult<Sheet> {
    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().trim_text(false);
    let mut buffer = Vec::new();
    let mut sheet = Sheet::new("Sheet");
    let mut current_cell: Option<(u32, u32)> = None;
    let mut current_style = 0usize;
    let mut current_type = String::new();
    let mut current_formula = String::new();
    let mut current_value = String::new();
    let mut in_value = false;
    let mut in_formula = false;
    let mut in_inline_string = false;
    let mut in_inline_text = false;

    loop {
        match reader.read_event_into(&mut buffer) {
            Ok(Event::Start(event)) => {
                let name = xml::local_name(&event);
                match name.as_str() {
                    "col" => {
                        if let (Some(min), Some(width)) = (
                            xml::attr(&event, "min").and_then(|v| v.parse::<u32>().ok()),
                            xml::attr(&event, "width").and_then(|v| v.parse::<f32>().ok()),
                        ) {
                            sheet.col_widths.insert(min.saturating_sub(1), width * 7.5 + 8.0);
                        }
                    }
                    "row" => {
                        if let (Some(row), Some(height)) = (
                            xml::attr(&event, "r").and_then(|v| v.parse::<u32>().ok()),
                            xml::attr(&event, "ht").and_then(|v| v.parse::<f32>().ok()),
                        ) {
                            sheet.row_heights.insert(row.saturating_sub(1), height * 1.333);
                        }
                    }
                    "c" => {
                        if let Some(reference) = xml::attr(&event, "r") {
                            if let Some((col, row)) = parse_cell_ref(&reference) {
                                current_cell = Some((col, row));
                                current_style = xml::attr(&event, "s")
                                    .and_then(|v| v.parse::<usize>().ok())
                                    .unwrap_or(0);
                                current_type = xml::attr(&event, "t").unwrap_or_default();
                                current_formula.clear();
                                current_value.clear();
                            }
                        }
                    }
                    "f" => in_formula = true,
                    "v" => in_value = true,
                    "is" => in_inline_string = true,
                    "t" if in_inline_string => in_inline_text = true,
                    _ => {}
                }
            }
            Ok(Event::End(event)) => match xml::local_name_end(&event).as_str() {
                "c" => {
                    if let Some((col, row)) = current_cell.take() {
                        let input = if !current_formula.is_empty() {
                            format!("={}", current_formula)
                        } else if current_type == "s" {
                            current_value
                                .parse::<usize>()
                                .ok()
                                .and_then(|index| shared.get(index).cloned())
                                .unwrap_or_default()
                        } else if in_inline_string || current_type == "inlineStr" {
                            current_value.clone()
                        } else if current_type == "b" {
                            if current_value.trim() == "1" {
                                "TRUE".into()
                            } else {
                                "FALSE".into()
                            }
                        } else {
                            current_value.clone()
                        };
                        if !input.is_empty() {
                            let mut cell = Cell::new(input.clone());
                            if let Some(style) = styles.get(current_style) {
                                cell.style.bold = style.bold;
                                cell.style.italic = style.italic;
                                cell.style.align = style.align;
                                cell.style.number_format = style.number_format;
                                cell.style.text_color = style.text_color;
                                cell.style.fill = style.fill;
                            }
                            cell.value = if !current_value.is_empty() {
                                Sheet::literal_value(&current_value)
                            } else if !current_formula.is_empty() {
                                CellValue::Empty
                            } else {
                                Sheet::literal_value(&input)
                            };
                            if !cell.input.is_empty() {
                                sheet.cells.insert((col, row), cell);
                            }
                        }
                    }
                    current_formula.clear();
                    current_value.clear();
                    in_inline_string = false;
                    in_value = false;
                    in_formula = false;
                }
                "v" => in_value = false,
                "f" => in_formula = false,
                "t" => in_inline_text = false,
                "is" => in_inline_string = false,
                _ => {}
            },
            Ok(Event::Text(event)) => {
                if in_value {
                    current_value.push_str(&xml::text_of(&event));
                } else if in_formula {
                    current_formula.push_str(&xml::text_of(&event));
                } else if in_inline_text {
                    current_value.push_str(&xml::text_of(&event));
                }
            }
            Ok(Event::CData(event)) => {
                if in_value || in_formula || in_inline_text {
                    let text = String::from_utf8_lossy(event.as_ref()).into_owned();
                    if in_value {
                        current_value.push_str(&text);
                    } else if in_formula {
                        current_formula.push_str(&text);
                    } else {
                        current_value.push_str(&text);
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(error) => return Err(error.into()),
            _ => {}
        }
        buffer.clear();
    }
    Ok(sheet)
}

pub fn write(workbook: &Workbook) -> IoResult<Vec<u8>> {
    let mut shared: Vec<String> = Vec::new();
    let mut shared_index: BTreeMap<String, usize> = BTreeMap::new();
    let mut sheet_xml = Vec::new();

    for sheet in &workbook.sheets {
        let mut cells: Vec<((u32, u32), &Cell)> = sheet
            .cells
            .iter()
            .map(|(&coord, cell)| (coord, cell))
            .collect();
        cells.sort_by_key(|(coord, _)| (coord.1, coord.0));

        let mut rows: BTreeMap<u32, Vec<&Cell>> = BTreeMap::new();
        for (coord, cell) in cells {
            rows.entry(coord.1).or_default().push(cell);
        }

        let mut xml_out = String::new();
        xml_out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n");
        xml_out.push_str("<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">");
        if let Some((min_col, min_row, max_col, max_row)) = sheet.used_bounds() {
            xml_out.push_str(&format!(
                "<dimension ref=\"{}:{}\"/>",
                cell_ref(min_col, min_row),
                cell_ref(max_col, max_row)
            ));
        }
        xml_out.push_str("<sheetViews><sheetView workbookViewId=\"0\"/></sheetViews>");
        xml_out.push_str("<sheetFormatPr defaultRowHeight=\"15\"/>");
        if !sheet.col_widths.is_empty() {
            xml_out.push_str("<cols>");
            let mut widths: Vec<_> = sheet.col_widths.iter().collect();
            widths.sort_by_key(|(col, _)| **col);
            for (&col, &width) in widths {
                xml_out.push_str(&format!(
                    "<col min=\"{}\" max=\"{}\" width=\"{:.2}\" customWidth=\"1\"/>",
                    col + 1,
                    col + 1,
                    (width - 8.0).max(1.0) / 7.5
                ));
            }
            xml_out.push_str("</cols>");
        }
        xml_out.push_str("<sheetData>");
        for (row, cells) in rows {
            xml_out.push_str(&format!("<row r=\"{}\">", row + 1));
            for cell in cells {
                let coord = sheet
                    .cells
                    .iter()
                    .find(|(_, c)| std::ptr::eq(*c, cell))
                    .map(|(k, _)| *k)
                    .unwrap_or((0, row));
                let reference = cell_ref(coord.0, coord.1);
                let style = " s=\"0\"";
                if let Some(formula) = &cell.formula {
                    let cached = cell.value.display(NumberFormat::General);
                    xml_out.push_str(&format!("<c r=\"{reference}\"{style}><f>{}</f>", xml::escape_text(formula)));
                    if !cached.is_empty() && cached != "#CYCLE!" {
                        xml_out.push_str(&format!("<v>{}</v>", xml::escape_text(&cached)));
                    }
                    xml_out.push_str("</c>");
                } else {
                    match &cell.value {
                        CellValue::Number(value) => {
                            xml_out.push_str(&format!(
                                "<c r=\"{reference}\"{style}><v>{value}</v></c>"
                            ));
                        }
                        CellValue::Bool(value) => {
                            xml_out.push_str(&format!(
                                "<c r=\"{reference}\" t=\"b\"{style}><v>{}</v></c>",
                                if *value { 1 } else { 0 }
                            ));
                        }
                        CellValue::Empty => {
                            let text = cell.input.trim();
                            if !text.is_empty() {
                                xml_out.push_str(&format!(
                                    "<c r=\"{reference}\" t=\"inlineStr\"{style}><is><t>{}</t></is></c>",
                                    xml::escape_text(text)
                                ));
                            }
                        }
                        CellValue::Error(error) => {
                            xml_out.push_str(&format!(
                                "<c r=\"{reference}\" t=\"e\"{style}><v>{}</v></c>",
                                error.as_str()
                            ));
                        }
                        CellValue::Text(text) => {
                            let index = if let Some(index) = shared_index.get(text) {
                                *index
                            } else {
                                let index = shared.len();
                                shared.push(text.clone());
                                shared_index.insert(text.clone(), index);
                                index
                            };
                            xml_out.push_str(&format!(
                                "<c r=\"{reference}\" t=\"s\"{style}><v>{index}</v></c>"
                            ));
                        }
                    }
                }
            }
            xml_out.push_str("</row>");
        }
        xml_out.push_str("</sheetData></worksheet>");
        sheet_xml.push(xml_out);
    }

    let mut entries = BTreeMap::new();
    entries.insert(
        "[Content_Types].xml".to_string(),
        content_types(workbook.sheets.len()).into_bytes(),
    );
    entries.insert(
        "_rels/.rels".to_string(),
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
         <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/>\
         </Relationships>"
            .to_string()
            .into_bytes(),
    );
    entries.insert(
        "xl/workbook.xml".to_string(),
        workbook_xml(workbook).into_bytes(),
    );
    let mut rels = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">");
    for index in 0..workbook.sheets.len() {
        rels.push_str(&format!(
            "<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{}.xml\"/>",
            index + 1,
            index + 1
        ));
    }
    rels.push_str(&format!(
        "<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>",
        workbook.sheets.len() + 1
    ));
    rels.push_str(&format!(
        "<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings\" Target=\"sharedStrings.xml\"/>",
        workbook.sheets.len() + 2
    ));
    rels.push_str("</Relationships>");
    entries.insert("xl/_rels/workbook.xml.rels".to_string(), rels.into_bytes());
    entries.insert("xl/styles.xml".to_string(), styles_xml().into_bytes());

    let mut shared_xml = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<sst xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" count=\"");
    shared_xml.push_str(&shared.len().to_string());
    shared_xml.push_str("\" uniqueCount=\"");
    shared_xml.push_str(&shared.len().to_string());
    shared_xml.push_str("\">");
    for text in &shared {
        shared_xml.push_str(&format!("<si><t xml:space=\"preserve\">{}</t></si>", xml::escape_text(text)));
    }
    shared_xml.push_str("</sst>");
    entries.insert("xl/sharedStrings.xml".to_string(), shared_xml.into_bytes());

    for (index, sheet) in sheet_xml.into_iter().enumerate() {
        entries.insert(
            format!("xl/worksheets/sheet{}.xml", index + 1),
            sheet.into_bytes(),
        );
    }
    zip_util::write_entries(&entries)
}

fn content_types(sheet_count: usize) -> String {
    let mut xml_out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">");
    xml_out.push_str("<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>");
    xml_out.push_str("<Default Extension=\"xml\" ContentType=\"application/xml\"/>");
    xml_out.push_str("<Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>");
    xml_out.push_str("<Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>");
    xml_out.push_str("<Override PartName=\"/xl/sharedStrings.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml\"/>");
    for index in 1..=sheet_count {
        xml_out.push_str(&format!(
            "<Override PartName=\"/xl/worksheets/sheet{index}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"
        ));
    }
    xml_out.push_str("</Types>");
    xml_out
}

fn workbook_xml(workbook: &Workbook) -> String {
    let mut xml_out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><bookViews><workbookView activeTab=\"");
    xml_out.push_str(&workbook.active_sheet.to_string());
    xml_out.push_str("\"/></bookViews><sheets>");
    for (index, sheet) in workbook.sheets.iter().enumerate() {
        xml_out.push_str(&format!(
            "<sheet name=\"{}\" sheetId=\"{}\" r:id=\"rId{}\"/>",
            xml::escape_attr(&sheet.name),
            index + 1,
            index + 1
        ));
    }
    xml_out.push_str("</sheets></workbook>");
    xml_out
}

fn styles_xml() -> String {
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
     <styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
     <fonts count=\"1\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts>\
     <fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills>\
     <borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders>\
     <cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>\
     <cellXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/></cellXfs>\
     <cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles>\
     </styleSheet>"
        .to_string()
}
