//! editor-pdf — PDF viewer with annotations and non-destructive save.

mod editor;
mod actions;

pub use editor::PdfEditor;
pub use editor::{PdfEditorState, PdfEditorConfig, PdfTool, PdfEditorModel};