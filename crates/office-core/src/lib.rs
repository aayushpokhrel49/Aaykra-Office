//! Shared foundation for Aaykra Office.
//!
//! This crate owns the document data models, the reversible command history,
//! the global action vocabulary, shared editor traits, and the semantic theme.
//! It deliberately has no knowledge of any individual editor crate.

pub mod actions;
pub mod color;
pub mod document;
pub mod editor;
pub mod history;
pub mod ribbon;
pub mod theme;
pub mod toast;

pub use actions::*;
pub use color::DocColor;
pub use document::*;
pub use editor::{DocKind, EditorStats, EditorView, FileFormat};
pub use history::{Command, CommandHistory};
pub use ribbon::{
    RibbonButton, RibbonGroup, RibbonIcon, RibbonSpec, RibbonTab, StatusSpec,
};
pub use theme::{Theme, ThemeMode};
pub use toast::{Toast, ToastKind};

/// The visual density of the application. Kept in one place so every pane
/// shares the same chrome measurements.
pub mod metrics {
    use gpui::px;

    pub const TAB_BAR_HEIGHT: f32 = 38.0;
    pub const RIBBON_HEIGHT: f32 = 76.0;
    pub const RIBBON_STRIP_HEIGHT: f32 = 28.0;
    pub const RIBBON_TOOL_HEIGHT: f32 = 48.0;
    pub const STATUS_BAR_HEIGHT: f32 = 26.0;
    pub const SIDEBAR_DEFAULT_WIDTH: f32 = 220.0;
    pub const SASH_WIDTH: f32 = 4.0;

    pub fn tab_bar() -> gpui::Pixels {
        px(TAB_BAR_HEIGHT)
    }
    pub fn ribbon() -> gpui::Pixels {
        px(RIBBON_HEIGHT)
    }
    pub fn ribbon_strip() -> gpui::Pixels {
        px(RIBBON_STRIP_HEIGHT)
    }
    pub fn ribbon_tools() -> gpui::Pixels {
        px(RIBBON_TOOL_HEIGHT)
    }
    pub fn status_bar() -> gpui::Pixels {
        px(STATUS_BAR_HEIGHT)
    }
    pub fn sash() -> gpui::Pixels {
        px(SASH_WIDTH)
    }
}
