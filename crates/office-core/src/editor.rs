//! Editor-facing contracts shared by the desktop workspace shell.

use std::path::PathBuf;

use gpui::{App, FocusHandle, Window};

use crate::format::DocKind;
use crate::theme::Theme;

impl DocKind {
    pub fn accent(self, theme: &Theme) -> gpui::Hsla {
        match self {
            Self::Writer => theme.accent_writer,
            Self::Calc => theme.accent_calc,
            Self::Slides => theme.accent_slides,
            Self::Pdf => theme.accent_pdf,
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

    fn request_focus(&self, window: &mut Window, _cx: &mut App) {
        window.focus(&self.focus_handle());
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
