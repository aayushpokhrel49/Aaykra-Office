//! Writer: paginated rich-text editing for DOCX, Markdown, and plain text.

use std::path::PathBuf;
use std::time::Duration;

use gpui::{
    App, Context, FocusHandle, Focusable, FontStyle, FontWeight, HighlightStyle, IntoElement,
    Div, KeyDownEvent, MouseButton, Render, ScrollHandle, SharedString, StyledText, Task,
    Window, div, prelude::*, px,
};
use office_core::{
    AlignCenter, AlignJustify, AlignLeft, AlignRight, BlockKind, BodyText, Bold, ClearFormatting,
    CommandHistory, DecreaseFontSize, DocColor, DocKind, EditorStats, EditorView, Escape,
    FileFormat, Heading1, Heading2, Heading3, IncreaseFontSize,
    InlineRun, InlineStyle, Italic, RibbonButton, RibbonGroup, RibbonIcon, RibbonSpec,
    RibbonTab, StylePatch, TextBlock, TextDocument, ToggleBullets, ToggleHighlight,
    ToggleNumbered, ToggleOrientation, TogglePageSize, ToggleSidebar, Underline, normalize_runs,
    apply_style_to_runs, runs_len,
    actions as core_actions,
};
use office_core::history::ReplaceModel;
use office_io::IoError;
use office_ui::{ActiveTheme, icon_glyph, ribbon_groups};

const PAGE_GAP: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Cursor {
    block: usize,
    offset: usize,
}

impl Cursor {
    fn new() -> Self {
        Self {
            block: 0,
            offset: 0,
        }
    }
}

struct PageSlice {
    range: std::ops::Range<usize>,
}

pub struct WriterEditor {
    document: TextDocument,
    history: CommandHistory<TextDocument>,
    focus: FocusHandle,
    path: Option<PathBuf>,
    dirty: bool,
    cursor: Cursor,
    selection: Option<Cursor>,
    typing_style: InlineStyle,
    zoom: f32,
    sidebar: bool,
    scroll: ScrollHandle,
    last_saved_label: String,
    _autosave: Option<Task<()>>,
}

impl WriterEditor {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self::from_document(TextDocument::blank(), None, cx)
    }

    pub fn from_document(
        document: TextDocument,
        path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut document = document;
        document.normalize();
        document.repair_ids();
        Self {
            document,
            history: CommandHistory::new(250),
            focus: cx.focus_handle(),
            path,
            dirty: false,
            cursor: Cursor::new(),
            selection: None,
            typing_style: InlineStyle::default(),
            zoom: 1.0,
            sidebar: true,
            scroll: ScrollHandle::new(),
            last_saved_label: "Not saved yet".to_string(),
            _autosave: None,
        }
    }

    pub fn document(&self) -> &TextDocument {
        &self.document
    }

    pub fn set_document(&mut self, document: TextDocument) {
        self.document = document;
        self.document.normalize();
        self.document.repair_ids();
        self.history.clear();
        self.dirty = false;
        self.cursor = Cursor::new();
        self.selection = None;
    }

    pub fn ribbon_spec(&self) -> RibbonSpec {
        let current_kind = self
            .document
            .blocks
            .get(self.cursor.block)
            .map(|block| block.kind)
            .unwrap_or_default();
        let mut home = vec![
            RibbonGroup::new(
                "File",
                vec![
                    button("writer-save", "Save", RibbonIcon::SAVE, "Save document", Some("Ctrl S"), || Box::new(office_core::Save)),
                    button("writer-export", "Export", RibbonIcon::EXPORT, "Export as PDF", None, || Box::new(office_core::ExportPdf)),
                    button("writer-undo", "Undo", RibbonIcon::UNDO, "Undo last edit", Some("Ctrl Z"), || Box::new(office_core::Undo)),
                    button("writer-redo", "Redo", RibbonIcon::REDO, "Redo", Some("Ctrl ⇧ Z"), || Box::new(office_core::Redo)),
                ],
            ),
            RibbonGroup::new("Clipboard", vec![
                button("writer-cut", "Cut", RibbonIcon::CUT, "Cut selection", Some("Ctrl X"), || Box::new(office_core::Cut)),
                button("writer-copy", "Copy", RibbonIcon::COPY, "Copy selection", Some("Ctrl C"), || Box::new(office_core::Copy)),
                button("writer-paste", "Paste", RibbonIcon::PASTE, "Paste", Some("Ctrl V"), || Box::new(office_core::Paste)),
            ]),
            RibbonGroup::new("Text", vec![
                button("writer-bold", "Bold", RibbonIcon::BOLD, "Bold", Some("Ctrl B"), || Box::new(Bold)),
                button("writer-italic", "Italic", RibbonIcon::ITALIC, "Italic", Some("Ctrl I"), || Box::new(Italic)),
                button("writer-underline", "Underline", RibbonIcon::UNDERLINE, "Underline", Some("Ctrl U"), || Box::new(Underline)),
                button("writer-strike", "Strike", RibbonIcon::STRIKE, "Strikethrough", None, || Box::new(office_core::Strikethrough)),
                button("writer-highlight", "Highlight", RibbonIcon::HIGHLIGHT, "Highlight selection", None, || Box::new(ToggleHighlight)),
                button("writer-clear", "Clear", RibbonIcon::CLEAR, "Clear formatting", None, || Box::new(ClearFormatting)),
            ]),
            RibbonGroup::new("Styles", vec![
                button("writer-h1", "H1", RibbonIcon::HEADING, "Heading 1", None, || Box::new(Heading1)).toggled(current_kind == BlockKind::Heading1),
                button("writer-h2", "H2", RibbonIcon::HEADING, "Heading 2", None, || Box::new(Heading2)).toggled(current_kind == BlockKind::Heading2),
                button("writer-h3", "H3", RibbonIcon::HEADING, "Heading 3", None, || Box::new(Heading3)).toggled(current_kind == BlockKind::Heading3),
                button("writer-body", "Body", RibbonIcon::TEXT, "Body text", None, || Box::new(BodyText)).toggled(current_kind == BlockKind::Paragraph),
                button("writer-bullets", "Bullets", RibbonIcon::BULLETS, "Bulleted list", None, || Box::new(ToggleBullets)).toggled(current_kind == BlockKind::Bullet),
                button("writer-numbered", "Numbered", RibbonIcon::NUMBERED, "Numbered list", None, || Box::new(ToggleNumbered)).toggled(current_kind == BlockKind::Numbered),
            ]),
            RibbonGroup::new("Size", vec![
                button("writer-grow", "A+", RibbonIcon::FONT_UP, "Increase font size", None, || Box::new(IncreaseFontSize)),
                button("writer-shrink", "A−", RibbonIcon::FONT_DOWN, "Decrease font size", None, || Box::new(DecreaseFontSize)),
            ]),
            RibbonGroup::new("Paragraph", vec![
                button("writer-left", "Left", RibbonIcon::ALIGN_LEFT, "Align left", None, || Box::new(AlignLeft)),
                button("writer-center", "Center", RibbonIcon::ALIGN_CENTER, "Align centre", None, || Box::new(AlignCenter)),
                button("writer-right", "Right", RibbonIcon::ALIGN_RIGHT, "Align right", None, || Box::new(AlignRight)),
                button("writer-justify", "Justify", RibbonIcon::ALIGN_JUSTIFY, "Justify", None, || Box::new(AlignJustify)),
            ]),
        ];
        home.push(RibbonGroup::new("Page", vec![
            button("writer-orientation", "Orient", RibbonIcon::PAGE, "Toggle orientation", None, || Box::new(ToggleOrientation)),
            button("writer-pagesize", "Size", RibbonIcon::PAGE, "Cycle page size", None, || Box::new(TogglePageSize)),
        ]));
        let insert = vec![
            RibbonGroup::new("Insert", vec![
                button("writer-paragraph", "Paragraph", RibbonIcon::TEXT_BOX, "Insert paragraph", Some("Enter"), || Box::new(office_core::InsertParagraph)),
                button("writer-tab", "Indent", RibbonIcon::ARROW_RIGHT, "Indent paragraph", Some("Tab"), || Box::new(office_core::InsertTab)),
            ]),
            RibbonGroup::new("Review", vec![
                button("writer-find", "Find", RibbonIcon::FIND, "Find in document", Some("Ctrl F"), || Box::new(office_core::Find)),
            ]),
        ];
        let view = vec![
            RibbonGroup::new("View", vec![
                button("writer-sidebar", "Outline", RibbonIcon::SIDEBAR, "Toggle outline", None, || Box::new(office_core::ToggleSidebar)),
                button("writer-zoomin", "Zoom in", RibbonIcon::ZOOM_IN, "Zoom in", Some("Ctrl +"), || Box::new(office_core::ZoomIn)),
                button("writer-zoomout", "Zoom out", RibbonIcon::ZOOM_OUT, "Zoom out", Some("Ctrl −"), || Box::new(office_core::ZoomOut)),
                button("writer-fit", "Fit", RibbonIcon::FIT_WIDTH, "Reset zoom", None, || Box::new(office_core::ZoomReset)),
            ]),
        ];
        RibbonSpec::new(vec![
            RibbonTab::new("home", "Home", home),
            RibbonTab::new("insert", "Insert", insert),
            RibbonTab::new("view", "View", view),
        ])
    }

    fn page_slices(&self) -> Vec<PageSlice> {
        let (_, page_height) = self.document.page.page_size_pt();
        let content = self.document.page.content_rect_pt();
        let usable_height = content.height.max(page_height * 0.5);
        let usable_width = content.width.max(80.0);
        let mut pages = Vec::new();
        let mut start = 0usize;
        let mut used = 0.0f32;
        for (index, block) in self.document.blocks.iter().enumerate() {
            let size = block.kind.font_size_pt();
            let chars_per_line = ((usable_width - block.indent) / (size * 0.52)).max(8.0);
            let lines = (block.plain_text().chars().count() as f32 / chars_per_line)
                .ceil()
                .max(1.0);
            let height = block.space_before + block.space_after + lines * size * 1.48;
            if used + height > usable_height && index > start {
                pages.push(PageSlice {
                    range: start..index,
                });
                start = index;
                used = 0.0;
            }
            used += height;
        }
        if start < self.document.blocks.len() || pages.is_empty() {
            pages.push(PageSlice {
                range: start..self.document.blocks.len().max(1),
            });
        }
        pages
    }

    fn ordered_selection(&self) -> Option<(Cursor, Cursor)> {
        let selection = self.selection?;
        if selection == self.cursor {
            return None;
        }
        if selection < self.cursor {
            Some((selection, self.cursor))
        } else {
            Some((self.cursor, selection))
        }
    }

    fn block_selection(&self, index: usize, len: usize) -> Option<std::ops::Range<usize>> {
        let (start, end) = self.ordered_selection()?;
        if index < start.block || index > end.block {
            return None;
        }
        let local_start = if index == start.block { start.offset.min(len) } else { 0 };
        let local_end = if index == end.block { end.offset.min(len) } else { len };
        (local_start < local_end).then_some(local_start..local_end)
    }

    fn clamp_cursor(&mut self) {
        if self.document.blocks.is_empty() {
            let id = self.document.alloc_block_id();
            self.document.blocks.push(TextBlock::with_text(id, ""));
        }
        self.cursor.block = self.cursor.block.min(self.document.blocks.len() - 1);
        let len = self.document.blocks[self.cursor.block].len();
        self.cursor.offset = self.cursor.offset.min(len);
    }

    fn begin_snapshot(&self) -> TextDocument {
        self.document.clone()
    }

    fn commit(&mut self, label: &'static str, before: TextDocument) {
        self.document.normalize();
        self.clamp_cursor();
        if self.selection.is_some() {
            self.selection = None;
        }
        let after = self.document.clone();
        self.history.execute(
            &mut self.document,
            Box::new(ReplaceModel::new(label, before, after)),
        );
        self.dirty = true;
    }

    fn insert_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let before = self.begin_snapshot();
        if self.selection.is_some() {
            self.delete_selection_without_snapshot();
        }
        self.clamp_cursor();
        let block_index = self.cursor.block;
        let offset = self.cursor.offset;
        let style = if self.typing_style.is_plain() {
            self.document.blocks[block_index].style_at(offset)
        } else {
            self.typing_style.clone()
        };
        insert_into_runs(&mut self.document.blocks[block_index].runs, offset, text, style);
        self.cursor.offset = offset + text.len();
        self.commit("Typing", before);
    }

    fn insert_newline(&mut self) {
        let before = self.begin_snapshot();
        if self.selection.is_some() {
            self.delete_selection_without_snapshot();
        }
        self.clamp_cursor();
        let index = self.cursor.block;
        let offset = self.cursor.offset;
        let style = self.document.blocks[index].style_at(offset);
        let tail = split_runs(&mut self.document.blocks[index].runs, offset);
        let mut block = TextBlock::new(self.document.alloc_block_id());
        block.kind = match self.document.blocks[index].kind {
            BlockKind::Bullet => BlockKind::Bullet,
            BlockKind::Numbered => BlockKind::Numbered,
            _ => BlockKind::Paragraph,
        };
        block.align = self.document.blocks[index].align;
        block.runs = tail;
        if block.runs.is_empty() {
            block.runs.push(InlineRun::new("", style));
        }
        self.document.blocks.insert(index + 1, block);
        self.cursor = Cursor {
            block: index + 1,
            offset: 0,
        };
        self.commit("New paragraph", before);
    }

    fn delete_selection_without_snapshot(&mut self) {
        let Some((start, end)) = self.ordered_selection() else {
            self.selection = None;
            return;
        };
        self.delete_range(start, end);
        self.selection = None;
        self.cursor = start;
    }

    fn delete_range(&mut self, start: Cursor, end: Cursor) {
        if start.block == end.block {
            let block = &mut self.document.blocks[start.block];
            remove_range(&mut block.runs, start.offset..end.offset);
            self.cursor = start;
            return;
        }
        let start_block = start.block.min(self.document.blocks.len() - 1);
        let end_block = end.block.min(self.document.blocks.len() - 1);
        let end_len = self.document.blocks[end_block].len();
        let tail = split_runs(
            &mut self.document.blocks[end_block].runs,
            end.offset.min(end_len),
        );
        remove_range(&mut self.document.blocks[start_block].runs, start.offset..usize::MAX);
        append_runs(&mut self.document.blocks[start_block].runs, tail);
        self.document
            .blocks
            .drain(start_block + 1..=end_block);
        self.cursor = Cursor {
            block: start_block,
            offset: start.offset,
        };
    }

    fn delete_backspace(&mut self) {
        if self.selection.is_some() {
            let before = self.begin_snapshot();
            self.delete_selection_without_snapshot();
            self.commit("Delete", before);
            return;
        }
        let before = self.begin_snapshot();
        self.clamp_cursor();
        if self.cursor.offset > 0 {
            let block = &self.document.blocks[self.cursor.block];
            let text = block.plain_text();
            let prev = prev_boundary(&text, self.cursor.offset);
            let start = Cursor {
                block: self.cursor.block,
                offset: prev,
            };
            self.delete_range(start, self.cursor);
        } else if self.cursor.block > 0 {
            let previous = self.cursor.block - 1;
            let offset = self.document.blocks[previous].len();
            self.delete_range(
                Cursor {
                    block: previous,
                    offset,
                },
                Cursor {
                    block: self.cursor.block,
                    offset: 0,
                },
            );
        }
        self.commit("Backspace", before);
    }

    fn delete_forward(&mut self) {
        if self.selection.is_some() {
            let before = self.begin_snapshot();
            self.delete_selection_without_snapshot();
            self.commit("Delete", before);
            return;
        }
        let before = self.begin_snapshot();
        self.clamp_cursor();
        let text = self.document.blocks[self.cursor.block].plain_text();
        if self.cursor.offset < text.len() {
            let next = next_boundary(&text, self.cursor.offset);
            self.delete_range(
                self.cursor,
                Cursor {
                    block: self.cursor.block,
                    offset: next,
                },
            );
        } else if self.cursor.block + 1 < self.document.blocks.len() {
            self.delete_range(
                self.cursor,
                Cursor {
                    block: self.cursor.block + 1,
                    offset: 0,
                },
            );
        }
        self.commit("Delete", before);
    }

    fn move_horizontal(&mut self, forward: bool, select: bool) {
        if self.selection.is_some() && !select {
            let (start, end) = self
                .ordered_selection()
                .unwrap_or((self.cursor, self.cursor));
            self.cursor = if forward { end } else { start };
            self.selection = None;
            return;
        }
        let anchor = self.selection;
        let text = self.document.blocks[self.cursor.block].plain_text();
        let offset = if forward {
            if self.cursor.offset >= text.len() {
                if self.cursor.block + 1 < self.document.blocks.len() {
                    self.cursor = Cursor {
                        block: self.cursor.block + 1,
                        offset: 0,
                    };
                    self.set_selection(anchor, select);
                    return;
                }
                text.len()
            } else {
                next_boundary(&text, self.cursor.offset)
            }
        } else if self.cursor.offset == 0 {
            if self.cursor.block > 0 {
                let block = self.cursor.block - 1;
                let offset = self.document.blocks[block].len();
                self.cursor = Cursor { block, offset };
                self.set_selection(anchor, select);
                return;
            }
            0
        } else {
            prev_boundary(&text, self.cursor.offset)
        };
        self.cursor.offset = offset;
        self.set_selection(anchor, select);
    }

    fn set_selection(&mut self, anchor: Option<Cursor>, select: bool) {
        if select {
            self.selection = Some(anchor.unwrap_or(self.cursor));
        } else {
            self.selection = None;
        }
    }

    fn move_vertical(&mut self, down: bool, select: bool) {
        let anchor = self.selection;
        if down {
            if self.cursor.block + 1 < self.document.blocks.len() {
                self.cursor.block += 1;
                let len = self.document.blocks[self.cursor.block].len();
                self.cursor.offset = self.cursor.offset.min(len);
            }
        } else if self.cursor.block > 0 {
            self.cursor.block -= 1;
            let len = self.document.blocks[self.cursor.block].len();
            self.cursor.offset = self.cursor.offset.min(len);
        }
        self.set_selection(anchor, select);
    }

    fn move_word(&mut self, forward: bool, select: bool) {
        let anchor = self.selection;
        let text = self.document.blocks[self.cursor.block].plain_text();
        let mut offset = self.cursor.offset;
        if forward {
            offset = offset.min(text.len());
            while offset < text.len() && !text[offset..].chars().next().is_some_and(char::is_whitespace) {
                offset = next_boundary(&text, offset);
            }
            while offset < text.len() && text[offset..].chars().next().is_some_and(char::is_whitespace) {
                offset = next_boundary(&text, offset);
            }
        } else {
            while offset > 0 && text[..offset].chars().next_back().is_some_and(char::is_whitespace) {
                offset = prev_boundary(&text, offset);
            }
            while offset > 0 && !text[..offset].chars().next_back().is_some_and(char::is_whitespace) {
                offset = prev_boundary(&text, offset);
            }
        }
        self.cursor.offset = offset;
        self.set_selection(anchor, select);
    }

    fn move_line_edge(&mut self, start: bool) {
        let len = self.document.blocks[self.cursor.block].len();
        self.cursor.offset = if start { 0 } else { len };
        self.selection = None;
    }

    fn select_all(&mut self) {
        if let Some(last) = self.document.blocks.len().checked_sub(1) {
            self.selection = Some(Cursor::new());
            self.cursor = Cursor {
                block: last,
                offset: self.document.blocks[last].len(),
            };
        }
    }

    fn selected_blocks(&self) -> std::ops::RangeInclusive<usize> {
        match self.ordered_selection() {
            Some((start, end)) => start.block..=end.block,
            None => self.cursor.block..=self.cursor.block,
        }
    }

    fn apply_style(&mut self, patch: StylePatch) {
        let range = self.selected_blocks();
        let before = self.begin_snapshot();
        for index in range {
            let len = self.document.blocks.get(index).map(TextBlock::len).unwrap_or(0);
            let selection = self.block_selection(index, len);
            if let Some(block) = self.document.blocks.get_mut(index) {
                match selection {
                    Some(selection) => apply_style_to_runs(&mut block.runs, selection, &patch),
                    None => {
                        for run in &mut block.runs {
                            run.style = run.style.merged(&patch);
                        }
                    }
                }
            }
        }
        self.typing_style = self.typing_style.merged(&patch);
        self.commit("Format", before);
    }

    fn toggle_style(&mut self, test: impl Fn(&InlineStyle) -> bool, patch: StylePatch) {
        let block = self
            .document
            .blocks
            .get(self.cursor.block)
            .map(|block| block.style_at(self.cursor.offset))
            .unwrap_or_default();
        if test(&block) {
            let cleared = match patch {
                StylePatch { bold: Some(_), .. } => StylePatch { bold: Some(false), ..Default::default() },
                StylePatch { italic: Some(_), .. } => StylePatch { italic: Some(false), ..Default::default() },
                StylePatch { underline: Some(_), .. } => StylePatch { underline: Some(false), ..Default::default() },
                StylePatch { strikethrough: Some(_), .. } => StylePatch { strikethrough: Some(false), ..Default::default() },
                other => other,
            };
            self.apply_style(cleared);
        } else {
            self.apply_style(patch);
        }
    }

    fn set_block_kind(&mut self, kind: BlockKind) {
        let range = self.selected_blocks();
        let before = self.begin_snapshot();
        for index in range {
            if let Some(block) = self.document.blocks.get_mut(index) {
                block.kind = kind;
            }
        }
        self.commit("Paragraph style", before);
    }

    fn set_alignment(&mut self, align: office_core::TextAlign) {
        let range = self.selected_blocks();
        let before = self.begin_snapshot();
        for index in range {
            if let Some(block) = self.document.blocks.get_mut(index) {
                block.align = align;
            }
        }
        self.commit("Alignment", before);
    }

    fn adjust_font_size(&mut self, delta: f32) {
        let range = self.selected_blocks();
        let before = self.begin_snapshot();
        for index in range {
            if let Some(block) = self.document.blocks.get_mut(index) {
                let base = block.kind.font_size_pt();
                for run in &mut block.runs {
                    let size = run.style.font_size.unwrap_or(base);
                    run.style.font_size = Some((size + delta).clamp(6.0, 72.0));
                }
            }
        }
        self.commit("Font size", before);
    }

    fn clear_formatting(&mut self) {
        let range = self.selected_blocks();
        let before = self.begin_snapshot();
        for index in range {
            if let Some(block) = self.document.blocks.get_mut(index) {
                let text = block.plain_text();
                block.runs = vec![InlineRun::plain(text)];
                block.kind = BlockKind::Paragraph;
                block.align = office_core::TextAlign::Left;
                block.indent = 0.0;
            }
        }
        self.typing_style = InlineStyle::default();
        self.commit("Clear formatting", before);
    }

    fn indent(&mut self) {
        let range = self.selected_blocks();
        let before = self.begin_snapshot();
        for index in range {
            if let Some(block) = self.document.blocks.get_mut(index) {
                block.indent = (block.indent + 24.0).min(288.0);
            }
        }
        self.commit("Indent", before);
    }

    fn undo(&mut self) -> bool {
        let before = self.document.clone();
        if self.history.undo(&mut self.document).is_some() {
            self.selection = None;
            self.clamp_cursor();
            self.dirty = self.document != before || self.dirty;
            true
        } else {
            false
        }
    }

    fn redo(&mut self) -> bool {
        if self.history.redo(&mut self.document).is_some() {
            self.selection = None;
            self.clamp_cursor();
            self.dirty = true;
            true
        } else {
            false
        }
    }

    /// Copy selected text to system clipboard.
    fn copy_selection(&mut self) {
        if let Some((start, end)) = self.ordered_selection() {
            let text = self.extract_text_range(start, end);
            if let Ok(mut clipboard) = arboard::Clipboard::new() {
                let _ = clipboard.set_text(text);
            }
        }
    }

    /// Cut selected text to system clipboard.
    fn cut_selection(&mut self) {
        if let Some((start, end)) = self.ordered_selection() {
            let text = self.extract_text_range(start, end);
            let before = self.begin_snapshot();
            if let Ok(mut clipboard) = arboard::Clipboard::new() {
                let _ = clipboard.set_text(text);
            }
            self.delete_selection_without_snapshot();
            self.commit("Cut", before);
        }
    }

    /// Paste text from system clipboard.
    fn paste_text(&mut self) {
        if let Ok(mut clipboard) = arboard::Clipboard::new() {
            if let Ok(text) = clipboard.get_text() {
                if !text.is_empty() {
                    self.insert_text(&text);
                }
            }
        }
    }

    /// Save document to current file path.
    fn save_document(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.path.clone() {
            let document = self.document.clone();
            cx.background_executor().spawn(async move {
                let bytes = office_io::save_writer(&document, office_core::FileFormat::Docx);
                if let Ok(bytes) = bytes {
                    let _ = std::fs::write(path, bytes);
                }
            }).detach();
            self.dirty = false;
        }
    }

    /// Export document as PDF.
    fn export_pdf(&mut self, cx: &mut Context<Self>) {
        // In a real app, this would open a file dialog
        // For now, export to same path with .pdf extension
        if let Some(path) = self.path.clone() {
            let pdf_path = path.with_extension("pdf");
            let document = self.document.clone();
            cx.background_executor().spawn(async move {
                let bytes = office_io::save_writer(&document, office_core::FileFormat::Pdf);
                if let Ok(bytes) = bytes {
                    let _ = std::fs::write(pdf_path, bytes);
                }
            }).detach();
        }
    }

    /// Insert a new paragraph at cursor position.
    fn insert_paragraph(&mut self) {
        self.insert_newline();
    }

    /// Insert a tab character at cursor position.
    fn insert_tab(&mut self) {
        self.insert_text("\t");
    }

    /// Find text in document (placeholder - would open a find dialog).
    fn find_text(&mut self, _cx: &mut Context<Self>) {
        // TODO: Implement find dialog
    }

    /// Extract text between two cursors.
    fn extract_text_range(&self, start: Cursor, end: Cursor) -> String {
        if start.block == end.block {
            let block = &self.document.blocks[start.block];
            return block.plain_text().get(start.offset..end.offset).unwrap_or_default().to_string();
        }
        let mut text = String::new();
        for block_idx in start.block..=end.block {
            let block = &self.document.blocks[block_idx];
            let block_text = block.plain_text();
            let start_off = if block_idx == start.block { start.offset } else { 0 };
            let end_off = if block_idx == end.block { end.offset } else { block_text.len() };
            if start_off < block_text.len() && end_off <= block_text.len() && start_off < end_off {
                text.push_str(&block_text[start_off..end_off]);
            }
            if block_idx != end.block {
                text.push('\n');
            }
        }
        text
    }

    fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        let select = modifiers.shift;
        let command = modifiers.secondary();

        if command {
            match key {
                "z" => {
                    if modifiers.shift {
                        self.redo();
                    } else {
                        self.undo();
                    }
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "y" => {
                    self.redo();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "a" => {
                    self.select_all();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "b" | "i" | "u" => {
                    cx.stop_propagation();
                    return;
                }
                "left" => {
                    self.move_word(false, select);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "right" => {
                    self.move_word(true, select);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                _ => return,
            }
        }

        if modifiers.alt {
            return;
        }

        match key {
            "backspace" => self.delete_backspace(),
            "delete" => self.delete_forward(),
            "enter" => self.insert_newline(),
            "tab" => self.indent(),
            "left" => self.move_horizontal(false, select),
            "right" => self.move_horizontal(true, select),
            "up" => self.move_vertical(false, select),
            "down" => self.move_vertical(true, select),
            "home" => self.move_line_edge(true),
            "end" => self.move_line_edge(false),
            "escape" => {
                self.selection = None;
                self.typing_style = InlineStyle::default();
            }
            "space" => self.insert_text(" "),
            _ => {
                let text = event
                    .keystroke
                    .key_char
                    .clone()
                    .filter(|text| !text.is_empty())
                    .unwrap_or_else(|| {
                        if key.chars().count() == 1 {
                            key.to_string()
                        } else {
                            String::new()
                        }
                    });
                if text.is_empty() {
                    return;
                }
                self.insert_text(&text);
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn page_view(
        &self,
        slice: &PageSlice,
        page_number: usize,
        theme: &office_core::Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let (page_width, page_height) = self.document.page.page_size_pt();
        let content = self.document.page.content_rect_pt();
        let zoom = self.zoom;
        let focused = self.focus.is_focused(window);
        let mut page = div().relative().flex_shrink_0();
        page = page
            .w(px(page_width * zoom))
            .h(px(page_height * zoom))
            .bg(theme.paper())
            .border_1()
            .border_color(theme.border_subtle)
            .shadow_lg();

        let mut body = div()
            .absolute()
            .left(px(content.x * zoom))
            .top(px(content.y * zoom))
            .w(px(content.width * zoom))
            .flex()
            .flex_col();

        let mut numbered = 0usize;
        for index in slice.range.clone() {
            let Some(block) = self.document.blocks.get(index) else {
                continue;
            };
            if block.kind == BlockKind::Numbered {
                numbered += 1;
            } else if block.kind != BlockKind::Numbered {
                numbered = 0;
            }
            let size = block
                .runs
                .iter()
                .find_map(|run| run.style.font_size)
                .unwrap_or_else(|| block.kind.font_size_pt());
            let block_width = (content.width - block.indent).max(40.0) * zoom;
            let text = block.plain_text();
            let mut highlights: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
            let selection = self.block_selection(index, text.len());
            let mut offset = 0usize;
            for run in &block.runs {
                let start = offset;
                let end = start + run.text.len();
                offset = end;
                if start == end {
                    continue;
                }
                let color = run
                    .style
                    .color
                    .map(|color| color.to_hsla())
                    .unwrap_or(theme.paper_text());
                let mut ranges = vec![(start, end)];
                if let Some(selection) = &selection {
                    let mut split = Vec::new();
                    for (a, b) in ranges {
                        if b <= selection.start || a >= selection.end {
                            split.push((a, b));
                        } else {
                            if a < selection.start {
                                split.push((a, selection.start));
                            }
                            split.push((
                                a.max(selection.start),
                                b.min(selection.end),
                            ));
                            if b > selection.end {
                                split.push((selection.end, b));
                            }
                        }
                    }
                    ranges = split;
                }
                for (a, b) in ranges {
                    let selected = selection
                        .as_ref()
                        .map(|selection| a >= selection.start && b <= selection.end)
                        .unwrap_or(false);
                    highlights.push((
                        a..b,
                        HighlightStyle {
                            color: Some(color),
                            font_weight: run.style.bold.then_some(FontWeight::BOLD),
                            font_style: run.style.italic.then_some(FontStyle::Italic),
                            background_color: if selected {
                                Some(theme.selection_fill)
                            } else {
                                run.style.highlight.map(|color| color.to_hsla())
                            },
                            underline: run.style.underline.then_some(gpui::UnderlineStyle {
                                color: Some(color),
                                thickness: px(1.0),
                                wavy: false,
                            }),
                            strikethrough: run.style.strikethrough.then_some(
                                gpui::StrikethroughStyle {
                                    color: Some(color),
                                    thickness: px(1.0),
                                },
                            ),
                            fade_out: None,
                        },
                    ));
                }
            }

            let cursor_here = self.cursor.block == index;
            let caret_x = if cursor_here && focused {
                approximate_cursor_x(&text, self.cursor.offset, size)
            } else {
                0.0
            };
            let line_height = size * 1.5;
            let caret_line = approximate_line(&text, self.cursor.offset, content.width - block.indent, size);
            let bullet = match block.kind {
                BlockKind::Bullet => Some("•".to_string()),
                BlockKind::Numbered => Some(format!("{numbered}.")),
                _ => None,
            };
            let align = match block.align {
                office_core::TextAlign::Center => gpui::TextAlign::Center,
                office_core::TextAlign::Right => gpui::TextAlign::Right,
                _ => gpui::TextAlign::Left,
            };
            let is_heading = block.kind.is_heading();
            let mut text_element = StyledText::new(SharedString::from(text.clone()))
                .with_highlights(highlights);
            let _ = &mut text_element;
            let mut line = div()
                .relative()
                .w_full()
                .min_h(px(line_height * zoom))
                .text_size(px(size * zoom))
                .line_height(px(line_height * zoom))
                .text_color(theme.paper_text())
                .when(is_heading, |style| style.font_weight(FontWeight::BOLD))
                .child(
                    div()
                        .w_full()
                        .text_align(align)
                        .child(text_element),
                );
            if let Some(marker) = bullet {
                line = div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .w_full()
                    .child(
                        div()
                            .w(px(22.0 * zoom))
                            .text_size(px(size * zoom))
                            .line_height(px(line_height * zoom))
                            .text_color(theme.text_muted)
                            .child(marker),
                    )
                    .child(line);
            }
            if cursor_here && focused {
                line = line.child(
                    div()
                        .absolute()
                        .left(px(caret_x * zoom))
                        .top(px(caret_line * line_height * zoom))
                        .w(px(1.5))
                        .h(px(line_height * zoom * 0.86))
                        .bg(theme.accent_writer),
                );
            }
            let block_id = block.id;
            let block_index = index;
            let handle = self.focus.clone();
            body = body.child(
                div()
                    .id(("writer-block", block_id))
                    .pl(px(block.indent * zoom))
                    .pt(px(block.space_before * zoom))
                    .pb(px(block.space_after * zoom))
                    .cursor_text()
                    .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                        window.focus(&handle);
                        let _ = event;
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        if event.click_count() >= 3 {
                            this.selection = Some(Cursor::new());
                            this.cursor = Cursor {
                                block: block_index,
                                offset: this.document.blocks.get(block_index).map(TextBlock::len).unwrap_or(0),
                            };
                        } else {
                            this.selection = None;
                            this.cursor = Cursor {
                                block: block_index,
                                offset: this
                                    .document
                                    .blocks
                                    .get(block_index)
                                    .map(TextBlock::len)
                                    .unwrap_or(0),
                            };
                        }
                        window.focus(&this.focus);
                        this.dirty = this.dirty;
                        cx.notify();
                    }))
                    .child(line),
            );
        }

        page.child(body).child(
            div()
                .absolute()
                .bottom(px(10.0 * zoom))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .text_size(px(9.0 * zoom))
                .text_color(theme.text_muted)
                .child(format!("{}", page_number + 1)),
        )
    }

    fn render_sidebar(&self, theme: &office_core::Theme, cx: &mut Context<Self>) -> Div {
        let outline = self.document.outline();
        let mut list = div().flex().flex_col().gap_1().p_3();
        if outline.is_empty() {
            list = list.child(
                div()
                    .text_size(px(11.0))
                    .text_color(theme.text_muted)
                    .child("Add headings with the Styles group to build an outline."),
            );
        }
        for (index, kind, text) in outline.iter().take(40) {
            let indent = match kind {
                BlockKind::Heading1 => 0.0,
                BlockKind::Heading2 => 12.0,
                _ => 24.0,
            };
            let block = *index;
            list = list.child(
                div()
                    .id(("writer-outline", block))
                    .pl(px(indent))
                    .py_1()
                    .text_size(px(11.5))
                    .text_color(theme.text_secondary)
                    .cursor_pointer()
                    .hover(|style| style.text_color(theme.text_primary))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.cursor = Cursor {
                            block: block.min(this.document.blocks.len().saturating_sub(1)),
                            offset: 0,
                        };
                        this.selection = None;
                        cx.notify();
                    }))
                    .child(text.chars().take(42).collect::<String>()),
            );
        }
        div()
            .w(px(office_core::metrics::SIDEBAR_DEFAULT_WIDTH))
            .h_full()
            .flex_shrink_0()
            .bg(theme.bg_surface)
            .border_r_1()
            .border_color(theme.border_subtle)
            .child(
                div()
                    .px_3()
                    .pt_3()
                    .pb_2()
                    .text_size(px(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text_muted)
                    .child("DOCUMENT OUTLINE"),
            )
            .child(list)
    }
}

fn button(
    id: &'static str,
    label: &'static str,
    icon: RibbonIcon,
    tooltip: &'static str,
    shortcut: Option<&'static str>,
    action: fn() -> Box<dyn gpui::Action>,
) -> RibbonButton {
    RibbonButton::new(id, label, icon, tooltip, shortcut, action)
}

fn next_boundary(text: &str, offset: usize) -> usize {
    let mut next = offset.saturating_add(1).min(text.len());
    while next < text.len() && !text.is_char_boundary(next) {
        next += 1;
    }
    next
}

fn prev_boundary(text: &str, offset: usize) -> usize {
    if offset == 0 {
        return 0;
    }
    let mut prev = offset.saturating_sub(1);
    while prev > 0 && !text.is_char_boundary(prev) {
        prev -= 1;
    }
    prev
}

fn insert_into_runs(runs: &mut Vec<InlineRun>, offset: usize, text: &str, style: InlineStyle) {
    let mut cursor = 0usize;
    for index in 0..runs.len() {
        let len = runs[index].text.len();
        if offset <= cursor + len {
            let local = offset.saturating_sub(cursor).min(len);
            let run_style = runs[index].style.clone();
            if local == 0 {
                runs.insert(index, InlineRun::new(text, style));
            } else if local == len {
                runs.insert(index + 1, InlineRun::new(text, style));
            } else {
                let tail = runs[index].text.split_off(local);
                runs.insert(index + 1, InlineRun::new(text, style));
                runs.insert(index + 2, InlineRun::new(tail, run_style));
            }
            normalize_runs(runs);
            if runs.is_empty() {
                runs.push(InlineRun::new("", InlineStyle::default()));
            }
            return;
        }
        cursor += len;
    }
    runs.push(InlineRun::new(text, style));
    normalize_runs(runs);
}

fn split_runs(runs: &mut Vec<InlineRun>, offset: usize) -> Vec<InlineRun> {
    let mut cursor = 0usize;
    for index in 0..runs.len() {
        let len = runs[index].text.len();
        let end = cursor + len;
        if offset <= end {
            let local = offset.saturating_sub(cursor).min(len);
            let style = runs[index].style.clone();
            let tail_text = if local < len {
                runs[index].text.split_off(local)
            } else {
                String::new()
            };
            let mut tail = Vec::new();
            if !tail_text.is_empty() {
                tail.push(InlineRun::new(tail_text, style.clone()));
            }
            for run in runs.drain(index + 1..) {
                tail.push(run);
            }
            let _ = style;
            return tail;
        }
        cursor = end;
    }
    Vec::new()
}

fn remove_range(runs: &mut Vec<InlineRun>, range: std::ops::Range<usize>) {
    let end = range.end.min(runs_len(runs));
    let start = range.start.min(end);
    let mut cursor = 0usize;
    let mut index = 0usize;
    while index < runs.len() {
        let len = runs[index].text.len();
        let run_start = cursor;
        let run_end = cursor + len;
        cursor = run_end;
        if run_end <= start || run_start >= end {
            index += 1;
            continue;
        }
        let local_start = start.saturating_sub(run_start).min(len);
        let local_end = end.saturating_sub(run_start).min(len);
        if local_start == 0 && local_end >= len {
            runs.remove(index);
            continue;
        }
        let tail = if local_end < len {
            Some(runs[index].text.split_off(local_end))
        } else {
            None
        };
        if local_start < runs[index].text.len() {
            runs[index].text.truncate(local_start);
        }
        if let Some(tail) = tail {
            let style = runs[index].style.clone();
            runs.insert(index + 1, InlineRun::new(tail, style));
            index += 1;
        }
        index += 1;
    }
    normalize_runs(runs);
    if runs.is_empty() {
        runs.push(InlineRun::new("", InlineStyle::default()));
    }
}

fn append_runs(target: &mut Vec<InlineRun>, mut source: Vec<InlineRun>) {
    if source.is_empty() {
        return;
    }
    if target.is_empty() {
        *target = source;
    } else {
        target.append(&mut source);
    }
    normalize_runs(target);
    if target.is_empty() {
        target.push(InlineRun::new("", InlineStyle::default()));
    }
}

fn approximate_cursor_x(text: &str, offset: usize, size: f32) -> f32 {
    text.get(..offset)
        .unwrap_or_default()
        .chars()
        .map(|ch| match ch {
            ' ' => 0.28,
            'i' | 'l' | '.' | ',' | ':' | ';' | '\'' => 0.26,
            'm' | 'w' | 'M' | 'W' => 0.82,
            _ => 0.52,
        })
        .sum::<f32>()
        * size
}

fn approximate_line(text: &str, offset: usize, width: f32, size: f32) -> f32 {
    let usable = (width / (size * 0.52)).max(8.0);
    let before = text.get(..offset).unwrap_or_default().chars().count();
    (before as f32 / usable).floor()
}

impl Focusable for WriterEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EditorView for WriterEditor {
    fn kind(&self) -> DocKind {
        DocKind::Writer
    }

    fn title(&self) -> String {
        self.path
            .as_ref()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str())
            .map(str::to_string)
            .unwrap_or_else(|| self.document.title.clone())
    }

    fn is_dirty(&self) -> bool {
        self.dirty
    }

    fn mark_clean(&mut self) {
        self.dirty = false;
    }

    fn file_path(&self) -> Option<PathBuf> {
        self.path.clone()
    }

    fn set_file_path(&mut self, path: Option<PathBuf>) {
        self.path = path;
        self.dirty = false;
    }

    fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    fn undo(&mut self) -> bool {
        WriterEditor::undo(self)
    }

    fn redo(&mut self) -> bool {
        WriterEditor::redo(self)
    }

    fn stats(&self) -> EditorStats {
        let pages = self.page_slices().len();
        let words = self.document.word_count();
        let saved = self
            .path
            .as_ref()
            .map(|path| format!("Saved to {}", path.display()))
            .unwrap_or_else(|| "Not saved yet".to_string());
        EditorStats::new(
            format!("Page 1 of {pages} · {words} words"),
            saved,
            self.zoom,
        )
    }

    fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    fn selection_summary(&self) -> String {
        if self.selection.is_some() {
            "Selection active".to_string()
        } else {
            let block = self.cursor.block + 1;
            let line = self.cursor.offset;
            format!("Block {block} · byte {line}")
        }
    }
}

impl Render for WriterEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = office_ui::active_theme(cx);
        let page_count = self.page_slices().len();
        let slices = self.page_slices();
        let mut pages = div().flex().flex_col().items_center().gap(px(PAGE_GAP)).py(px(28.0));
        for (index, slice) in slices.iter().enumerate() {
            pages = pages.child(self.page_view(slice, index, &theme, window, cx));
        }
        let sidebar = if self.sidebar {
            Some(self.render_sidebar(&theme, cx))
        } else {
            None
        };
        div()
            .id("writer-editor")
            .size_full()
            .flex()
            .bg(theme.bg_canvas_backdrop)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(|this, _: &Bold, _, cx| {
                this.toggle_style(|style| style.bold, StylePatch { bold: Some(true), ..Default::default() });
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Italic, _, cx| {
                this.toggle_style(|style| style.italic, StylePatch { italic: Some(true), ..Default::default() });
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Underline, _, cx| {
                this.toggle_style(|style| style.underline, StylePatch { underline: Some(true), ..Default::default() });
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &core_actions::Strikethrough, _, cx| {
                this.toggle_style(|style| style.strikethrough, StylePatch { strikethrough: Some(true), ..Default::default() });
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleHighlight, _, cx| {
                let patch = StylePatch { highlight: Some(DocColor::from_hex("#FFE58A").unwrap_or(DocColor::rgb(255, 229, 138))), ..Default::default() };
                this.apply_style(patch);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ClearFormatting, _, cx| {
                this.clear_formatting();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &AlignLeft, _, cx| {
                this.set_alignment(office_core::TextAlign::Left);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &AlignCenter, _, cx| {
                this.set_alignment(office_core::TextAlign::Center);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &AlignRight, _, cx| {
                this.set_alignment(office_core::TextAlign::Right);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &AlignJustify, _, cx| {
                this.set_alignment(office_core::TextAlign::Justify);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Heading1, _, cx| {
                this.set_block_kind(BlockKind::Heading1);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Heading2, _, cx| {
                this.set_block_kind(BlockKind::Heading2);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Heading3, _, cx| {
                this.set_block_kind(BlockKind::Heading3);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &BodyText, _, cx| {
                this.set_block_kind(BlockKind::Paragraph);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleBullets, _, cx| {
                let current = this.document.blocks.get(this.cursor.block).map(|b| b.kind).unwrap_or_default();
                this.set_block_kind(if current == BlockKind::Bullet { BlockKind::Paragraph } else { BlockKind::Bullet });
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleNumbered, _, cx| {
                let current = this.document.blocks.get(this.cursor.block).map(|b| b.kind).unwrap_or_default();
                this.set_block_kind(if current == BlockKind::Numbered { BlockKind::Paragraph } else { BlockKind::Numbered });
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &IncreaseFontSize, _, cx| {
                this.adjust_font_size(2.0);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &DecreaseFontSize, _, cx| {
                this.adjust_font_size(-2.0);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleOrientation, _, cx| {
                let before = this.begin_snapshot();
                this.document.page.toggle_orientation();
                this.commit("Page orientation", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &TogglePageSize, _, cx| {
                let before = this.begin_snapshot();
                this.document.page.cycle_size();
                this.commit("Page size", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.sidebar = !this.sidebar;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &core_actions::ZoomIn, _, cx| {
                this.zoom = (this.zoom + 0.1).min(3.0);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &core_actions::ZoomOut, _, cx| {
                this.zoom = (this.zoom - 0.1).max(0.35);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &core_actions::ZoomReset, _, cx| {
                this.zoom = 1.0;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &core_actions::Undo, _, cx| {
                this.undo();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &core_actions::Redo, _, cx| {
                this.redo();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &core_actions::Save, _, cx| {
                this.save_document(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &core_actions::ExportPdf, _, cx| {
                this.export_pdf(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &core_actions::Cut, _, cx| {
                this.cut_selection();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &core_actions::Copy, _, cx| {
                this.copy_selection();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &core_actions::Paste, _, cx| {
                this.paste_text();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &core_actions::InsertParagraph, _, cx| {
                this.insert_paragraph();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &core_actions::InsertTab, _, cx| {
                this.insert_tab();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &core_actions::Find, _, cx| {
                this.find_text(cx);
                cx.notify();
            }))
            .when_some(sidebar, |style, sidebar| style.child(sidebar))
            .child(
                div()
                    .id("writer-scroll")
                    .flex_1()
                    .h_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, _| {
                        window.focus(&this.focus);
                    }))
                    .child(pages),
            )
            .child(
                div()
                    .id("writer-meta")
                    .absolute()
                    .right(px(16.0))
                    .bottom(px(16.0))
                    .text_size(px(9.0))
                    .text_color(theme.text_muted)
                    .child(format!("{page_count} pages · {:.0}%", self.zoom * 100.0)),
            )
    }
}

/// Save through `office-io` on a background executor. The caller owns the
/// notification and dirty flag, keeping this function side-effect free.
pub fn serialize(
    document: &TextDocument,
    format: FileFormat,
) -> Result<Vec<u8>, IoError> {
    office_io::save_writer(document, format)
}

/// Human-readable writing statistics for the home launcher.
pub fn word_count(document: &TextDocument) -> usize {
    document.word_count()
}

/// A lightweight debounce token used by the workspace autosave loop.
pub fn autosave_delay() -> Duration {
    Duration::from_secs(90)
}
