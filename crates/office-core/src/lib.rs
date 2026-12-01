//! Shared foundation for Aaykra Office.
//!
//! This crate owns the document data models, the reversible command history,
//! the global action vocabulary, shared editor traits, and the semantic theme.
//! It deliberately has no knowledge of any individual editor crate.

pub mod color;
pub mod document;
pub mod format;
pub mod history;
pub mod toast;

#[cfg(feature = "gpui")]
pub mod actions;
#[cfg(feature = "gpui")]
pub mod editor;
#[cfg(feature = "gpui")]
pub mod ribbon;
#[cfg(feature = "gpui")]
pub mod theme;

pub use color::DocColor;
pub use document::*;
pub use format::{DocKind, FileFormat};
pub use history::{Command, CommandHistory};
pub use toast::{Toast, ToastKind};

#[cfg(feature = "gpui")]
pub use actions::*;
#[cfg(feature = "gpui")]
pub use editor::{EditorStats, EditorView};
#[cfg(feature = "gpui")]
pub use ribbon::{
    RibbonButton, RibbonGroup, RibbonIcon, RibbonSpec, RibbonTab, StatusSpec,
};
#[cfg(feature = "gpui")]
pub use theme::{Theme, ThemeMode};

/// The visual density of the application. Kept in one place so every pane
/// shares the same chrome measurements.
#[cfg(feature = "gpui")]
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
