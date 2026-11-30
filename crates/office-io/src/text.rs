//! Plain text import/export.

use office_core::{InlineRun, TextAlign, TextBlock, TextDocument};

pub fn parse(bytes: &[u8]) -> TextDocument {
    let source = String::from_utf8_lossy(bytes);
    let normalized = source.replace("\r\n", "\n").replace('\r', "\n");
    let mut doc = TextDocument {
        blocks: Vec::new(),
        ..Default::default()
    };
    doc.blocks.clear();
    let mut next_id = 1u64;
    for line in normalized.lines() {
        let block = TextBlock {
            id: next_id,
            kind: office_core::BlockKind::Paragraph,
            align: TextAlign::Left,
            runs: if line.is_empty() {
                vec![InlineRun::plain("")]
            } else {
                vec![InlineRun::plain(line)]
            },
            space_before: 0.0,
            space_after: 6.0,
            indent: 0.0,
        };
        doc.blocks.push(block);
        next_id = next_id.saturating_add(1);
    }
    if doc.blocks.is_empty() {
        doc.blocks.push(TextBlock::with_text(next_id, ""));
        next_id = next_id.saturating_add(1);
    }
    doc.next_block_id = next_id;
    doc
}

pub fn write(doc: &TextDocument) -> String {
    let mut out = String::new();
    for block in &doc.blocks {
        for run in &block.runs {
            out.push_str(&run.text);
        }
        out.push('\n');
    }
    out
}
