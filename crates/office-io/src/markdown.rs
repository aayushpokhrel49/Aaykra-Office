//! Markdown import/export. Supports headings, lists, quotes, and the common
//! inline emphasis forms. Unknown HTML is flattened to its text content.

use office_core::{
    BlockKind, InlineRun, InlineStyle, TextAlign, TextBlock, TextDocument,
};

pub fn parse(source: &str) -> TextDocument {
    let source = source.replace("\r\n", "\n").replace('\r', "\n");
    let mut doc = TextDocument {
        blocks: Vec::new(),
        ..Default::default()
    };
    doc.blocks.clear();
    let mut next_id = 1u64;

    let mut paragraph: Vec<String> = Vec::new();
    let mut in_code = false;
    let mut code_fence = String::new();

    let mut flush_paragraph = |paragraph: &mut Vec<String>, next_id: &mut u64, blocks: &mut Vec<TextBlock>| {
        if paragraph.is_empty() {
            return;
        }
        let text = paragraph.join(" ");
        paragraph.clear();
        if text.trim().is_empty() {
            return;
        }
        let runs = parse_inline(&text);
        blocks.push(TextBlock {
            id: *next_id,
            kind: BlockKind::Paragraph,
            align: TextAlign::Left,
            runs,
            space_before: 0.0,
            space_after: 8.0,
            indent: 0.0,
        });
        *next_id = next_id.saturating_add(1);
    };

    for line in source.lines() {
        let trimmed = line.trim_start();
        if in_code {
            if trimmed.starts_with("```") {
                in_code = false;
                code_fence.clear();
                continue;
            }
            let style = InlineStyle {
                font_family: Some("Monospace".to_string()),
                ..Default::default()
            };
            doc.blocks.push(TextBlock {
                id: next_id,
                kind: BlockKind::Quote,
                align: TextAlign::Left,
                runs: vec![InlineRun::new(line, style)],
                space_before: 0.0,
                space_after: 2.0,
                indent: 12.0,
            });
            next_id = next_id.saturating_add(1);
            continue;
        }
        if trimmed.starts_with("```") {
            flush_paragraph(&mut paragraph, &mut next_id, &mut doc.blocks);
            in_code = true;
            code_fence = trimmed.chars().take_while(|c| *c == '`').collect();
            let _ = code_fence;
            continue;
        }
        if trimmed.is_empty() {
            flush_paragraph(&mut paragraph, &mut next_id, &mut doc.blocks);
            continue;
        }
        if trimmed == "---" || trimmed == "***" || trimmed == "___" {
            flush_paragraph(&mut paragraph, &mut next_id, &mut doc.blocks);
            continue;
        }

        let (kind, content) = if let Some(rest) = trimmed.strip_prefix("### ") {
            (Some(BlockKind::Heading3), rest)
        } else if let Some(rest) = trimmed.strip_prefix("## ") {
            (Some(BlockKind::Heading2), rest)
        } else if let Some(rest) = trimmed.strip_prefix("# ") {
            (Some(BlockKind::Heading1), rest)
        } else if let Some(rest) = trimmed.strip_prefix("> ") {
            (Some(BlockKind::Quote), rest)
        } else if let Some(rest) = strip_bullet(trimmed) {
            (Some(BlockKind::Bullet), rest)
        } else if let Some(rest) = strip_number(trimmed) {
            (Some(BlockKind::Numbered), rest)
        } else {
            (None, line)
        };

        if let Some(kind) = kind {
            flush_paragraph(&mut paragraph, &mut next_id, &mut doc.blocks);
            let runs = parse_inline(content);
            doc.blocks.push(TextBlock {
                id: next_id,
                kind,
                align: TextAlign::Left,
                runs,
                space_before: if kind.is_heading() { 10.0 } else { 0.0 },
                space_after: if kind.is_heading() { 6.0 } else { 4.0 },
                indent: if kind.is_list() { 18.0 } else { 0.0 },
            });
            next_id = next_id.saturating_add(1);
        } else {
            paragraph.push(line.trim().to_string());
        }
    }
    flush_paragraph(&mut paragraph, &mut next_id, &mut doc.blocks);

    if doc.blocks.is_empty() {
        let block = TextBlock::with_text(next_id, "");
        doc.blocks.push(block);
        next_id = next_id.saturating_add(1);
    }
    doc.next_block_id = next_id;
    doc.title = doc
        .blocks
        .iter()
        .find(|block| block.kind.is_heading())
        .map(TextBlock::plain_text)
        .filter(|text| !text.trim().is_empty())
        .unwrap_or_else(|| "Untitled document".to_string());
    doc
}

fn strip_bullet(line: &str) -> Option<&str> {
    line.strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))
        .or_else(|| line.strip_prefix("+ "))
}

fn strip_number(line: &str) -> Option<&str> {
    let digits = line.chars().take_while(|ch| ch.is_ascii_digit()).count();
    if digits == 0 {
        return None;
    }
    let rest = line.get(digits..)?;
    rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") "))
}

fn parse_inline(text: &str) -> Vec<InlineRun> {
    let mut runs = Vec::new();
    parse_inline_into(text, InlineStyle::default(), &mut runs);
    office_core::normalize_runs(&mut runs);
    if runs.is_empty() {
        runs.push(InlineRun::plain(""));
    }
    runs
}

fn parse_inline_into(text: &str, style: InlineStyle, runs: &mut Vec<InlineRun>) {
    let mut plain = String::new();
    let mut index = 0usize;
    let chars: Vec<char> = text.chars().collect();
    while index < chars.len() {
        let ch = chars[index];
        if ch == '\\' {
            if let Some(next) = chars.get(index + 1) {
                plain.push(*next);
                index += 2;
                continue;
            }
        }
        if ch == '`' {
            if let Some(end) = find_char(&chars, index + 1, '`') {
                flush_plain(&mut plain, &style, runs);
                let mut code_style = style.clone();
                code_style.font_family = Some("Monospace".to_string());
                let content: String = chars[index + 1..end].iter().collect();
                runs.push(InlineRun::new(content, code_style));
                index = end + 1;
                continue;
            }
        }
        if (ch == '*' || ch == '_' || ch == '~') && index + 1 < chars.len() {
            let double = chars.get(index + 1) == Some(&ch);
            if double {
                let marker_len = if chars.get(index + 2) == Some(&ch) { 3 } else { 2 };
                if let Some(end) = find_marker(&chars, index + marker_len, ch, marker_len) {
                    flush_plain(&mut plain, &style, runs);
                    let mut inner_style = style.clone();
                    match ch {
                        '*' | '_' => {
                            if marker_len == 3 {
                                inner_style.bold = !style.bold;
                                inner_style.italic = !style.italic;
                            } else {
                                inner_style.bold = !style.bold;
                            }
                        }
                        '~' => inner_style.strikethrough = !style.strikethrough,
                        _ => {}
                    }
                    let inner: String = chars[index + marker_len..end].iter().collect();
                    parse_inline_into(&inner, inner_style, runs);
                    index = end + marker_len;
                    continue;
                }
            } else if ch == '*' || ch == '_' {
                if let Some(end) = find_marker(&chars, index + 1, ch, 1) {
                    flush_plain(&mut plain, &style, runs);
                    let mut inner_style = style.clone();
                    inner_style.italic = !style.italic;
                    let inner: String = chars[index + 1..end].iter().collect();
                    parse_inline_into(&inner, inner_style, runs);
                    index = end + 1;
                    continue;
                }
            }
        }
        if ch == '[' {
            if let Some(close) = find_char(&chars, index + 1, ']') {
                if chars.get(close + 1) == Some(&'(')
                    && let Some(paren) = find_char(&chars, close + 2, ')')
                {
                    let label: String = chars[index + 1..close].iter().collect();
                    parse_inline_into(&label, style.clone(), runs);
                    index = paren + 1;
                    continue;
                }
            }
        }
        if ch == '<' {
            if let Some(close) = find_char(&chars, index + 1, '>') {
                index = close + 1;
                continue;
            }
        }
        plain.push(ch);
        index += 1;
    }
    flush_plain(&mut plain, &style, runs);
}

fn flush_plain(plain: &mut String, style: &InlineStyle, runs: &mut Vec<InlineRun>) {
    if plain.is_empty() {
        return;
    }
    runs.push(InlineRun::new(std::mem::take(plain), style.clone()));
}

fn find_char(chars: &[char], start: usize, target: char) -> Option<usize> {
    (start..chars.len()).find(|index| chars.get(*index) == Some(&target))
}

fn find_marker(chars: &[char], start: usize, marker: char, len: usize) -> Option<usize> {
    let mut index = start;
    while index + len <= chars.len() {
        if (0..len).all(|offset| chars.get(index + offset) == Some(&marker)) {
            return Some(index);
        }
        index += 1;
    }
    None
}

pub fn write(doc: &TextDocument) -> String {
    let mut out = String::new();
    let mut previous_was_list = false;
    for (index, block) in doc.blocks.iter().enumerate() {
        let prefix = match block.kind {
            BlockKind::Heading1 => "# ",
            BlockKind::Heading2 => "## ",
            BlockKind::Heading3 => "### ",
            BlockKind::Bullet => "- ",
            BlockKind::Numbered => "1. ",
            BlockKind::Quote => "> ",
            BlockKind::Paragraph => "",
        };
        if index > 0 && !(previous_was_list && block.kind.is_list()) {
            out.push('\n');
        }
        out.push_str(prefix);
        out.push_str(&write_runs(&block.runs, block.kind));
        out.push('\n');
        previous_was_list = block.kind.is_list();
    }
    out
}

fn write_runs(runs: &[InlineRun], kind: BlockKind) -> String {
    let mut out = String::new();
    for run in runs {
        let mut text = run.text.clone();
        if kind.is_heading() || block_style_is_bold(kind) {
            // The heading marker already conveys emphasis.
        }
        if run.style.font_family.as_deref() == Some("Monospace") {
            text = format!("`{}`", text.replace('`', "\\`"));
        } else {
            if run.style.bold && run.style.italic {
                text = format!("***{text}***");
            } else if run.style.bold {
                text = format!("**{text}**");
            } else if run.style.italic {
                text = format!("*{text}*");
            }
            if run.style.strikethrough {
                text = format!("~~{text}~~");
            }
            if run.style.underline {
                text = format!("<u>{text}</u>");
            }
        }
        out.push_str(&text);
    }
    out.trim_end().to_string()
}

fn block_style_is_bold(kind: BlockKind) -> bool {
    kind.is_heading()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_basic_markdown() {
        let source = "# Title\n\nHello **bold** and *italic*.\n\n- one\n- two\n";
        let doc = parse(source);
        assert_eq!(doc.blocks.len(), 4);
        let output = write(&doc);
        assert!(output.contains("# Title"));
        assert!(output.contains("**bold**"));
        assert!(output.contains("- one"));
    }

    #[test]
    fn inline_emphasis_is_preserved() {
        let doc = parse("A **strong** word and a *soft* one.");
        let runs = &doc.blocks[0].runs;
        assert!(runs.iter().any(|run| run.style.bold));
        assert!(runs.iter().any(|run| run.style.italic));
    }
}
