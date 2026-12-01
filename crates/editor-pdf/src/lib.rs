//! editor-pdf — PDF viewer with annotations and non-destructive save.

mod editor;
mod render;
mod sidebar;
mod state;
mod thumbnail;
mod actions;

pub use editor::PdfEditor;
pub use state::{PdfEditorState, PdfEditorConfig};
pub use render::{PageTextureCache, CacheKey, zoom_bucket, font_for_face};