//! Calc: sparse, canvas-rendered spreadsheets with a real formula engine.
//!
//! The grid is painted as a single GPUI canvas rather than one element per
//! cell. Only cells inside the viewport are shaped, so workbooks with deep
//! or wide used ranges stay responsive.

mod formula;

use std::cell::Cell as StdCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, BorderStyle, Bounds, ClipboardItem, Context, Corners, Edges, FocusHandle, Focusable,
    FontWeight, Hsla, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    Render, ScrollDelta, ScrollWheelEvent, SharedString, Styled, Task, TextRun, Window, canvas,
    div, point, prelude::*, px, quad, size,
};
use office_core::{
    AlignCenter, AlignLeft, AlignRight, AutoSum, Bold, CellCoord, CellStyle, CellValue,
    CommitCell, Copy, Cut, DEFAULT_COL_WIDTH, DEFAULT_ROW_HEIGHT, DeleteColumn, DeleteRow,
    DeleteSelection, DocKind, EditorStats, EditorView, EditCell, Escape, FileFormat, CancelCell,
    FormatCurrency, FormatNumber, FormatPercent, HEADER_HEIGHT, HEADER_WIDTH, InsertColumn,
    InsertRow, Italic, MAX_COLS, MAX_ROWS, NumberFormat, Paste, Recalculate, RibbonButton,
    RibbonGroup, RibbonIcon, RibbonSpec, RibbonTab, SelectAll, SortAscending, SortDescending,
    TextAlign, ToggleGridlines, ToggleSidebar, Underline, Undo, Redo, Workbook,
    ZoomIn, ZoomOut, ZoomReset, cell_ref, column_label, format_general,
    actions as core_actions,
};
use office_core::history::ReplaceModel;
use office_io::IoError;

#[derive(Clone, Debug)]
struct CellEdit {
    coord: CellCoord,
    original: String,
    buffer: String,
    caret: usize,
    before: Workbook,
}

#[derive(Clone, Debug, Default)]
struct Viewport {
    origin: Rc<StdCell<(f32, f32)>>,
    size: Rc<StdCell<(f32, f32)>>,
}

impl Viewport {
    fn local(&self, position: gpui::Point<gpui::Pixels>) -> (f32, f32) {
        let (ox, oy) = self.origin.get();
        (f32::from(position.x) - ox, f32::from(position.y) - oy)
    }
}

struct PaintRect {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

struct PaintCell {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    text: String,
    color: Hsla,
    fill: Option<Hsla>,
    align: TextAlign,
    bold: bool,
    italic: bool,
    underline: bool,
}

struct PaintHeader {
    index: u32,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    label: String,
    active: bool,
}

struct PaintEdit {
    rect: PaintRect,
    text: String,
    caret_x: f32,
}

struct GridSnapshot {
    theme: office_core::Theme,
    cells: Vec<PaintCell>,
    columns: Vec<PaintHeader>,
    rows: Vec<PaintHeader>,
    gridlines: bool,
    selection: Option<PaintRect>,
    active: Option<PaintRect>,
    edit: Option<PaintEdit>,
    content_left: f32,
    content_top: f32,
    content_width: f32,
    content_height: f32,
    scale: f32,
}

pub struct CalcEditor {
    workbook: Workbook,
    history: office_core::CommandHistory<Workbook>,
    focus: FocusHandle,
    path: Option<PathBuf>,
    dirty: bool,
    anchor: CellCoord,
    cursor: CellCoord,
    edit: Option<CellEdit>,
    zoom: f32,
    sidebar: bool,
    scroll_x: f32,
    scroll_y: f32,
    viewport: Viewport,
    drag_select: bool,
    last_saved_label: String,
    _autosave: Option<Task<()>>,
}

impl CalcEditor {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self::from_workbook(Workbook::blank(), None, cx)
    }

    pub fn from_workbook(
        mut workbook: Workbook,
        path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Self {
        if workbook.sheets.is_empty() {
            workbook.sheets.push(office_core::Sheet::new("Sheet1"));
        }
        workbook.active_sheet = workbook.active_sheet.min(workbook.sheets.len() - 1);
        formula::recalculate(&mut workbook);
        Self {
            workbook,
            history: office_core::CommandHistory::new(200),
            focus: cx.focus_handle(),
            path,
            dirty: false,
            anchor: (0, 0),
            cursor: (0, 0),
            edit: None,
            zoom: 1.0,
            sidebar: true,
            scroll_x: 0.0,
            scroll_y: 0.0,
            viewport: Viewport::default(),
            drag_select: false,
            last_saved_label: "Not saved yet".into(),
            _autosave: None,
        }
    }

    pub fn workbook(&self) -> &Workbook {
        &self.workbook
    }

    pub fn set_workbook(&mut self, mut workbook: Workbook) {
        if workbook.sheets.is_empty() {
            workbook.sheets.push(office_core::Sheet::new("Sheet1"));
        }
        workbook.active_sheet = workbook.active_sheet.min(workbook.sheets.len() - 1);
        formula::recalculate(&mut workbook);
        self.workbook = workbook;
        self.history.clear();
        self.dirty = false;
        self.anchor = (0, 0);
        self.cursor = (0, 0);
        self.edit = None;
        self.scroll_x = 0.0;
        self.scroll_y = 0.0;
    }

    fn sheet(&self) -> &office_core::Sheet {
        self.workbook.active()
    }

    fn sheet_name(&self) -> String {
        self.sheet().name.clone()
    }

    fn sheet_index(&self) -> usize {
        self.workbook
            .active_sheet
            .min(self.workbook.sheets.len().saturating_sub(1))
    }

    fn active_sheet_mut(&mut self) -> Option<&mut office_core::Sheet> {
        let index = self
            .workbook
            .active_sheet
            .min(self.workbook.sheets.len().saturating_sub(1));
        self.workbook.sheets.get_mut(index)
    }

    fn set_cell(&mut self, coord: CellCoord, input: String) {
        if coord.0 >= MAX_COLS || coord.1 >= MAX_ROWS {
            return;
        }
        if let Some(sheet) = self.active_sheet_mut() {
            sheet.set_input(coord, input);
        }
    }

    fn commit(&mut self, label: &'static str, before: Workbook) {
        formula::recalculate(&mut self.workbook);
        self.clamp_selection();
        let after = self.workbook.clone();
        if before == after {
            return;
        }
        self.history
            .push_applied(Box::new(ReplaceModel::new(label, before, after)));
        self.dirty = true;
    }

    fn clamp_selection(&mut self) {
        let max_col = MAX_COLS.saturating_sub(1);
        let max_row = MAX_ROWS.saturating_sub(1);
        self.cursor.0 = self.cursor.0.min(max_col);
        self.cursor.1 = self.cursor.1.min(max_row);
        self.anchor.0 = self.anchor.0.min(max_col);
        self.anchor.1 = self.anchor.1.min(max_row);
    }

    fn selection_bounds(&self) -> (CellCoord, CellCoord) {
        (
            (self.anchor.0.min(self.cursor.0), self.anchor.1.min(self.cursor.1)),
            (self.anchor.0.max(self.cursor.0), self.anchor.1.max(self.cursor.1)),
        )
    }

    fn selected_cell(&self) -> Option<&office_core::Cell> {
        self.sheet().cell(self.cursor)
    }

    fn selected_style(&self) -> CellStyle {
        self.selected_cell()
            .map(|cell| cell.style.clone())
            .unwrap_or_default()
    }

    fn set_cursor(&mut self, coord: CellCoord, extend: bool) {
        self.commit_edit();
        let coord = (coord.0.min(MAX_COLS - 1), coord.1.min(MAX_ROWS - 1));
        self.cursor = coord;
        if !extend {
            self.anchor = coord;
        }
        self.ensure_visible(coord);
    }

    fn ensure_visible(&mut self, coord: CellCoord) {
        let (view_w, view_h) = self.viewport.size.get();
        let view_w = (view_w - HEADER_WIDTH).max(160.0);
        let view_h = (view_h - HEADER_HEIGHT).max(120.0);
        let sheet = self.sheet();
        let left = column_offset(sheet, coord.0, self.zoom);
        let top = row_offset(sheet, coord.1, self.zoom);
        let width = sheet.column_width(coord.0) * self.zoom;
        let height = sheet.row_height(coord.1) * self.zoom;
        if left < self.scroll_x {
            self.scroll_x = left;
        } else if left + width > self.scroll_x + view_w {
            self.scroll_x = left + width - view_w;
        }
        if top < self.scroll_y {
            self.scroll_y = top;
        } else if top + height > self.scroll_y + view_h {
            self.scroll_y = top + height - view_h;
        }
        self.scroll_x = self.scroll_x.max(0.0);
        self.scroll_y = self.scroll_y.max(0.0);
    }

    fn begin_edit(&mut self, existing: bool) {
        if self.edit.is_some() {
            return;
        }
        let original = self
            .sheet()
            .cell(self.cursor)
            .map(|cell| cell.input.clone())
            .unwrap_or_default();
        let buffer = if existing { original.clone() } else { String::new() };
        self.edit = Some(CellEdit {
            coord: self.cursor,
            original,
            caret: buffer.len(),
            buffer,
            before: self.workbook.clone(),
        });
    }

    fn cancel_edit(&mut self) -> bool {
        self.edit.take().is_some()
    }

    fn commit_edit(&mut self) -> bool {
        let Some(edit) = self.edit.take() else {
            return false;
        };
        if edit.buffer == edit.original {
            return false;
        }
        let input = edit.buffer;
        self.set_cell(edit.coord, input);
        self.commit("Edit cell", edit.before);
        true
    }

    fn edit_insert(&mut self, text: &str) {
        let Some(edit) = self.edit.as_mut() else {
            return;
        };
        let caret = edit.caret.min(edit.buffer.len());
        let mut buffer = String::with_capacity(edit.buffer.len() + text.len());
        buffer.push_str(edit.buffer.get(..caret).unwrap_or_default());
        buffer.push_str(text);
        buffer.push_str(edit.buffer.get(caret..).unwrap_or_default());
        edit.buffer = buffer;
        edit.caret = (caret + text.len()).min(edit.buffer.len());
    }

    fn edit_backspace(&mut self) {
        let Some(edit) = self.edit.as_mut() else {
            return;
        };
        if edit.caret == 0 {
            return;
        }
        let remove = prev_boundary(&edit.buffer, edit.caret);
        edit.buffer.replace_range(remove..edit.caret, "");
        edit.caret = remove;
    }

    fn edit_delete(&mut self) {
        let Some(edit) = self.edit.as_mut() else {
            return;
        };
        if edit.caret >= edit.buffer.len() {
            return;
        }
        let next = next_boundary(&edit.buffer, edit.caret);
        edit.buffer.replace_range(edit.caret..next, "");
    }

    fn move_caret(&mut self, forward: bool) {
        let Some(edit) = self.edit.as_mut() else {
            return;
        };
        edit.caret = if forward {
            next_boundary(&edit.buffer, edit.caret)
        } else {
            prev_boundary(&edit.buffer, edit.caret)
        };
    }

    fn caret_edge(&mut self, start: bool) {
        let Some(edit) = self.edit.as_mut() else {
            return;
        };
        edit.caret = if start { 0 } else { edit.buffer.len() };
    }

    fn move_relative(&mut self, dx: i32, dy: i32, extend: bool) {
        let col = self.cursor.0 as i64 + dx as i64;
        let row = self.cursor.1 as i64 + dy as i64;
        let coord = (
            col.clamp(0, MAX_COLS as i64 - 1) as u32,
            row.clamp(0, MAX_ROWS as i64 - 1) as u32,
        );
        self.set_cursor(coord, extend);
    }

    fn clear_selection(&mut self) -> bool {
        let (start, end) = self.selection_bounds();
        let before = self.workbook.clone();
        if let Some(sheet) = self.active_sheet_mut() {
            for col in start.0..=end.0 {
                for row in start.1..=end.1 {
                    sheet.clear((col, row));
                }
            }
        }
        self.commit("Clear cells", before);
        true
    }

    fn apply_style(&mut self, apply: impl Fn(&mut CellStyle)) {
        let (start, end) = self.selection_bounds();
        let before = self.workbook.clone();
        let sheet_index = self.sheet_index();
        if let Some(sheet) = self.workbook.sheets.get_mut(sheet_index) {
            for col in start.0..=end.0 {
                for row in start.1..=end.1 {
                    let coord = (col, row);
                    let cell = sheet.cells.entry(coord).or_default();
                    apply(&mut cell.style);
                }
            }
        }
        self.commit("Cell formatting", before);
    }

    fn set_number_format(&mut self, format: NumberFormat) {
        self.apply_style(|style| style.number_format = format);
    }

    fn toggle_bold(&mut self) {
        let next = !self.selected_style().bold;
        self.apply_style(|style| style.bold = next);
    }

    fn toggle_italic(&mut self) {
        let next = !self.selected_style().italic;
        self.apply_style(|style| style.italic = next);
    }

    fn toggle_underline(&mut self) {
        let next = !self.selected_style().underline;
        self.apply_style(|style| style.underline = next);
    }

    fn set_align(&mut self, align: TextAlign) {
        self.apply_style(|style| style.align = align);
    }

    fn insert_row(&mut self) {
        let at = self.cursor.1.min(MAX_ROWS.saturating_sub(1));
        let before = self.workbook.clone();
        if let Some(sheet) = self.active_sheet_mut() {
            sheet.insert_row(at);
        }
        self.commit("Insert row", before);
    }

    fn insert_column(&mut self) {
        let at = self.cursor.0.min(MAX_COLS.saturating_sub(1));
        let before = self.workbook.clone();
        if let Some(sheet) = self.active_sheet_mut() {
            sheet.insert_col(at);
        }
        self.commit("Insert column", before);
    }

    fn delete_row(&mut self) {
        let at = self.cursor.1;
        let before = self.workbook.clone();
        if let Some(sheet) = self.active_sheet_mut() {
            sheet.delete_row(at);
        }
        self.commit("Delete row", before);
    }

    fn delete_column(&mut self) {
        let at = self.cursor.0;
        let before = self.workbook.clone();
        if let Some(sheet) = self.active_sheet_mut() {
            sheet.delete_col(at);
        }
        self.commit("Delete column", before);
    }

    fn sort_selection(&mut self, ascending: bool) {
        let (start, end) = self.selection_bounds();
        if start.1 == end.1 || start.0 == end.0 && start.1 == end.1 {
            return;
        }
        let key_col = self.cursor.0.clamp(start.0, end.0);
        let sheet = self.sheet();
        let mut rows: Vec<(usize, Vec<String>, CellValue)> = Vec::new();
        for row in start.1..=end.1 {
            let mut inputs = Vec::new();
            for col in start.0..=end.0 {
                inputs.push(
                    sheet
                        .cell((col, row))
                        .map(|cell| cell.input.clone())
                        .unwrap_or_default(),
                );
            }
            let key = sheet
                .cell((key_col, row))
                .map(|cell| cell.value.clone())
                .unwrap_or(CellValue::Empty);
            rows.push((row as usize, inputs, key));
        }
        rows.sort_by(|a, b| {
            let ordering = compare_values(&a.2, &b.2);
            if ascending { ordering } else { ordering.reverse() }
        });
        let before = self.workbook.clone();
        if let Some(sheet) = self.active_sheet_mut() {
            for (offset, (_, inputs, _)) in rows.into_iter().enumerate() {
                let row = start.1 + offset as u32;
                for (index, input) in inputs.into_iter().enumerate() {
                    let col = start.0 + index as u32;
                    if input.is_empty() {
                        sheet.clear((col, row));
                    } else {
                        sheet.set_input((col, row), input);
                    }
                }
            }
        }
        self.commit("Sort", before);
    }

    fn auto_sum(&mut self) {
        let coord = self.cursor;
        let sheet_index = self.sheet_index();
        let mut range: Option<(u32, u32, u32, u32)> = None;
        if let Some(sheet) = self.workbook.sheets.get(sheet_index) {
            let mut first = coord.1;
            while first > 0
                && sheet
                    .cell((coord.0, first - 1))
                    .is_some_and(|cell| cell.value.as_number().is_some() || cell.is_formula())
            {
                first -= 1;
            }
            if first < coord.1 {
                range = Some((coord.0, first, coord.0, coord.1 - 1));
            } else {
                let mut first_col = coord.0;
                while first_col > 0
                    && sheet
                        .cell((first_col - 1, coord.1))
                        .is_some_and(|cell| cell.value.as_number().is_some() || cell.is_formula())
                {
                    first_col -= 1;
                }
                if first_col < coord.0 {
                    range = Some((first_col, coord.1, coord.0 - 1, coord.1));
                }
            }
        }
        let Some((c0, r0, c1, r1)) = range else {
            return;
        };
        let reference = format!("{}:{}", cell_ref(c0, r0), cell_ref(c1, r1));
        let before = self.workbook.clone();
        self.set_cell(coord, format!("=SUM({reference})"));
        self.commit("AutoSum", before);
    }

    fn copy_selection(&mut self, cx: &mut App, cut: bool) {
        let (start, end) = self.selection_bounds();
        let mut text = String::new();
        for row in start.1..=end.1 {
            for col in start.0..=end.0 {
                if col > start.0 {
                    text.push('\t');
                }
                if let Some(cell) = self.sheet().cell((col, row)) {
                    text.push_str(&cell.value.display(cell.style.number_format));
                }
            }
            if row < end.1 {
                text.push('\n');
            }
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        if cut {
            self.clear_selection();
        }
    }

    fn paste(&mut self, cx: &mut App) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        let before = self.workbook.clone();
        let start = self.cursor;
        let sheet_index = self.sheet_index();
        if let Some(sheet) = self.workbook.sheets.get_mut(sheet_index) {
            for (row_offset, line) in text.lines().enumerate() {
                for (col_offset, value) in line.split('\t').enumerate() {
                    let col = start.0.saturating_add(col_offset as u32);
                    let row = start.1.saturating_add(row_offset as u32);
                    if col >= MAX_COLS || row >= MAX_ROWS {
                        continue;
                    }
                    if value.is_empty() {
                        sheet.clear((col, row));
                    } else {
                        sheet.set_input((col, row), value);
                    }
                }
            }
        }
        self.commit("Paste", before);
    }

    fn select_all_cells(&mut self) {
        let bounds = self.sheet().used_bounds();
        self.anchor = (0, 0);
        self.cursor = match bounds {
            Some((_, _, col, row)) => (col, row),
            None => (25, 99),
        };
    }

    fn undo(&mut self) -> bool {
        self.edit = None;
        if self.history.undo(&mut self.workbook).is_some() {
            formula::recalculate(&mut self.workbook);
            self.clamp_selection();
            self.dirty = true;
            true
        } else {
            false
        }
    }

    fn redo(&mut self) -> bool {
        self.edit = None;
        if self.history.redo(&mut self.workbook).is_some() {
            formula::recalculate(&mut self.workbook);
            self.clamp_selection();
            self.dirty = true;
            true
        } else {
            false
        }
    }

    /// Save workbook to current file path.
    fn save_document(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.path.clone() {
            let workbook = self.workbook.clone();
            cx.background_executor().spawn(async move {
                let bytes = office_io::save_workbook(&workbook, office_core::FileFormat::Xlsx);
                if let Ok(bytes) = bytes {
                    let _ = std::fs::write(path, bytes);
                }
            }).detach();
            self.dirty = false;
        }
    }

    /// Export workbook as PDF.
    fn export_pdf(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.path.clone() {
            let pdf_path = path.with_extension("pdf");
            let workbook = self.workbook.clone();
            cx.background_executor().spawn(async move {
                let bytes = office_io::save_workbook(&workbook, office_core::FileFormat::Pdf);
                if let Ok(bytes) = bytes {
                    let _ = std::fs::write(pdf_path, bytes);
                }
            }).detach();
        }
    }

    fn select_sheet(&mut self, index: usize) {
        self.commit_edit();
        if index < self.workbook.sheets.len() {
            self.workbook.active_sheet = index;
            self.anchor = (0, 0);
            self.cursor = (0, 0);
            self.scroll_x = 0.0;
            self.scroll_y = 0.0;
        }
    }

    fn add_sheet(&mut self) {
        let before = self.workbook.clone();
        let index = self.workbook.add_sheet(None);
        self.workbook.active_sheet = index;
        self.anchor = (0, 0);
        self.cursor = (0, 0);
        self.commit("Add sheet", before);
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

        if let Some(edit) = self.edit.as_ref() {
            match key {
                "enter" => {
                    let coord = edit.coord;
                    self.commit_edit();
                    let delta = if modifiers.shift { -1 } else { 1 };
                    self.cursor = (coord.0, coord.1.saturating_add_signed(delta));
                    self.anchor = self.cursor;
                    self.ensure_visible(self.cursor);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "tab" => {
                    let coord = edit.coord;
                    self.commit_edit();
                    self.cursor = (
                        if modifiers.shift {
                            coord.0.saturating_sub(1)
                        } else {
                            coord.0.saturating_add(1)
                        },
                        coord.1,
                    );
                    self.anchor = self.cursor;
                    self.ensure_visible(self.cursor);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "escape" => {
                    self.cancel_edit();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "backspace" => {
                    self.edit_backspace();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "delete" => {
                    self.edit_delete();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "left" => {
                    self.move_caret(false);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "right" => {
                    self.move_caret(true);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "home" => {
                    self.caret_edge(true);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "end" => {
                    self.caret_edge(false);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "up" | "down" => {
                    let delta = if key == "up" { -1 } else { 1 };
                    let coord = edit.coord;
                    self.commit_edit();
                    self.cursor = (coord.0, coord.1.saturating_add_signed(delta));
                    self.anchor = self.cursor;
                    self.ensure_visible(self.cursor);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                _ => {}
            }
        }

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
                    self.select_all_cells();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "c" => {
                    self.copy_selection(cx, false);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "x" => {
                    self.copy_selection(cx, true);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "v" => {
                    self.paste(cx);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "b" => {
                    self.toggle_bold();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "i" => {
                    self.toggle_italic();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "u" => {
                    self.toggle_underline();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "home" => {
                    self.set_cursor((0, 0), false);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "end" => {
                    let bounds = self.sheet().used_bounds().unwrap_or((0, 0, 0, 0));
                    self.set_cursor((bounds.2, bounds.3), false);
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
            "enter" => {
                self.commit_edit();
                self.move_relative(0, if select { -1 } else { 1 }, false);
            }
            "tab" => {
                self.commit_edit();
                self.move_relative(if modifiers.shift { -1 } else { 1 }, 0, false);
            }
            "escape" => {
                if !self.cancel_edit() {
                    self.anchor = self.cursor;
                    self.scroll_x = 0.0;
                    self.scroll_y = 0.0;
                }
            }
            "backspace" | "delete" => {
                self.clear_selection();
            }
            "left" => self.move_relative(-1, 0, select),
            "right" => self.move_relative(1, 0, select),
            "up" => self.move_relative(0, -1, select),
            "down" => self.move_relative(0, 1, select),
            "home" => {
                let col = if command { 0 } else { 0 };
                let row = if command { 0 } else { self.cursor.1 };
                self.set_cursor((col, row), select);
            }
            "end" => {
                let used = self.sheet().used_bounds().map(|bounds| bounds.2).unwrap_or(0);
                self.set_cursor((used, self.cursor.1), select);
            }
            "f2" => {
                self.begin_edit(true);
            }
            "space" => {
                if self.edit.is_none() {
                    self.begin_edit(false);
                }
                self.edit_insert(" ");
            }
            _ => {
                let text = event
                    .keystroke
                    .key_char
                    .clone()
                    .filter(|text| !text.is_empty() && !text.chars().any(char::is_control))
                    .or_else(|| {
                        if key.chars().count() == 1 {
                            Some(key.to_string())
                        } else {
                            None
                        }
                    });
                if let Some(text) = text {
                    if self.edit.is_none() {
                        self.begin_edit(false);
                    }
                    self.edit_insert(&text);
                } else {
                    return;
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus);
        self.commit_edit();
        let (x, y) = self.viewport.local(event.position);
        if x < HEADER_WIDTH && y < HEADER_HEIGHT {
            self.anchor = (0, 0);
            self.cursor = self.sheet().used_bounds().map(|b| (b.2, b.3)).unwrap_or((25, 99));
            self.drag_select = false;
            cx.notify();
            return;
        }
        if y < HEADER_HEIGHT {
            let col = self.col_at(x);
            self.anchor = (col, 0);
            self.cursor = (col, self.sheet().used_bounds().map(|b| b.3).unwrap_or(99));
            self.drag_select = false;
            cx.notify();
            return;
        }
        if x < HEADER_WIDTH {
            let row = self.row_at(y);
            self.anchor = (0, row);
            self.cursor = (self.sheet().used_bounds().map(|b| b.2).unwrap_or(25), row);
            self.drag_select = false;
            cx.notify();
            return;
        }
        let coord = (self.col_at(x), self.row_at(y));
        self.cursor = coord;
        if !event.modifiers.shift {
            self.anchor = coord;
        }
        self.drag_select = true;
        if event.click_count >= 2 {
            self.begin_edit(true);
        }
        self.ensure_visible(coord);
        cx.notify();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.drag_select || !event.dragging() {
            return;
        }
        let (x, y) = self.viewport.local(event.position);
        if x < HEADER_WIDTH || y < HEADER_HEIGHT {
            return;
        }
        self.cursor = (self.col_at(x), self.row_at(y));
        cx.notify();
    }

    fn on_mouse_up(&mut self, _: &gpui::MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.drag_select = false;
        cx.notify();
    }

    fn col_at(&self, x: f32) -> u32 {
        let sheet = self.sheet();
        let target = (x - HEADER_WIDTH + self.scroll_x).max(0.0) / self.zoom;
        let mut guess = (target / DEFAULT_COL_WIDTH).floor().max(0.0) as u32;
        guess = guess.min(MAX_COLS - 1);
        let mut left = column_offset_unzoomed(sheet, guess);
        let mut steps = 0;
        while left > target && guess > 0 && steps < 64 {
            guess -= 1;
            left = column_offset_unzoomed(sheet, guess);
            steps += 1;
        }
        steps = 0;
        while left + sheet.column_width(guess) <= target && guess + 1 < MAX_COLS && steps < 64 {
            left += sheet.column_width(guess);
            guess += 1;
            steps += 1;
        }
        guess
    }

    fn row_at(&self, y: f32) -> u32 {
        let sheet = self.sheet();
        let target = (y - HEADER_HEIGHT + self.scroll_y).max(0.0) / self.zoom;
        let mut guess = (target / DEFAULT_ROW_HEIGHT).floor().max(0.0) as u32;
        guess = guess.min(MAX_ROWS - 1);
        let mut top = row_offset_unzoomed(sheet, guess);
        let mut steps = 0;
        while top > target && guess > 0 && steps < 64 {
            guess -= 1;
            top = row_offset_unzoomed(sheet, guess);
            steps += 1;
        }
        steps = 0;
        while top + sheet.row_height(guess) <= target && guess + 1 < MAX_ROWS && steps < 64 {
            top += sheet.row_height(guess);
            guess += 1;
            steps += 1;
        }
        guess
    }

    fn on_scroll_wheel(&mut self, event: &ScrollWheelEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let (dx, dy) = match event.delta {
            ScrollDelta::Pixels(delta) => (f32::from(delta.x), f32::from(delta.y)),
            ScrollDelta::Lines(delta) => (delta.x * 32.0, delta.y * 32.0),
        };
        let (view_w, view_h) = self.viewport.size.get();
        let bounds = self.sheet().used_bounds().unwrap_or((0, 0, 8, 40));
        let total_width = column_offset_unzoomed(self.sheet(), bounds.2.saturating_add(2)) * self.zoom;
        let total_height = row_offset_unzoomed(self.sheet(), bounds.3.saturating_add(2)) * self.zoom;
        let max_x = (total_width - (view_w - HEADER_WIDTH)).max(0.0);
        let max_y = (total_height - (view_h - HEADER_HEIGHT)).max(0.0);
        self.scroll_x = (self.scroll_x - dx).clamp(0.0, max_x);
        self.scroll_y = (self.scroll_y - dy).clamp(0.0, max_y);
        cx.stop_propagation();
        cx.notify();
    }

    fn build_snapshot(&self, theme: &office_core::Theme) -> GridSnapshot {
        let (view_w, view_h) = self.viewport.size.get();
        let view_w = (view_w - HEADER_WIDTH).max(160.0);
        let view_h = (view_h - HEADER_HEIGHT).max(120.0);
        let sheet = self.sheet();
        let zoom = self.zoom;
        let scroll_x = self.scroll_x;
        let scroll_y = self.scroll_y;
        let start_col = column_visible_start(sheet, scroll_x / zoom);
        let start_row = row_visible_start(sheet, scroll_y / zoom);
        let mut columns = Vec::new();
        let mut col = start_col;
        let mut cursor_x = column_offset(sheet, start_col, zoom) - scroll_x;
        while cursor_x < view_w && col < MAX_COLS && columns.len() < 512 {
            let width = sheet.column_width(col) * zoom;
            if cursor_x + width > 0.0 {
                columns.push(PaintHeader {
                    index: col,
                    x: cursor_x.max(0.0),
                    y: 0.0,
                    width: (cursor_x + width).min(view_w) - cursor_x.max(0.0),
                    height: HEADER_HEIGHT,
                    label: column_label(col),
                    active: col >= self.selection_bounds().0.0 && col <= self.selection_bounds().1.0,
                });
            }
            cursor_x += width;
            col = col.saturating_add(1);
        }
        let mut rows = Vec::new();
        let mut row = start_row;
        let mut cursor_y = row_offset(sheet, start_row, zoom) - scroll_y;
        while cursor_y < view_h && row < MAX_ROWS && rows.len() < 2048 {
            let height = sheet.row_height(row) * zoom;
            if cursor_y + height > 0.0 {
                rows.push(PaintHeader {
                    index: row,
                    x: 0.0,
                    y: cursor_y.max(0.0),
                    width: HEADER_WIDTH,
                    height: (cursor_y + height).min(view_h) - cursor_y.max(0.0),
                    label: (row + 1).to_string(),
                    active: row >= self.selection_bounds().0.1 && row <= self.selection_bounds().1.1,
                });
            }
            cursor_y += height;
            row = row.saturating_add(1);
        }

        let mut cells = Vec::new();
        for header_col in &columns {
            let col_index = header_col.index;
            let mut y = row_offset(sheet, start_row, zoom) - scroll_y;
            for row_index in start_row..row {
                let height = sheet.row_height(row_index) * zoom;
                let top = y;
                y += height;
                if top + height <= 0.0 {
                    continue;
                }
                if let Some(cell) = sheet.cell((col_index, row_index)) {
                    let text = truncate_display(
                        &cell.value.display(cell.style.number_format),
                        header_col.width - 8.0,
                        11.0 * zoom,
                    );
                    if !text.is_empty() {
                        let align = effective_align(cell);
                        let color = match &cell.value {
                            CellValue::Error(_) => theme.danger,
                            _ => cell
                                .style
                                .text_color
                                .map(|color| color.to_hsla())
                                .unwrap_or(theme.paper_text()),
                        };
                        cells.push(PaintCell {
                            x: header_col.x + 3.0,
                            y: top.max(0.0) + 2.0,
                            width: header_col.width - 6.0,
                            height: (height - 2.0).max(1.0),
                            text,
                            color,
                            fill: cell.style.fill.map(|fill| fill.to_hsla()),
                            align,
                            bold: cell.style.bold,
                            italic: cell.style.italic,
                            underline: cell.style.underline,
                        });
                    } else if let Some(fill) = cell.style.fill {
                        cells.push(PaintCell {
                            x: header_col.x,
                            y: top.max(0.0) + 1.0,
                            width: header_col.width,
                            height: (height - 1.0).max(1.0),
                            text: String::new(),
                            color: theme.paper_text(),
                            fill: Some(fill.to_hsla()),
                            align: TextAlign::Left,
                            bold: false,
                            italic: false,
                            underline: false,
                        });
                    }
                }
            }
        }

        let (start, end) = self.selection_bounds();
        let x0 = (column_offset(sheet, start.0, zoom) - scroll_x).max(0.0);
        let x1 = (column_offset(sheet, end.0.saturating_add(1), zoom) - scroll_x).min(view_w);
        let y0 = (row_offset(sheet, start.1, zoom) - scroll_y).max(0.0);
        let y1 = (row_offset(sheet, end.1.saturating_add(1), zoom) - scroll_y).min(view_h);
        let selection = (x1 > x0 && y1 > y0).then_some(PaintRect {
            x: x0,
            y: y0,
            width: x1 - x0,
            height: y1 - y0,
        });
        let active_x = (column_offset(sheet, self.cursor.0, zoom) - scroll_x).max(0.0);
        let active_y = (row_offset(sheet, self.cursor.1, zoom) - scroll_y).max(0.0);
        let active_width = (sheet.column_width(self.cursor.0) * zoom
            - (active_x - (column_offset(sheet, self.cursor.0, zoom) - scroll_x)).max(0.0))
            .min(view_w - active_x);
        let active_height = (sheet.row_height(self.cursor.1) * zoom
            - (active_y - (row_offset(sheet, self.cursor.1, zoom) - scroll_y)).max(0.0))
            .min(view_h - active_y);
        let active = (active_width > 0.0 && active_height > 0.0).then_some(PaintRect {
            x: active_x,
            y: active_y,
            width: active_width.max(1.0),
            height: active_height.max(1.0),
        });
        let edit = self.edit.as_ref().map(|edit| {
            let raw_x = column_offset(sheet, edit.coord.0, zoom) - scroll_x;
            let raw_y = row_offset(sheet, edit.coord.1, zoom) - scroll_y;
            let x = raw_x.max(0.0);
            let y = raw_y.max(0.0);
            let width = sheet.column_width(edit.coord.0) * zoom - (x - raw_x);
            let height = sheet.row_height(edit.coord.1) * zoom - (y - raw_y);
            let prefix = edit.buffer.get(..edit.caret.min(edit.buffer.len())).unwrap_or_default();
            PaintEdit {
                rect: PaintRect {
                    x,
                    y,
                    width: width.max(8.0),
                    height: height.max(8.0),
                },
                text: edit.buffer.clone(),
                caret_x: estimate_text_width(prefix, 11.0 * zoom),
            }
        });

        GridSnapshot {
            theme: *theme,
            cells,
            columns,
            rows,
            gridlines: sheet.gridlines,
            selection,
            active,
            edit,
            content_left: HEADER_WIDTH,
            content_top: HEADER_HEIGHT,
            content_width: view_w,
            content_height: view_h,
            scale: zoom,
        }
    }

    fn render_sidebar(&self, theme: &office_core::Theme, cx: &mut Context<Self>) -> gpui::Div {
        let mut list = div().flex().flex_col().gap_1().p_3();
        for (index, sheet) in self.workbook.sheets.iter().enumerate() {
            let active = index == self.sheet_index();
            list = list.child(
                div()
                    .id(("calc-sheet", index))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_2()
                    .py_1()
                    .rounded(px(5.0))
                    .when(active, |style| style.bg(theme.bg_selected))
                    .text_size(px(11.5))
                    .text_color(if active { theme.accent_calc } else { theme.text_secondary })
                    .cursor_pointer()
                    .hover(|style| style.text_color(theme.text_primary))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_sheet(index);
                        cx.notify();
                    }))
                    .child(sheet.name.clone())
                    .child(
                        div()
                            .text_size(px(9.0))
                            .text_color(theme.text_muted)
                            .child(format!("{}", sheet.cells.len())),
                    ),
            );
        }
        let sheet = self.sheet();
        let used = sheet
            .used_bounds()
            .map(|(c0, r0, c1, r1)| format!("{}:{}", cell_ref(c0, r0), cell_ref(c1, r1)))
            .unwrap_or_else(|| "empty".into());
        let formulas = self
            .workbook
            .sheets
            .iter()
            .flat_map(|sheet| sheet.cells.values())
            .filter(|cell| cell.is_formula())
            .count();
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
                    .child("SHEETS & RANGES"),
            )
            .child(list)
            .child(
                div()
                    .mt_3()
                    .mx_3()
                    .p_3()
                    .rounded(px(8.0))
                    .bg(theme.bg_elevated)
                    .border_1()
                    .border_color(theme.border_subtle)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(row_info("Used range", &used, theme))
                    .child(row_info("Formulas", &formulas.to_string(), theme))
                    .child(row_info("Sheet", &sheet.name, theme)),
            )
    }

    fn formula_bar(&self, theme: &office_core::Theme, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let (start, end) = self.selection_bounds();
        let reference = if start == end {
            cell_ref(self.cursor.0, self.cursor.1)
        } else {
            format!("{}:{}", cell_ref(start.0, start.1), cell_ref(end.0, end.1))
        };
        let content = if let Some(edit) = &self.edit {
            edit.buffer.clone()
        } else {
            self.selected_cell()
                .map(|cell| {
                    if let Some(formula) = &cell.formula {
                        format!("={formula}")
                    } else {
                        cell.input.clone()
                    }
                })
                .unwrap_or_default()
        };
        div()
            .id("calc-formula-bar")
            .h(px(32.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .bg(theme.bg_surface)
            .border_b_1()
            .border_color(theme.border_subtle)
            .child(
                div()
                    .w(px(78.0))
                    .h(px(22.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(theme.border_subtle)
                    .text_size(px(11.0))
                    .text_color(theme.text_secondary)
                    .child(reference),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.accent_calc)
                    .child("ƒx"),
            )
            .child(
                div()
                    .id("calc-formula-field")
                    .flex_1()
                    .h(px(22.0))
                    .px_2()
                    .flex()
                    .items_center()
                    .rounded(px(4.0))
                    .bg(theme.bg_app)
                    .border_1()
                    .border_color(if self.edit.is_some() { theme.accent_calc } else { theme.border_subtle })
                    .text_size(px(11.5))
                    .text_color(if content.is_empty() { theme.text_muted } else { theme.text_primary })
                    .cursor_text()
                    .on_click(cx.listener(|this, _, window, cx| {
                        window.focus(&this.focus);
                        if this.edit.is_none() {
                            this.begin_edit(true);
                        }
                        cx.notify();
                    }))
                    .child(if content.is_empty() {
                        "Enter a value or formula".to_string()
                    } else {
                        content
                    }),
            )
    }

    fn sheet_tabs(&self, theme: &office_core::Theme, cx: &mut Context<Self>) -> gpui::Div {
        let mut tabs = div().flex().items_center().gap_1();
        for (index, sheet) in self.workbook.sheets.iter().enumerate() {
            let active = index == self.sheet_index();
            tabs = tabs.child(
                div()
                    .id(("calc-tab", index))
                    .h(px(24.0))
                    .px_3()
                    .flex()
                    .items_center()
                    .rounded(px(4.0))
                    .when(active, |style| style.bg(theme.bg_selected))
                    .text_size(px(11.0))
                    .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                    .text_color(if active { theme.accent_calc } else { theme.text_secondary })
                    .cursor_pointer()
                    .hover(|style| style.text_color(theme.text_primary))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_sheet(index);
                        cx.notify();
                    }))
                    .child(sheet.name.clone()),
            );
        }
        tabs = tabs.child(
            div()
                .id("calc-add-sheet")
                .size(px(22.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .text_size(px(13.0))
                .text_color(theme.text_muted)
                .cursor_pointer()
                .hover(|style| style.bg(theme.bg_hover).text_color(theme.text_primary))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.add_sheet();
                    cx.notify();
                }))
                .child("＋"),
        );
        div()
            .h(px(30.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .px_3()
            .bg(theme.bg_ribbon)
            .border_t_1()
            .border_color(theme.border_subtle)
            .child(tabs)
            .child(
                div()
                    .text_size(px(9.5))
                    .text_color(theme.text_muted)
                    .child(format!(
                        "{} cells · {} selected",
                        self.sheet().cells.len(),
                        {
                            let (start, end) = self.selection_bounds();
                            (end.0 - start.0 + 1) as u64 * (end.1 - start.1 + 1) as u64
                        }
                    )),
            )
    }
}

fn row_info(label: &str, value: &str, theme: &office_core::Theme) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .text_size(px(9.5))
                .text_color(theme.text_muted)
                .child(label.to_string()),
        )
        .child(
            div()
                .text_size(px(10.0))
                .text_color(theme.text_secondary)
                .child(value.to_string()),
        )
}

fn effective_align(cell: &office_core::Cell) -> TextAlign {
    match cell.style.align {
        TextAlign::Center => TextAlign::Center,
        TextAlign::Right => TextAlign::Right,
        _ => match cell.value {
            CellValue::Number(_) => TextAlign::Right,
            CellValue::Bool(_) => TextAlign::Center,
            _ => TextAlign::Left,
        },
    }
}

fn compare_values(a: &CellValue, b: &CellValue) -> std::cmp::Ordering {
    match (a.as_number(), b.as_number()) {
        (Some(a), Some(b)) => a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal),
        _ => a
            .display(NumberFormat::General)
            .to_lowercase()
            .cmp(&b.display(NumberFormat::General).to_lowercase()),
    }
}

fn column_offset(sheet: &office_core::Sheet, col: u32, zoom: f32) -> f32 {
    column_offset_unzoomed(sheet, col) * zoom
}

fn column_offset_unzoomed(sheet: &office_core::Sheet, col: u32) -> f32 {
    let base = col as f32 * DEFAULT_COL_WIDTH;
    let adjustment: f32 = sheet
        .col_widths
        .iter()
        .filter(|(index, _)| **index < col)
        .map(|(_, width)| (*width).clamp(28.0, 640.0) - DEFAULT_COL_WIDTH)
        .sum();
    (base + adjustment).max(0.0)
}

fn row_offset(sheet: &office_core::Sheet, row: u32, zoom: f32) -> f32 {
    row_offset_unzoomed(sheet, row) * zoom
}

fn row_offset_unzoomed(sheet: &office_core::Sheet, row: u32) -> f32 {
    let base = row as f32 * DEFAULT_ROW_HEIGHT;
    let adjustment: f32 = sheet
        .row_heights
        .iter()
        .filter(|(index, _)| **index < row)
        .map(|(_, height)| (*height).clamp(18.0, 320.0) - DEFAULT_ROW_HEIGHT)
        .sum();
    (base + adjustment).max(0.0)
}

fn column_visible_start(sheet: &office_core::Sheet, scroll: f32) -> u32 {
    let mut guess = (scroll / DEFAULT_COL_WIDTH).floor().max(0.0) as u32;
    guess = guess.min(MAX_COLS - 1);
    let mut steps = 0;
    while column_offset_unzoomed(sheet, guess) > scroll && guess > 0 && steps < 64 {
        guess -= 1;
        steps += 1;
    }
    guess
}

fn row_visible_start(sheet: &office_core::Sheet, scroll: f32) -> u32 {
    let mut guess = (scroll / DEFAULT_ROW_HEIGHT).floor().max(0.0) as u32;
    guess = guess.min(MAX_ROWS - 1);
    let mut steps = 0;
    while row_offset_unzoomed(sheet, guess) > scroll && guess > 0 && steps < 64 {
        guess -= 1;
        steps += 1;
    }
    guess
}

fn estimate_text_width(text: &str, size: f32) -> f32 {
    text.chars()
        .map(|ch| match ch {
            ' ' => 0.28,
            'i' | 'l' | '.' | ',' | ':' | ';' | '\'' | '|' => 0.26,
            'm' | 'w' | 'M' | 'W' => 0.82,
            _ => 0.52,
        })
        .sum::<f32>()
        * size
}

fn truncate_display(text: &str, width: f32, size: f32) -> String {
    if width <= 6.0 || text.is_empty() {
        return String::new();
    }
    if estimate_text_width(text, size) <= width {
        return text.to_string();
    }
    let mut out = String::new();
    for ch in text.chars() {
        let mut candidate = out.clone();
        candidate.push(ch);
        candidate.push('…');
        if estimate_text_width(&candidate, size) > width {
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

impl CalcEditor {
    pub fn ribbon_spec(&self) -> RibbonSpec {
        let style = self.selected_style();
        let home = vec![
            RibbonGroup::new(
                "File",
                vec![
                    button("calc-save", "Save", RibbonIcon::SAVE, "Save workbook", Some("Ctrl S"), || Box::new(office_core::Save)),
                    button("calc-export", "Export", RibbonIcon::EXPORT, "Export as PDF", None, || Box::new(office_core::ExportPdf)),
                    button("calc-undo", "Undo", RibbonIcon::UNDO, "Undo", Some("Ctrl Z"), || Box::new(Undo)),
                    button("calc-redo", "Redo", RibbonIcon::REDO, "Redo", Some("Ctrl Y"), || Box::new(Redo)),
                ],
            ),
            RibbonGroup::new("Clipboard", vec![
                button("calc-cut", "Cut", RibbonIcon::CUT, "Cut cells", Some("Ctrl X"), || Box::new(Cut)),
                button("calc-copy", "Copy", RibbonIcon::COPY, "Copy cells", Some("Ctrl C"), || Box::new(Copy)),
                button("calc-paste", "Paste", RibbonIcon::PASTE, "Paste cells", Some("Ctrl V"), || Box::new(Paste)),
            ]),
            RibbonGroup::new("Number", vec![
                button("calc-currency", "Currency", RibbonIcon::CURRENCY, "Currency format", None, || Box::new(FormatCurrency)).toggled(style.number_format == NumberFormat::Currency),
                button("calc-percent", "Percent", RibbonIcon::PERCENT, "Percent format", None, || Box::new(FormatPercent)).toggled(style.number_format == NumberFormat::Percent),
                button("calc-number", "Number", RibbonIcon::NUMBER, "Decimal format", None, || Box::new(FormatNumber)).toggled(style.number_format == NumberFormat::Number),
            ]),
            RibbonGroup::new("Cells", vec![
                button("calc-insert-row", "Row", RibbonIcon::ROWS, "Insert row", None, || Box::new(InsertRow)),
                button("calc-insert-col", "Column", RibbonIcon::COLUMNS, "Insert column", None, || Box::new(InsertColumn)),
                button("calc-delete-row", "Del row", RibbonIcon::TRASH, "Delete row", None, || Box::new(DeleteRow)),
                button("calc-delete-col", "Del col", RibbonIcon::TRASH, "Delete column", None, || Box::new(DeleteColumn)),
            ]),
            RibbonGroup::new("Editing", vec![
                button("calc-autosum", "AutoSum", RibbonIcon::FUNCTION, "Sum the cells above", None, || Box::new(AutoSum)),
                button("calc-sort-asc", "A→Z", RibbonIcon::SORT_ASC, "Sort ascending", None, || Box::new(SortAscending)),
                button("calc-sort-desc", "Z→A", RibbonIcon::SORT_DESC, "Sort descending", None, || Box::new(SortDescending)),
            ]),
        ];
        let formulas = vec![
            RibbonGroup::new("Calculation", vec![
                button("calc-recalc", "Recalc", RibbonIcon::FUNCTION, "Recalculate workbook", None, || Box::new(Recalculate)),
                button("calc-autosum2", "AutoSum", RibbonIcon::FUNCTION, "Sum the cells above", None, || Box::new(AutoSum)),
            ]),
            RibbonGroup::new("Formatting", vec![
                button("calc-bold", "Bold", RibbonIcon::BOLD, "Bold", Some("Ctrl B"), || Box::new(Bold)).toggled(style.bold),
                button("calc-italic", "Italic", RibbonIcon::ITALIC, "Italic", Some("Ctrl I"), || Box::new(Italic)).toggled(style.italic),
                button("calc-underline", "Underline", RibbonIcon::UNDERLINE, "Underline", Some("Ctrl U"), || Box::new(Underline)).toggled(style.underline),
                button("calc-left", "Left", RibbonIcon::ALIGN_LEFT, "Align left", None, || Box::new(AlignLeft)),
                button("calc-center", "Center", RibbonIcon::ALIGN_CENTER, "Align center", None, || Box::new(AlignCenter)),
                button("calc-right", "Right", RibbonIcon::ALIGN_RIGHT, "Align right", None, || Box::new(AlignRight)),
            ]),
        ];
        let view = vec![RibbonGroup::new("View", vec![
            button("calc-sidebar", "Sheets", RibbonIcon::SIDEBAR, "Toggle sheet sidebar", None, || Box::new(ToggleSidebar)),
            button("calc-grid", "Gridlines", RibbonIcon::GRID, "Toggle gridlines", None, || Box::new(ToggleGridlines)).toggled(self.sheet().gridlines),
            button("calc-zoom-in", "Zoom in", RibbonIcon::ZOOM_IN, "Zoom in", None, || Box::new(ZoomIn)),
            button("calc-zoom-out", "Zoom out", RibbonIcon::ZOOM_OUT, "Zoom out", None, || Box::new(ZoomOut)),
            button("calc-fit", "Reset", RibbonIcon::FIT_WIDTH, "Reset zoom", None, || Box::new(ZoomReset)),
        ])];
        RibbonSpec::new(vec![
            RibbonTab::new("home", "Home", home),
            RibbonTab::new("formulas", "Formulas", formulas),
            RibbonTab::new("view", "View", view),
        ])
    }
}

impl Focusable for CalcEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EditorView for CalcEditor {
    fn kind(&self) -> DocKind {
        DocKind::Calc
    }

    fn title(&self) -> String {
        self.path
            .as_ref()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str())
            .map(str::to_string)
            .unwrap_or_else(|| self.workbook.title.clone())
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
        self.last_saved_label = self
            .path
            .as_ref()
            .map(|path| format!("Saved to {}", path.display()))
            .unwrap_or_else(|| "Not saved yet".into());
    }

    fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    fn undo(&mut self) -> bool {
        CalcEditor::undo(self)
    }

    fn redo(&mut self) -> bool {
        CalcEditor::redo(self)
    }

    fn stats(&self) -> EditorStats {
        let formulas = self
            .workbook
            .sheets
            .iter()
            .flat_map(|sheet| sheet.cells.values())
            .filter(|cell| cell.is_formula())
            .count();
        let saved = self
            .path
            .as_ref()
            .map(|path| format!("Saved to {}", path.display()))
            .unwrap_or_else(|| self.last_saved_label.clone());
        EditorStats::new(
            format!(
                "{} of {} · {} cells · {} formulas",
                self.sheet_index() + 1,
                self.workbook.sheets.len(),
                self.sheet().cells.len(),
                formulas
            ),
            saved,
            self.zoom,
        )
    }

    fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    fn selection_summary(&self) -> String {
        let (start, end) = self.selection_bounds();
        if start == end {
            let cell = self.selected_cell();
            match cell {
                Some(cell) => format!(
                    "{} · {}",
                    cell_ref(start.0, start.1),
                    cell.value.display(cell.style.number_format)
                ),
                None => cell_ref(start.0, start.1),
            }
        } else {
            let mut count = 0u64;
            let mut sum = 0.0;
            for col in start.0..=end.0 {
                for row in start.1..=end.1 {
                    if let Some(cell) = self.sheet().cell((col, row))
                        && let Some(number) = cell.value.as_number()
                    {
                        count += 1;
                        sum += number;
                    }
                }
            }
            format!(
                "{}:{} · {} numeric · Σ {}",
                cell_ref(start.0, start.1),
                cell_ref(end.0, end.1),
                count,
                format_general(sum)
            )
        }
    }
}

fn paint_grid(
    bounds: Bounds<gpui::Pixels>,
    snapshot: GridSnapshot,
    window: &mut Window,
    cx: &mut App,
) {
    let theme = snapshot.theme;
    let origin = bounds.origin;
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    let content_x = f32::from(origin.x) + snapshot.content_left;
    let content_y = f32::from(origin.y) + snapshot.content_top;
    window.paint_quad(quad(
        Bounds::new(origin, size(px(width), px(height))),
        Corners::default(),
        theme.bg_surface,
        Edges::all(px(0.0)),
        gpui::transparent_black(),
        BorderStyle::Solid,
    ));
    window.paint_quad(quad(
        Bounds::new(point(px(content_x), px(content_y)), size(px(snapshot.content_width), px(snapshot.content_height))),
        Corners::default(),
        theme.bg_surface,
        Edges::all(px(0.0)),
        gpui::transparent_black(),
        BorderStyle::Solid,
    ));
    for cell in &snapshot.cells {
        let cell_bounds = Bounds::new(
            point(px(content_x + cell.x), px(content_y + cell.y)),
            size(px(cell.width.max(1.0)), px(cell.height.max(1.0))),
        );
        if let Some(fill) = cell.fill {
            window.paint_quad(quad(
                cell_bounds,
                Corners::default(),
                fill,
                Edges::all(px(0.0)),
                gpui::transparent_black(),
                BorderStyle::Solid,
            ));
        }
        if cell.text.is_empty() {
            continue;
        }
        let mut font = gpui::font(".SystemUIFont");
        if cell.bold {
            font.weight = FontWeight::BOLD;
        }
        if cell.italic {
            font.style = gpui::FontStyle::Italic;
        }
        let shaped = window.text_system().shape_line(
            SharedString::from(cell.text.clone()),
            px(11.0 * snapshot.scale),
            &[TextRun {
                len: cell.text.len(),
                font,
                color: cell.color,
                background_color: None,
                underline: cell.underline.then_some(gpui::UnderlineStyle {
                    color: Some(cell.color),
                    thickness: px(1.0),
                    wavy: false,
                }),
                strikethrough: None,
            }],
            None,
        );
        let text_width = f32::from(shaped.width);
        let x = match cell.align {
            TextAlign::Center => cell_bounds.left() + px(((cell.width - text_width) * 0.5).max(0.0)),
            TextAlign::Right => cell_bounds.right() - px(text_width) - px(3.0),
            _ => cell_bounds.left() + px(3.0),
        };
        let line_height = 14.0 * snapshot.scale;
        let y = cell_bounds.top() + px(((cell.height - line_height) * 0.5).max(0.0));
        let _ = shaped.paint(point(x, y), px(line_height), window, cx);
    }
    if snapshot.gridlines {
        let line = theme.grid_line;
        for header in &snapshot.columns {
            let x = content_x + header.x + header.width;
            window.paint_quad(quad(
                Bounds::new(point(px(x - 0.5), px(content_y)), size(px(1.0), px(snapshot.content_height))),
                Corners::default(),
                line,
                Edges::all(px(0.0)),
                gpui::transparent_black(),
                BorderStyle::Solid,
            ));
        }
        for header in &snapshot.rows {
            let y = content_y + header.y + header.height;
            window.paint_quad(quad(
                Bounds::new(point(px(content_x), px(y - 0.5)), size(px(snapshot.content_width), px(1.0))),
                Corners::default(),
                line,
                Edges::all(px(0.0)),
                gpui::transparent_black(),
                BorderStyle::Solid,
            ));
        }
    }
    if let Some(selection) = &snapshot.selection {
        window.paint_quad(quad(
            Bounds::new(
                point(px(content_x + selection.x), px(content_y + selection.y)),
                size(px(selection.width), px(selection.height)),
            ),
            Corners::default(),
            theme.selection_fill,
            Edges::all(px(0.0)),
            gpui::transparent_black(),
            BorderStyle::Solid,
        ));
    }
    if let Some(active) = &snapshot.active {
        let active_bounds = Bounds::new(
            point(px(content_x + active.x), px(content_y + active.y)),
            size(px(active.width), px(active.height)),
        );
        window.paint_quad(quad(
            active_bounds,
            Corners::default(),
            gpui::transparent_black(),
            Edges::all(px(1.5)),
            theme.accent_calc,
            BorderStyle::Solid,
        ));
    }
    if let Some(edit) = &snapshot.edit {
        let edit_bounds = Bounds::new(
            point(px(content_x + edit.rect.x), px(content_y + edit.rect.y)),
            size(px(edit.rect.width.max(8.0)), px(edit.rect.height.max(8.0))),
        );
        window.paint_quad(quad(
            edit_bounds,
            Corners::default(),
            theme.paper(),
            Edges::all(px(1.5)),
            theme.accent_calc,
            BorderStyle::Solid,
        ));
        let font_size = 11.0 * snapshot.scale;
        let shaped = window.text_system().shape_line(
            SharedString::from(edit.text.clone()),
            px(font_size),
            &[TextRun {
                len: edit.text.len(),
                font: gpui::font(".SystemUIFont"),
                color: theme.paper_text(),
                background_color: None,
                underline: None,
                strikethrough: None,
            }],
            None,
        );
        let x = edit_bounds.left() + px(3.0);
        let line_height = 14.0 * snapshot.scale;
        let y = edit_bounds.top() + px(((edit.rect.height - line_height) * 0.5).max(0.0));
        let _ = shaped.paint(point(x, y), px(line_height), window, cx);
        let caret_x = x + px(edit.caret_x);
        window.paint_quad(quad(
            Bounds::new(point(caret_x, y), size(px(1.5), px(line_height))),
            Corners::default(),
            theme.accent_calc,
            Edges::all(px(0.0)),
            gpui::transparent_black(),
            BorderStyle::Solid,
        ));
    }
    for header in &snapshot.columns {
        let header_bounds = Bounds::new(
            point(
                px(f32::from(origin.x) + snapshot.content_left + header.x),
                px(f32::from(origin.y)),
            ),
            size(px(header.width.max(1.0)), px(header.height)),
        );
        window.paint_quad(quad(
            header_bounds,
            Corners::default(),
            if header.active {
                theme.bg_selected
            } else {
                theme.grid_header
            },
            Edges::all(px(0.0)),
            gpui::transparent_black(),
            BorderStyle::Solid,
        ));
        let shaped = window.text_system().shape_line(
            SharedString::from(header.label.clone()),
            px(10.0),
            &[TextRun {
                len: header.label.len(),
                font: gpui::font(".SystemUIFont"),
                color: if header.active { theme.accent_calc } else { theme.text_muted },
                background_color: None,
                underline: None,
                strikethrough: None,
            }],
            None,
        );
        let text_width = f32::from(shaped.width);
        let _ = shaped.paint(
            point(
                header_bounds.left() + px(((header.width - text_width) * 0.5).max(0.0)),
                header_bounds.top() + px(7.0),
            ),
            px(13.0),
            window,
            cx,
        );
    }
    for header in &snapshot.rows {
        let header_bounds = Bounds::new(
            point(
                px(f32::from(origin.x)),
                px(f32::from(origin.y) + snapshot.content_top + header.y),
            ),
            size(px(header.width), px(header.height.max(1.0))),
        );
        window.paint_quad(quad(
            header_bounds,
            Corners::default(),
            if header.active {
                theme.bg_selected
            } else {
                theme.grid_header
            },
            Edges::all(px(0.0)),
            gpui::transparent_black(),
            BorderStyle::Solid,
        ));
        let shaped = window.text_system().shape_line(
            SharedString::from(header.label.clone()),
            px(10.0),
            &[TextRun {
                len: header.label.len(),
                font: gpui::font(".SystemUIFont"),
                color: if header.active { theme.accent_calc } else { theme.text_muted },
                background_color: None,
                underline: None,
                strikethrough: None,
            }],
            None,
        );
        let text_width = f32::from(shaped.width);
        let _ = shaped.paint(
            point(
                header_bounds.left() + px(((header.width - text_width) * 0.5).max(0.0)),
                header_bounds.top() + px(7.0),
            ),
            px(13.0),
            window,
            cx,
        );
    }
    window.paint_quad(quad(
        Bounds::new(
            point(px(f32::from(origin.x)), px(f32::from(origin.y))),
            size(px(HEADER_WIDTH), px(HEADER_HEIGHT)),
        ),
        Corners::default(),
        theme.grid_header,
        Edges::all(px(1.0)),
        theme.border_subtle,
        BorderStyle::Solid,
    ));
    window.paint_quad(quad(
        Bounds::new(
            point(px(content_x - 0.5), px(f32::from(origin.y))),
            size(px(1.0), px(height)),
        ),
        Corners::default(),
        theme.border_subtle,
        Edges::all(px(0.0)),
        gpui::transparent_black(),
        BorderStyle::Solid,
    ));
    window.paint_quad(quad(
        Bounds::new(
            point(px(f32::from(origin.x)), px(content_y - 0.5)),
            size(px(width), px(1.0)),
        ),
        Corners::default(),
        theme.border_subtle,
        Edges::all(px(0.0)),
        gpui::transparent_black(),
        BorderStyle::Solid,
    ));
}

impl Render for CalcEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = office_ui::active_theme(cx);
        let snapshot = self.build_snapshot(&theme);
        let viewport = self.viewport.clone();
        let canvas = canvas(
            move |bounds, _, _| {
                viewport
                    .origin
                    .set((f32::from(bounds.origin.x), f32::from(bounds.origin.y)));
                viewport
                    .size
                    .set((f32::from(bounds.size.width), f32::from(bounds.size.height)));
                snapshot
            },
            paint_grid,
        )
        .size_full();
        let sidebar = self.sidebar.then(|| self.render_sidebar(&theme, cx));
        let formula_bar = self.formula_bar(&theme, cx);
        let sheet_tabs = self.sheet_tabs(&theme, cx);
        div()
            .id("calc-editor")
            .size_full()
            .flex()
            .bg(theme.bg_surface)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(|this, _: &Undo, _, cx| {
                this.undo();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Redo, _, cx| {
                this.redo();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &office_core::Save, _, cx| {
                this.save_document(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &office_core::ExportPdf, _, cx| {
                this.export_pdf(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Cut, _, cx| {
                this.copy_selection(cx, true);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Copy, _, cx| {
                this.copy_selection(cx, false);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Paste, _, cx| {
                this.paste(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Bold, _, cx| {
                this.toggle_bold();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Italic, _, cx| {
                this.toggle_italic();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Underline, _, cx| {
                this.toggle_underline();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &AlignLeft, _, cx| {
                this.set_align(TextAlign::Left);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &AlignCenter, _, cx| {
                this.set_align(TextAlign::Center);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &AlignRight, _, cx| {
                this.set_align(TextAlign::Right);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FormatCurrency, _, cx| {
                this.set_number_format(NumberFormat::Currency);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FormatPercent, _, cx| {
                this.set_number_format(NumberFormat::Percent);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FormatNumber, _, cx| {
                this.set_number_format(NumberFormat::Number);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &InsertRow, _, cx| {
                this.insert_row();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &InsertColumn, _, cx| {
                this.insert_column();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &DeleteRow, _, cx| {
                this.delete_row();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &DeleteColumn, _, cx| {
                this.delete_column();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SortAscending, _, cx| {
                this.sort_selection(true);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SortDescending, _, cx| {
                this.sort_selection(false);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &AutoSum, _, cx| {
                this.auto_sum();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Recalculate, _, cx| {
                formula::recalculate(&mut this.workbook);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleGridlines, _, cx| {
                let before = this.workbook.clone();
                let index = this.sheet_index();
                if let Some(sheet) = this.workbook.sheets.get_mut(index) {
                    sheet.gridlines = !sheet.gridlines;
                }
                this.commit("Toggle gridlines", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.sidebar = !this.sidebar;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| {
                this.zoom = (this.zoom + 0.1).min(3.0);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| {
                this.zoom = (this.zoom - 0.1).max(0.35);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ZoomReset, _, cx| {
                this.zoom = 1.0;
                this.scroll_x = 0.0;
                this.scroll_y = 0.0;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &CommitCell, _, cx| {
                this.commit_edit();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &CancelCell, _, cx| {
                this.cancel_edit();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &EditCell, _, cx| {
                this.begin_edit(true);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &DeleteSelection, _, cx| {
                this.clear_selection();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| {
                this.select_all_cells();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Escape, _, cx| {
                this.cancel_edit();
                cx.notify();
            }))
            .when_some(sidebar, |style, sidebar| style.child(sidebar))
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(formula_bar)
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .relative()
                            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
                            .on_mouse_move(cx.listener(Self::on_mouse_move))
                            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
                            .on_scroll_wheel(cx.listener(Self::on_scroll_wheel))
                            .child(canvas),
                    )
                    .child(sheet_tabs),
            )
    }
}

/// Serialize through `office-io`; the caller runs this off the UI thread.
pub fn serialize(workbook: &Workbook, format: FileFormat) -> Result<Vec<u8>, IoError> {
    office_io::save_workbook(workbook, format)
}

pub fn autosave_delay() -> Duration {
    Duration::from_secs(90)
}
