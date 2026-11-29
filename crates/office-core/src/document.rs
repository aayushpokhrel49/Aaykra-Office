//! Plain, GPUI-independent document models shared by the editors and the IO
//! layer. Keeping these models free of view state is what lets every mutation
//! run through `CommandHistory` and lets serialization happen off the UI thread.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::color::DocColor;

// ---------------------------------------------------------------------------
// Geometry primitives
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DocPoint {
    pub x: f32,
    pub y: f32,
}

impl DocPoint {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DocSize {
    pub width: f32,
    pub height: f32,
}

impl DocSize {
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DocRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl DocRect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn from_corners(a: DocPoint, b: DocPoint) -> Self {
        let x = a.x.min(b.x);
        let y = a.y.min(b.y);
        Self::new(x, y, (a.x - b.x).abs(), (a.y - b.y).abs())
    }

    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    pub fn center(&self) -> DocPoint {
        DocPoint::new(self.x + self.width * 0.5, self.y + self.height * 0.5)
    }

    pub fn contains(&self, p: DocPoint) -> bool {
        p.x >= self.x && p.y >= self.y && p.x <= self.right() && p.y <= self.bottom()
    }

    pub fn intersects(&self, other: &DocRect) -> bool {
        self.x < other.right()
            && self.right() > other.x
            && self.y < other.bottom()
            && self.bottom() > other.y
    }

    pub fn normalized(&self) -> Self {
        Self::new(
            if self.width < 0.0 {
                self.x + self.width
            } else {
                self.x
            },
            if self.height < 0.0 {
                self.y + self.height
            } else {
                self.y
            },
            self.width.abs(),
            self.height.abs(),
        )
    }

    pub fn inset(&self, amount: f32) -> Self {
        Self::new(
            self.x + amount,
            self.y + amount,
            (self.width - amount * 2.0).max(0.0),
            (self.height - amount * 2.0).max(0.0),
        )
    }

    pub fn translated(&self, dx: f32, dy: f32) -> Self {
        Self::new(self.x + dx, self.y + dy, self.width, self.height)
    }

    pub fn scaled(&self, factor: f32) -> Self {
        Self::new(
            self.x * factor,
            self.y * factor,
            self.width * factor,
            self.height * factor,
        )
    }
}

// ---------------------------------------------------------------------------
// Text documents (Writer)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlockKind {
    #[default]
    Paragraph,
    Heading1,
    Heading2,
    Heading3,
    Bullet,
    Numbered,
    Quote,
}

impl BlockKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Paragraph => "Body",
            Self::Heading1 => "Heading 1",
            Self::Heading2 => "Heading 2",
            Self::Heading3 => "Heading 3",
            Self::Bullet => "Bulleted list",
            Self::Numbered => "Numbered list",
            Self::Quote => "Quote",
        }
    }

    pub fn is_heading(self) -> bool {
        matches!(self, Self::Heading1 | Self::Heading2 | Self::Heading3)
    }

    pub fn font_size_pt(self) -> f32 {
        match self {
            Self::Heading1 => 26.0,
            Self::Heading2 => 20.0,
            Self::Heading3 => 15.0,
            Self::Quote => 12.5,
            _ => 11.0,
        }
    }

    pub fn is_list(self) -> bool {
        matches!(self, Self::Bullet | Self::Numbered)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VerticalAlign {
    #[default]
    Top,
    Middle,
    Bottom,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct InlineStyle {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub font_size: Option<f32>,
    pub color: Option<DocColor>,
    pub highlight: Option<DocColor>,
    pub font_family: Option<String>,
}

impl InlineStyle {
    pub fn is_plain(&self) -> bool {
        !self.bold
            && !self.italic
            && !self.underline
            && !self.strikethrough
            && self.font_size.is_none()
            && self.color.is_none()
            && self.highlight.is_none()
            && self.font_family.is_none()
    }

    /// Overlay `patch` on top of this style. `None` values in the patch leave
    /// the existing value untouched.
    pub fn merged(&self, patch: &StylePatch) -> Self {
        Self {
            bold: patch.bold.unwrap_or(self.bold),
            italic: patch.italic.unwrap_or(self.italic),
            underline: patch.underline.unwrap_or(self.underline),
            strikethrough: patch.strikethrough.unwrap_or(self.strikethrough),
            font_size: patch.font_size.or(self.font_size),
            color: patch.color.or(self.color),
            highlight: patch.highlight.or(self.highlight),
            font_family: patch.font_family.clone().or_else(|| self.font_family.clone()),
        }
    }
}

/// A sparse set of style changes. This is what toolbar actions produce.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StylePatch {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strikethrough: Option<bool>,
    pub font_size: Option<f32>,
    pub color: Option<DocColor>,
    pub highlight: Option<DocColor>,
    pub font_family: Option<String>,
}

impl StylePatch {
    pub fn toggle_bold() -> Self {
        Self {
            bold: Some(true),
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InlineRun {
    pub text: String,
    pub style: InlineStyle,
}

impl InlineRun {
    pub fn new(text: impl Into<String>, style: InlineStyle) -> Self {
        Self {
            text: text.into(),
            style,
        }
    }

    pub fn plain(text: impl Into<String>) -> Self {
        Self::new(text, InlineStyle::default())
    }
}

/// Merge adjacent runs with equal styles. Empty runs are dropped, but the
/// caller is responsible for keeping a paragraph's run vector non-empty.
pub fn normalize_runs(runs: &mut Vec<InlineRun>) {
    let mut normalized: Vec<InlineRun> = Vec::with_capacity(runs.len());
    for run in runs.drain(..) {
        if run.text.is_empty() {
            continue;
        }
        if let Some(last) = normalized.last_mut()
            && last.style == run.style
        {
            last.text.push_str(&run.text);
            continue;
        }
        normalized.push(run);
    }
    *runs = normalized;
}

/// Byte length of a block's flattened text.
pub fn runs_len(runs: &[InlineRun]) -> usize {
    runs.iter().map(|run| run.text.len()).sum()
}

/// Apply a style patch to a byte range of runs.
pub fn apply_style_to_runs(runs: &mut Vec<InlineRun>, range: std::ops::Range<usize>, patch: &StylePatch) {
    let range = clamp_range(range, runs_len(runs));
    if range.is_empty() {
        return;
    }
    let mut result: Vec<InlineRun> = Vec::with_capacity(runs.len() + 2);
    let mut offset = 0usize;
    for run in runs.drain(..) {
        let start = offset;
        let end = offset + run.text.len();
        offset = end;

        if end <= range.start || start >= range.end {
            result.push(run);
            continue;
        }

        let local_start = range.start.saturating_sub(start).min(run.text.len());
        let local_end = range.end.saturating_sub(start).min(run.text.len());

        if local_start > 0 {
            result.push(InlineRun::new(
                run.text.get(..local_start).unwrap_or_default(),
                run.style.clone(),
            ));
        }
        let styled_text = run
            .text
            .get(local_start..local_end)
            .unwrap_or_default()
            .to_string();
        if !styled_text.is_empty() {
            result.push(InlineRun::new(styled_text, run.style.merged(patch)));
        }
        if local_end < run.text.len() {
            result.push(InlineRun::new(
                run.text.get(local_end..).unwrap_or_default(),
                run.style,
            ));
        }
    }
    normalize_runs(&mut result);
    *runs = result;
}

/// Replace a byte range of runs with new text carrying `style`.
pub fn replace_runs_range(
    runs: &mut Vec<InlineRun>,
    range: std::ops::Range<usize>,
    text: &str,
    style: InlineStyle,
) {
    let range = clamp_range(range, runs_len(runs));
    let mut result: Vec<InlineRun> = Vec::with_capacity(runs.len() + 2);
    let mut offset = 0usize;
    for run in runs.drain(..) {
        let start = offset;
        let end = offset + run.text.len();
        offset = end;

        if end <= range.start || start >= range.end {
            result.push(run);
            continue;
        }

        let local_start = range.start.saturating_sub(start).min(run.text.len());
        let local_end = range.end.saturating_sub(start).min(run.text.len());
        if local_start > 0 {
            result.push(InlineRun::new(
                run.text.get(..local_start).unwrap_or_default(),
                run.style.clone(),
            ));
        }
        if local_end < run.text.len() {
            result.push(InlineRun::new(
                run.text.get(local_end..).unwrap_or_default(),
                run.style,
            ));
        }
    }
    if !text.is_empty() {
        let insert_at = range.start.min(runs_len(&result));
        let mut byte = 0usize;
        let mut insert_index = result.len();
        for (index, run) in result.iter().enumerate() {
            if byte >= insert_at {
                insert_index = index;
                break;
            }
            byte += run.text.len();
        }
        result.insert(insert_index, InlineRun::new(text, style));
    }
    normalize_runs(&mut result);
    if result.is_empty() {
        result.push(InlineRun::plain(""));
    }
    *runs = result;
}

fn clamp_range(range: std::ops::Range<usize>, max: usize) -> std::ops::Range<usize> {
    let start = range.start.min(max);
    let end = range.end.min(max).max(start);
    start..end
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextBlock {
    pub id: u64,
    pub kind: BlockKind,
    pub align: TextAlign,
    pub runs: Vec<InlineRun>,
    pub space_before: f32,
    pub space_after: f32,
    pub indent: f32,
}

impl Default for TextBlock {
    fn default() -> Self {
        Self {
            id: 0,
            kind: BlockKind::Paragraph,
            align: TextAlign::Left,
            runs: vec![InlineRun::plain("")],
            space_before: 0.0,
            space_after: 8.0,
            indent: 0.0,
        }
    }
}

impl TextBlock {
    pub fn new(id: u64) -> Self {
        Self {
            id,
            ..Default::default()
        }
    }

    pub fn with_text(id: u64, text: impl Into<String>) -> Self {
        Self {
            id,
            runs: vec![InlineRun::plain(text)],
            ..Default::default()
        }
    }

    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for run in &self.runs {
            out.push_str(&run.text);
        }
        out
    }

    pub fn len(&self) -> usize {
        runs_len(&self.runs)
    }

    pub fn is_empty(&self) -> bool {
        self.plain_text().is_empty()
    }

    /// Style at a byte offset, used when typing with no selection.
    pub fn style_at(&self, offset: usize) -> InlineStyle {
        let mut cursor = 0usize;
        for run in &self.runs {
            if offset <= cursor + run.text.len() {
                return run.style.clone();
            }
            cursor += run.text.len();
        }
        self.runs
            .last()
            .map(|run| run.style.clone())
            .unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PageSize {
    A4,
    Letter,
    Legal,
    Custom,
}

impl PageSize {
    pub fn label(self) -> &'static str {
        match self {
            Self::A4 => "A4",
            Self::Letter => "Letter",
            Self::Legal => "Legal",
            Self::Custom => "Custom",
        }
    }

    /// Portrait dimensions in PostScript points.
    pub fn portrait_points(self) -> (f32, f32) {
        match self {
            Self::A4 => (595.28, 841.89),
            Self::Letter => (612.0, 792.0),
            Self::Legal => (612.0, 1008.0),
            Self::Custom => (595.28, 841.89),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Orientation {
    #[default]
    Portrait,
    Landscape,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Margins {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Default for Margins {
    fn default() -> Self {
        Self {
            top: 72.0,
            right: 72.0,
            bottom: 72.0,
            left: 72.0,
        }
    }
}

impl Margins {
    pub fn all(value: f32) -> Self {
        Self {
            top: value,
            right: value,
            bottom: value,
            left: value,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PageSetup {
    pub size: PageSize,
    pub orientation: Orientation,
    pub margins: Margins,
}

impl Default for PageSetup {
    fn default() -> Self {
        Self {
            size: PageSize::A4,
            orientation: Orientation::Portrait,
            margins: Margins::default(),
        }
    }
}

impl PageSetup {
    pub fn page_size_pt(&self) -> (f32, f32) {
        let (w, h) = self.size.portrait_points();
        match self.orientation {
            Orientation::Portrait => (w, h),
            Orientation::Landscape => (h, w),
        }
    }

    pub fn content_width_pt(&self) -> f32 {
        let (w, _) = self.page_size_pt();
        (w - self.margins.left - self.margins.right).max(1.0)
    }

    pub fn content_height_pt(&self) -> f32 {
        let (_, h) = self.page_size_pt();
        (h - self.margins.top - self.margins.bottom).max(1.0)
    }

    pub fn content_rect_pt(&self) -> DocRect {
        DocRect::new(
            self.margins.left,
            self.margins.top,
            self.content_width_pt(),
            self.content_height_pt(),
        )
    }

    pub fn toggle_orientation(&mut self) {
        self.orientation = match self.orientation {
            Orientation::Portrait => Orientation::Landscape,
            Orientation::Landscape => Orientation::Portrait,
        };
    }

    pub fn cycle_size(&mut self) {
        self.size = match self.size {
            PageSize::A4 => PageSize::Letter,
            PageSize::Letter => PageSize::Legal,
            PageSize::Legal | PageSize::Custom => PageSize::A4,
        };
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextDocument {
    pub title: String,
    pub blocks: Vec<TextBlock>,
    pub page: PageSetup,
    pub next_block_id: u64,
}

impl Default for TextDocument {
    fn default() -> Self {
        let mut doc = Self {
            title: "Untitled document".to_string(),
            blocks: Vec::new(),
            page: PageSetup::default(),
            next_block_id: 1,
        };
        let block = TextBlock::with_text(doc.alloc_block_id(), "");
        doc.blocks.push(block);
        doc
    }
}

impl TextDocument {
    pub fn blank() -> Self {
        Self::default()
    }

    pub fn alloc_block_id(&mut self) -> u64 {
        let id = self.next_block_id.max(1);
        self.next_block_id = id.saturating_add(1);
        id
    }

    pub fn plain_text(&self) -> String {
        self.blocks
            .iter()
            .map(TextBlock::plain_text)
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn word_count(&self) -> usize {
        self.blocks
            .iter()
            .map(|block| {
                block
                    .plain_text()
                    .split_whitespace()
                    .filter(|word| !word.is_empty())
                    .count()
            })
            .sum()
    }

    pub fn character_count(&self) -> usize {
        self.blocks.iter().map(|block| block.len()).sum()
    }

    pub fn outline(&self) -> Vec<(usize, BlockKind, String)> {
        self.blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| block.kind.is_heading())
            .map(|(index, block)| {
                let text = block.plain_text();
                let text = if text.trim().is_empty() {
                    "Untitled heading".to_string()
                } else {
                    text
                };
                (index, block.kind, text)
            })
            .collect()
    }

    pub fn normalize(&mut self) {
        if self.blocks.is_empty() {
            let block = TextBlock::with_text(self.alloc_block_id(), "");
            self.blocks.push(block);
        }
        for block in &mut self.blocks {
            normalize_runs(&mut block.runs);
            if block.runs.is_empty() {
                block.runs.push(InlineRun::plain(""));
            }
        }
    }

    /// Ensure every block id is unique and the id allocator is ahead of all
    /// existing ids. Imported files may not carry ids.
    pub fn repair_ids(&mut self) {
        let mut next = self.next_block_id.max(1);
        for block in &mut self.blocks {
            if block.id == 0 {
                block.id = next;
                next = next.saturating_add(1);
            } else {
                next = next.max(block.id.saturating_add(1));
            }
        }
        self.next_block_id = next;
    }
}

// ---------------------------------------------------------------------------
// Workbooks (Calc)
// ---------------------------------------------------------------------------

pub type CellCoord = (u32, u32); // (column, row), both zero based

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NumberFormat {
    #[default]
    General,
    Number,
    Currency,
    Percent,
}

impl NumberFormat {
    pub fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Number => "Number",
            Self::Currency => "Currency",
            Self::Percent => "Percent",
        }
    }

    pub fn format(self, value: f64) -> String {
        match self {
            Self::General => format_general(value),
            Self::Number => format!("{value:.2}"),
            Self::Currency => format!("${value:.2}"),
            Self::Percent => format!("{:.1}%", value * 100.0),
        }
    }
}

pub fn format_general(value: f64) -> String {
    if !value.is_finite() {
        return if value.is_nan() {
            "#NUM!".to_string()
        } else {
            "#DIV/0!".to_string()
        };
    }
    if (value - value.round()).abs() < 1e-10 && value.abs() < 1e15 {
        format!("{}", value.round() as i64)
    } else {
        let mut text = format!("{value:.6}");
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
        text
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CellError {
    Cycle,
    DivZero,
    Value,
    Ref,
    Name,
    Num,
    Na,
}

impl CellError {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cycle => "#CYCLE!",
            Self::DivZero => "#DIV/0!",
            Self::Value => "#VALUE!",
            Self::Ref => "#REF!",
            Self::Name => "#NAME?",
            Self::Num => "#NUM!",
            Self::Na => "#N/A",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum CellValue {
    #[default]
    Empty,
    Number(f64),
    Text(String),
    Bool(bool),
    Error(CellError),
}

impl CellValue {
    pub fn is_empty(&self) -> bool {
        matches!(self, Self::Empty)
    }

    pub fn as_number(&self) -> Option<f64> {
        match self {
            Self::Number(value) => Some(*value),
            Self::Bool(value) => Some(if *value { 1.0 } else { 0.0 }),
            Self::Text(text) => text.trim().parse::<f64>().ok(),
            _ => None,
        }
    }

    pub fn display(&self, format: NumberFormat) -> String {
        match self {
            Self::Empty => String::new(),
            Self::Number(value) => format.format(*value),
            Self::Text(text) => text.clone(),
            Self::Bool(value) => {
                if *value {
                    "TRUE".to_string()
                } else {
                    "FALSE".to_string()
                }
            }
            Self::Error(error) => error.as_str().to_string(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CellStyle {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub align: TextAlign,
    pub number_format: NumberFormat,
    pub text_color: Option<DocColor>,
    pub fill: Option<DocColor>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Cell {
    /// Exactly what the user typed, including the leading `=` for formulas.
    pub input: String,
    pub formula: Option<String>,
    pub value: CellValue,
    pub style: CellStyle,
}

impl Cell {
    pub fn new(input: impl Into<String>) -> Self {
        let input = input.into();
        let formula = input
            .strip_prefix('=')
            .map(|rest| rest.trim().to_string());
        Self {
            input,
            formula,
            value: CellValue::Empty,
            style: CellStyle::default(),
        }
    }

    pub fn is_formula(&self) -> bool {
        self.formula.is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NamedRange {
    pub name: String,
    pub sheet: usize,
    pub start: CellCoord,
    pub end: CellCoord,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sheet {
    pub name: String,
    pub cells: HashMap<CellCoord, Cell>,
    pub col_widths: HashMap<u32, f32>,
    pub row_heights: HashMap<u32, f32>,
    pub frozen_rows: u32,
    pub frozen_cols: u32,
    pub gridlines: bool,
}

pub const DEFAULT_COL_WIDTH: f32 = 104.0;
pub const DEFAULT_ROW_HEIGHT: f32 = 26.0;
pub const HEADER_WIDTH: f32 = 48.0;
pub const HEADER_HEIGHT: f32 = 26.0;
pub const MAX_COLS: u32 = 16_384;
pub const MAX_ROWS: u32 = 1_048_576;

impl Default for Sheet {
    fn default() -> Self {
        Self::new("Sheet1")
    }
}

impl Sheet {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            cells: HashMap::new(),
            col_widths: HashMap::new(),
            row_heights: HashMap::new(),
            frozen_rows: 0,
            frozen_cols: 0,
            gridlines: true,
        }
    }

    pub fn cell(&self, coord: CellCoord) -> Option<&Cell> {
        self.cells.get(&coord)
    }

    pub fn cell_mut(&mut self, coord: CellCoord) -> Option<&mut Cell> {
        self.cells.get_mut(&coord)
    }

    pub fn set_input(&mut self, coord: CellCoord, input: impl Into<String>) {
        let input = input.into();
        if input.is_empty() {
            self.cells.remove(&coord);
        } else {
            self.cells.insert(coord, Cell::new(input));
        }
    }

    pub fn clear(&mut self, coord: CellCoord) {
        self.cells.remove(&coord);
    }

    pub fn column_width(&self, col: u32) -> f32 {
        self.col_widths
            .get(&col)
            .copied()
            .unwrap_or(DEFAULT_COL_WIDTH)
            .clamp(28.0, 640.0)
    }

    pub fn row_height(&self, row: u32) -> f32 {
        self.row_heights
            .get(&row)
            .copied()
            .unwrap_or(DEFAULT_ROW_HEIGHT)
            .clamp(18.0, 320.0)
    }

    pub fn used_bounds(&self) -> Option<(u32, u32, u32, u32)> {
        let mut min_col = u32::MAX;
        let mut min_row = u32::MAX;
        let mut max_col = 0u32;
        let mut max_row = 0u32;
        for &(col, row) in self.cells.keys() {
            min_col = min_col.min(col);
            min_row = min_row.min(row);
            max_col = max_col.max(col);
            max_row = max_row.max(row);
        }
        (min_col != u32::MAX).then_some((min_col, min_row, max_col, max_row))
    }

    pub fn max_col(&self) -> u32 {
        self.used_bounds().map(|b| b.2).unwrap_or(0)
    }

    pub fn max_row(&self) -> u32 {
        self.used_bounds().map(|b| b.3).unwrap_or(0)
    }

    /// Shift cells down when a row is inserted. Cells at or below `at` move.
    pub fn insert_row(&mut self, at: u32) {
        if at >= MAX_ROWS {
            return;
        }
        let mut next = HashMap::with_capacity(self.cells.len());
        for ((col, row), cell) in self.cells.drain() {
            let new_row = if row >= at { row.saturating_add(1) } else { row };
            next.insert((col, new_row), cell);
        }
        self.cells = next;
        self.row_heights = shift_index_map(&self.row_heights, at);
    }

    pub fn delete_row(&mut self, at: u32) {
        let mut next = HashMap::with_capacity(self.cells.len());
        for ((col, row), cell) in self.cells.drain() {
            if row == at {
                continue;
            }
            let new_row = if row > at { row - 1 } else { row };
            next.insert((col, new_row), cell);
        }
        self.cells = next;
        self.row_heights = shift_index_map_delete(&self.row_heights, at);
    }

    pub fn insert_col(&mut self, at: u32) {
        if at >= MAX_COLS {
            return;
        }
        let mut next = HashMap::with_capacity(self.cells.len());
        for ((col, row), cell) in self.cells.drain() {
            let new_col = if col >= at { col.saturating_add(1) } else { col };
            next.insert((new_col, row), cell);
        }
        self.cells = next;
        self.col_widths = shift_index_map(&self.col_widths, at);
    }

    pub fn delete_col(&mut self, at: u32) {
        let mut next = HashMap::with_capacity(self.cells.len());
        for ((col, row), cell) in self.cells.drain() {
            if col == at {
                continue;
            }
            let new_col = if col > at { col - 1 } else { col };
            next.insert((new_col, row), cell);
        }
        self.cells = next;
        self.col_widths = shift_index_map_delete(&self.col_widths, at);
    }

    pub fn clear_all(&mut self) {
        self.cells.clear();
    }

    /// Evaluate a raw text value into a cell value without formula support.
    pub fn literal_value(input: &str) -> CellValue {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return CellValue::Empty;
        }
        if let Ok(value) = trimmed.parse::<f64>() {
            return CellValue::Number(value);
        }
        if trimmed.eq_ignore_ascii_case("true") {
            return CellValue::Bool(true);
        }
        if trimmed.eq_ignore_ascii_case("false") {
            return CellValue::Bool(false);
        }
        CellValue::Text(trimmed.to_string())
    }
}

fn shift_index_map(map: &HashMap<u32, f32>, at: u32) -> HashMap<u32, f32> {
    map.iter()
        .map(|(&index, &value)| {
            (
                if index >= at {
                    index.saturating_add(1)
                } else {
                    index
                },
                value,
            )
        })
        .collect()
}

fn shift_index_map_delete(map: &HashMap<u32, f32>, at: u32) -> HashMap<u32, f32> {
    map.iter()
        .filter_map(|(&index, &value)| {
            if index == at {
                None
            } else {
                Some((if index > at { index - 1 } else { index }, value))
            }
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Workbook {
    pub title: String,
    pub sheets: Vec<Sheet>,
    pub active_sheet: usize,
    pub named_ranges: Vec<NamedRange>,
}

impl Default for Workbook {
    fn default() -> Self {
        Self {
            title: "Untitled spreadsheet".to_string(),
            sheets: vec![Sheet::new("Sheet1")],
            active_sheet: 0,
            named_ranges: Vec::new(),
        }
    }
}

impl Workbook {
    pub fn blank() -> Self {
        Self::default()
    }

    pub fn active(&self) -> &Sheet {
        self.sheets
            .get(self.active_sheet)
            .or_else(|| self.sheets.first())
            .unwrap_or(&EMPTY_SHEET)
    }

    pub fn active_mut(&mut self) -> &mut Sheet {
        if self.active_sheet >= self.sheets.len() {
            self.active_sheet = 0;
        }
        if self.sheets.is_empty() {
            self.sheets.push(Sheet::new("Sheet1"));
        }
        self.active_sheet = self.active_sheet.min(self.sheets.len() - 1);
        &mut self.sheets[self.active_sheet]
    }

    pub fn sheet(&self, index: usize) -> Option<&Sheet> {
        self.sheets.get(index)
    }

    pub fn add_sheet(&mut self, name: Option<String>) -> usize {
        let index = self.sheets.len();
        let name = name.unwrap_or_else(|| format!("Sheet{}", index + 1));
        self.sheets.push(Sheet::new(name));
        self.sheets.len() - 1
    }

    pub fn remove_sheet(&mut self, index: usize) -> bool {
        if self.sheets.len() <= 1 || index >= self.sheets.len() {
            return false;
        }
        self.sheets.remove(index);
        if self.active_sheet >= self.sheets.len() {
            self.active_sheet = self.sheets.len().saturating_sub(1);
        }
        true
    }

    pub fn used_bounds(&self) -> Option<(u32, u32, u32, u32)> {
        self.active().used_bounds()
    }
}

static EMPTY_SHEET: std::sync::LazyLock<Sheet> = std::sync::LazyLock::new(|| Sheet::new("Sheet1"));

pub fn column_label(mut col: u32) -> String {
    // Spreadsheet columns are 1-based in the user-facing label.
    let mut label = String::new();
    let mut value = col.saturating_add(1);
    while value > 0 {
        let remainder = ((value - 1) % 26) as u8;
        label.insert(0, (b'A' + remainder) as char);
        value = (value - 1) / 26;
    }
    label
}

pub fn cell_ref(col: u32, row: u32) -> String {
    format!("{}{}", column_label(col), row.saturating_add(1))
}

/// Parse an A1 reference. Both parts are returned zero based.
pub fn parse_cell_ref(reference: &str) -> Option<CellCoord> {
    let reference = reference.trim().trim_start_matches('$');
    let mut letters = String::new();
    let mut digits = String::new();
    for ch in reference.chars() {
        if ch.is_ascii_alphabetic() {
            if !digits.is_empty() {
                return None;
            }
            letters.push(ch.to_ascii_uppercase());
        } else if ch.is_ascii_digit() {
            digits.push(ch);
        } else if ch == '$' {
            continue;
        } else {
            return None;
        }
    }
    if letters.is_empty() || digits.is_empty() {
        return None;
    }
    let mut col: u32 = 0;
    for ch in letters.bytes() {
        col = col.checked_mul(26)?;
        col = col.checked_add((ch - b'A') as u32 + 1)?;
    }
    let row: u32 = digits.parse().ok()?;
    if row == 0 {
        return None;
    }
    Some((col.saturating_sub(1), row.saturating_sub(1)))
}

// ---------------------------------------------------------------------------
// Presentations (Slides)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SlideSize {
    pub width: f32,
    pub height: f32,
}

impl Default for SlideSize {
    fn default() -> Self {
        Self {
            width: 960.0,
            height: 540.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SlideElementKind {
    #[default]
    TextBox,
    Rectangle,
    Ellipse,
    Triangle,
    Line,
    Image,
}

impl SlideElementKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::TextBox => "Text box",
            Self::Rectangle => "Rectangle",
            Self::Ellipse => "Ellipse",
            Self::Triangle => "Triangle",
            Self::Line => "Line",
            Self::Image => "Image",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextFrame {
    pub runs: Vec<InlineRun>,
    pub align: TextAlign,
    pub vertical_align: VerticalAlign,
    pub padding: f32,
    pub line_height: f32,
}

impl Default for TextFrame {
    fn default() -> Self {
        Self {
            runs: vec![InlineRun::plain("")],
            align: TextAlign::Left,
            vertical_align: VerticalAlign::Top,
            padding: 12.0,
            line_height: 1.25,
        }
    }
}

impl TextFrame {
    pub fn plain_text(&self) -> String {
        self.runs.iter().map(|run| run.text.as_str()).collect()
    }

    pub fn set_plain_text(&mut self, text: impl Into<String>) {
        self.runs = vec![InlineRun::plain(text)];
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SlideElement {
    pub id: u64,
    pub kind: SlideElementKind,
    pub rect: DocRect,
    pub rotation: f32,
    pub fill: Option<DocColor>,
    pub stroke: Option<DocColor>,
    pub stroke_width: f32,
    pub corner_radius: f32,
    pub text: Option<TextFrame>,
    pub z: i32,
}

impl SlideElement {
    pub fn new(id: u64, kind: SlideElementKind, rect: DocRect) -> Self {
        Self {
            id,
            kind,
            rect,
            rotation: 0.0,
            fill: None,
            stroke: None,
            stroke_width: 1.5,
            corner_radius: 0.0,
            text: None,
            z: 0,
        }
    }

    pub fn text_box(id: u64, rect: DocRect, text: impl Into<String>) -> Self {
        let mut element = Self::new(id, SlideElementKind::TextBox, rect);
        element.fill = None;
        let mut frame = TextFrame::default();
        frame.set_plain_text(text);
        element.text = Some(frame);
        element
    }

    pub fn rectangle(id: u64, rect: DocRect, fill: DocColor) -> Self {
        let mut element = Self::new(id, SlideElementKind::Rectangle, rect);
        element.fill = Some(fill);
        element
    }

    pub fn ellipse(id: u64, rect: DocRect, fill: DocColor) -> Self {
        let mut element = Self::new(id, SlideElementKind::Ellipse, rect);
        element.fill = Some(fill);
        element
    }

    pub fn triangle(id: u64, rect: DocRect, fill: DocColor) -> Self {
        let mut element = Self::new(id, SlideElementKind::Triangle, rect);
        element.fill = Some(fill);
        element
    }

    pub fn line(id: u64, rect: DocRect, color: DocColor) -> Self {
        let mut element = Self::new(id, SlideElementKind::Line, rect);
        element.stroke = Some(color);
        element.stroke_width = 2.0;
        element
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Slide {
    pub id: u64,
    pub background: DocColor,
    pub elements: Vec<SlideElement>,
    pub notes: String,
}

impl Default for Slide {
    fn default() -> Self {
        Self {
            id: 0,
            background: DocColor::WHITE,
            elements: Vec::new(),
            notes: String::new(),
        }
    }
}

impl Slide {
    pub fn blank(id: u64) -> Self {
        Self {
            id,
            ..Default::default()
        }
    }

    pub fn next_z(&self) -> i32 {
        self.elements.iter().map(|e| e.z).max().unwrap_or(0) + 1
    }

    pub fn element(&self, id: u64) -> Option<&SlideElement> {
        self.elements.iter().find(|element| element.id == id)
    }

    pub fn element_mut(&mut self, id: u64) -> Option<&mut SlideElement> {
        self.elements.iter_mut().find(|element| element.id == id)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SlideDeck {
    pub title: String,
    pub size: SlideSize,
    pub slides: Vec<Slide>,
    pub next_id: u64,
}

impl Default for SlideDeck {
    fn default() -> Self {
        let mut deck = Self {
            title: "Untitled presentation".to_string(),
            size: SlideSize::default(),
            slides: Vec::new(),
            next_id: 1,
        };
        let id = deck.alloc_id();
        deck.slides.push(Slide::blank(id));
        deck
    }
}

impl SlideDeck {
    pub fn blank() -> Self {
        Self::default()
    }

    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_id.max(1);
        self.next_id = id.saturating_add(1);
        id
    }

    pub fn slide(&self, index: usize) -> Option<&Slide> {
        self.slides.get(index)
    }

    pub fn slide_mut(&mut self, index: usize) -> Option<&mut Slide> {
        self.slides.get_mut(index)
    }

    pub fn repair_ids(&mut self) {
        let mut next = self.next_id.max(1);
        for slide in &mut self.slides {
            if slide.id == 0 {
                slide.id = next;
                next = next.saturating_add(1);
            } else {
                next = next.max(slide.id.saturating_add(1));
            }
            for element in &mut slide.elements {
                if element.id == 0 {
                    element.id = next;
                    next = next.saturating_add(1);
                } else {
                    next = next.max(element.id.saturating_add(1));
                }
            }
        }
        self.next_id = next;
        if self.slides.is_empty() {
            let id = self.alloc_id();
            self.slides.push(Slide::blank(id));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_refs_round_trip() {
        for (col, row) in [(0, 0), (25, 9), (26, 0), (701, 123)] {
            let reference = cell_ref(col, row);
            assert_eq!(parse_cell_ref(&reference), Some((col, row)));
        }
    }

    #[test]
    fn style_range_splits_runs() {
        let mut runs = vec![InlineRun::plain("hello world")];
        apply_style_to_runs(
            &mut runs,
            6..11,
            &StylePatch {
                bold: Some(true),
                ..Default::default()
            },
        );
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].text, "hello ");
        assert_eq!(runs[1].text, "world");
        assert!(runs[1].style.bold);
    }

    #[test]
    fn insert_and_delete_row_shift_sparse_cells() {
        let mut sheet = Sheet::new("Sheet1");
        sheet.set_input((0, 0), "a");
        sheet.set_input((0, 2), "c");
        sheet.insert_row(1);
        assert_eq!(
            sheet.cell((0, 2)).map(|c| c.input.as_str()),
            Some("c")
        );
        sheet.delete_row(1);
        assert_eq!(
            sheet.cell((0, 2)).map(|c| c.input.as_str()),
            Some("c")
        );
    }
}
