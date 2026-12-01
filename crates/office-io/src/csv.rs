//! RFC 4180 CSV import/export with delimiter sniffing.

use std::collections::HashMap;

use office_core::{
    Cell, Sheet, Workbook, DEFAULT_COL_WIDTH,
};

pub fn read(bytes: &[u8]) -> crate::IoResult<Workbook> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_start_matches('\u{feff}');
    let delimiter = sniff_delimiter(text);
    let records = parse_records(text, delimiter);
    let mut sheet = Sheet::new("Sheet1");
    let mut max_col_widths: HashMap<u32, usize> = HashMap::new();

    for (row_index, record) in records.iter().enumerate() {
        if row_index > office_core::MAX_ROWS as usize {
            break;
        }
        for (col_index, field) in record.iter().enumerate() {
            if col_index > office_core::MAX_COLS as usize {
                break;
            }
            if field.is_empty() {
                continue;
            }
            let coord = (col_index as u32, row_index as u32);
            let mut cell = Cell::new(field);
            if !cell.is_formula() {
                cell.value = Sheet::literal_value(field);
            }
            sheet.cells.insert(coord, cell);
            let width = max_col_widths.entry(col_index as u32).or_insert(0);
            *width = (*width).max(field.chars().count().min(40));
        }
    }

    for (col, chars) in max_col_widths {
        let width = (48.0 + chars as f32 * 7.2).clamp(72.0, DEFAULT_COL_WIDTH * 2.5);
        sheet.col_widths.insert(col, width);
    }

    Ok(Workbook {
        title: "Imported spreadsheet".to_string(),
        sheets: vec![sheet],
        active_sheet: 0,
        named_ranges: Vec::new(),
    })
}

pub fn write(workbook: &Workbook) -> String {
    let sheet = workbook.active();
    let Some((min_col, min_row, max_col, max_row)) = sheet.used_bounds() else {
        return String::new();
    };
    let mut out = String::new();
    for row in min_row..=max_row {
        for col in min_col..=max_col {
            if col > min_col {
                out.push(',');
            }
            let value = sheet
                .cell((col, row))
                .map(|cell| {
                    if cell.value.is_empty() && cell.formula.is_none() {
                        cell.input.clone()
                    } else {
                        cell.value.display(cell.style.number_format)
                    }
                })
                .unwrap_or_default();
            out.push_str(&escape_field(&value));
        }
        out.push('\n');
    }
    out
}

fn sniff_delimiter(text: &str) -> char {
    let mut commas = 0usize;
    let mut semicolons = 0usize;
    let mut tabs = 0usize;
    let mut in_quotes = false;
    for ch in text.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ',' if !in_quotes => commas += 1,
            ';' if !in_quotes => semicolons += 1,
            '\t' if !in_quotes => tabs += 1,
            '\n' => break,
            _ => {}
        }
    }
    if tabs > commas && tabs > semicolons {
        '\t'
    } else if semicolons > commas {
        ';'
    } else {
        ','
    }
}

fn parse_records(text: &str, delimiter: char) -> Vec<Vec<String>> {
    let mut records = Vec::new();
    let mut record: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(ch);
            }
            continue;
        }
        match ch {
            '"' if field.is_empty() => in_quotes = true,
            '\\' => {
                if let Some(next) = chars.peek().copied() {
                    if next == delimiter || next == '"' {
                        chars.next();
                        field.push(next);
                    } else {
                        field.push(ch);
                    }
                } else {
                    field.push(ch);
                }
            }
            _ if ch == delimiter => {
                record.push(std::mem::take(&mut field));
            }
            '\n' => {
                record.push(std::mem::take(&mut field));
                records.push(std::mem::take(&mut record));
            }
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    continue;
                }
                record.push(std::mem::take(&mut field));
                records.push(std::mem::take(&mut record));
            }
            _ => field.push(ch),
        }
    }
    if !field.is_empty() || !record.is_empty() {
        record.push(field);
        records.push(record);
    }
    records
}

fn escape_field(value: &str) -> String {
    if value
        .chars()
        .any(|ch| matches!(ch, ',' | ';' | '"' | '\n' | '\r' | '\t'))
    {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

/// A helper used by the Calc editor when pasting tab-separated clipboard data.
/// Tab-separated import helper retained for the Android bridge.
#[allow(dead_code)]
pub fn parse_tsv(text: &str) -> Vec<Vec<String>> {
    parse_records(text, '\t')
}

#[cfg(test)]
mod tests {
    use super::*;
    use office_core::{CellValue, NumberFormat};

    #[test]
    fn quoted_fields_round_trip() {
        let workbook = read(b"name,amount\n\"Doe, Jane\",12.5\n").expect("csv parses");
        let sheet = workbook.active();
        assert_eq!(
            sheet.cell((0, 1)).map(|c| c.input.clone()),
            Some("Doe, Jane".to_string())
        );
        assert_eq!(sheet.cell((1, 1)).map(|c| c.value.clone()), Some(CellValue::Number(12.5)));
        let rendered = write(&workbook);
        assert!(rendered.contains("\"Doe, Jane\""));
    }

    #[test]
    fn semicolon_delimiter_is_detected() {
        let records = parse_records("a;b\n1;2\n", ';');
        assert_eq!(records.len(), 2);
        assert_eq!(records[0], vec!["a", "b"]);
    }

    #[test]
    fn number_formats_render() {
        let mut workbook = Workbook::default();
        workbook.active_mut().set_input((0, 0), "1234.5");
        if let Some(cell) = workbook.active_mut().cells.get_mut(&(0, 0)) {
            cell.value = CellValue::Number(1234.5);
            cell.style.number_format = NumberFormat::Currency;
            cell.style.align = office_core::TextAlign::Right;
        }
        assert!(write(&workbook).contains("$1234.50"));
    }
}
