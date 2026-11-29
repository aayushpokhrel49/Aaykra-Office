//! Editor-facing contracts shared by the workspace shell.

use std::path::{Path, PathBuf};

use gpui::{App, FocusHandle, Window};

use crate::theme::Theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DocKind {
    Writer,
    Calc,
    Slides,
    Pdf,
}

impl DocKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Writer => "Writer",
            Self::Calc => "Calc",
            Self::Slides => "Slides",
            Self::Pdf => "PDF Studio",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Writer => "DOC",
            Self::Calc => "XLS",
            Self::Slides => "PPT",
            Self::Pdf => "PDF",
        }
    }

    pub fn default_extension(self) -> &'static str {
        match self {
            Self::Writer => "docx",
            Self::Calc => "xlsx",
            Self::Slides => "pptx",
            Self::Pdf => "pdf",
        }
    }

    pub fn default_format(self) -> FileFormat {
        match self {
            Self::Writer => FileFormat::Docx,
            Self::Calc => FileFormat::Xlsx,
            Self::Slides => FileFormat::Pptx,
            Self::Pdf => FileFormat::Pdf,
        }
    }

    pub fn accent(self, theme: &Theme) -> gpui::Hsla {
        match self {
            Self::Writer => theme.accent_writer,
            Self::Calc => theme.accent_calc,
            Self::Slides => theme.accent_slides,
            Self::Pdf => theme.accent_pdf,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileFormat {
    Docx,
    Markdown,
    Text,
    Xlsx,
    Csv,
    Pptx,
    Pdf,
}

impl FileFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Docx => "docx",
            Self::Markdown => "md",
            Self::Text => "txt",
            Self::Xlsx => "xlsx",
            Self::Csv => "csv",
            Self::Pptx => "pptx",
            Self::Pdf => "pdf",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Docx => "Word document",
            Self::Markdown => "Markdown",
            Self::Text => "Plain text",
            Self::Xlsx => "Excel workbook",
            Self::Csv => "CSV spreadsheet",
            Self::Pptx => "PowerPoint presentation",
            Self::Pdf => "PDF document",
        }
    }

    pub fn from_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        match extension.as_str() {
            "docx" => Some(Self::Docx),
            "md" | "markdown" => Some(Self::Markdown),
            "txt" => Some(Self::Text),
            "xlsx" => Some(Self::Xlsx),
            "csv" => Some(Self::Csv),
            "pptx" => Some(Self::Pptx),
            "pdf" => Some(Self::Pdf),
            _ => None,
        }
    }

    pub fn supports(self, kind: DocKind) -> bool {
        match kind {
            DocKind::Writer => matches!(self, Self::Docx | Self::Markdown | Self::Text | Self::Pdf),
            DocKind::Calc => matches!(self, Self::Xlsx | Self::Csv | Self::Pdf),
            DocKind::Slides => matches!(self, Self::Pptx | Self::Pdf),
            DocKind::Pdf => matches!(self, Self::Pdf),
        }
    }

    pub fn is_export_only(self, kind: DocKind) -> bool {
        self == Self::Pdf && kind != DocKind::Pdf
    }

    pub fn filter_extensions(kind: DocKind) -> &'static [&'static str] {
        match kind {
            DocKind::Writer => &["docx", "md", "txt", "pdf"],
            DocKind::Calc => &["xlsx", "csv", "pdf"],
            DocKind::Slides => &["pptx", "pdf"],
            DocKind::Pdf => &["pdf"],
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct EditorStats {
    /// Example: `Page 2 of 14 · 1,420 words`
    pub primary: String,
    /// Example: `Saved to ~/Documents/notes.docx`
    pub secondary: String,
    pub zoom_percent: u32,
}

impl EditorStats {
    pub fn new(primary: impl Into<String>, secondary: impl Into<String>, zoom: f32) -> Self {
        Self {
            primary: primary.into(),
            secondary: secondary.into(),
            zoom_percent: (zoom * 100.0).round().clamp(10.0, 800.0) as u32,
        }
    }
}

/// The contract every document editor implements.
///
/// Deliberately object safe: the workspace stores heterogeneous editors and
/// only needs metadata plus undo/redo and focus access through this trait.
/// Editor-specific mutations are handled by typed action listeners inside each
/// editor entity.
pub trait EditorView {
    fn kind(&self) -> DocKind;
    fn title(&self) -> String;
    fn is_dirty(&self) -> bool;
    fn mark_clean(&mut self);
    fn file_path(&self) -> Option<PathBuf>;
    fn set_file_path(&mut self, path: Option<PathBuf>);
    fn can_undo(&self) -> bool;
    fn can_redo(&self) -> bool;
    fn undo(&mut self) -> bool;
    fn redo(&mut self) -> bool;
    fn stats(&self) -> EditorStats;
    fn focus_handle(&self) -> FocusHandle;

    fn request_focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus_handle());
        cx.notify();
    }

    fn has_sidebar(&self) -> bool {
        true
    }

    fn sidebar_title(&self) -> &'static str {
        match self.kind() {
            DocKind::Writer => "Document outline",
            DocKind::Calc => "Sheets & ranges",
            DocKind::Slides => "Slides",
            DocKind::Pdf => "Pages",
        }
    }

    /// A short, human-readable description of the current selection, shown in
    /// the status bar.
    fn selection_summary(&self) -> String {
        String::new()
    }
}
