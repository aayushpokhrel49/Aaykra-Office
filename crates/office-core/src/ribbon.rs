//! Declarative ribbon model rendered by `office-ui`.
//!
//! Editors never draw their own toolbars. The workspace builds a `RibbonSpec`
//! for the active document and `office-ui` renders it. Every button stores an
//! action constructor, so clicking dispatches exactly the same GPUI action as
//! the corresponding keyboard shortcut.

use gpui::Action;

/// An icon identifier resolved by `office-ui`'s embedded SVG set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RibbonIcon(&'static str);

impl RibbonIcon {
    pub const fn new(name: &'static str) -> Self {
        Self(name)
    }

    pub fn name(self) -> &'static str {
        self.0
    }

    pub const NEW: Self = Self("new");
    pub const OPEN: Self = Self("open");
    pub const SAVE: Self = Self("save");
    pub const EXPORT: Self = Self("export");
    pub const UNDO: Self = Self("undo");
    pub const REDO: Self = Self("redo");
    pub const CUT: Self = Self("cut");
    pub const COPY: Self = Self("copy");
    pub const PASTE: Self = Self("paste");
    pub const BOLD: Self = Self("bold");
    pub const ITALIC: Self = Self("italic");
    pub const UNDERLINE: Self = Self("underline");
    pub const STRIKE: Self = Self("strike");
    pub const ALIGN_LEFT: Self = Self("align-left");
    pub const ALIGN_CENTER: Self = Self("align-center");
    pub const ALIGN_RIGHT: Self = Self("align-right");
    pub const ALIGN_JUSTIFY: Self = Self("align-justify");
    pub const BULLETS: Self = Self("bullets");
    pub const NUMBERED: Self = Self("numbered");
    pub const HEADING: Self = Self("heading");
    pub const FONT_UP: Self = Self("font-up");
    pub const FONT_DOWN: Self = Self("font-down");
    pub const HIGHLIGHT: Self = Self("highlight");
    pub const CLEAR: Self = Self("clear");
    pub const TABLE: Self = Self("table");
    pub const IMAGE: Self = Self("image");
    pub const TEXT_BOX: Self = Self("text-box");
    pub const SHAPE: Self = Self("shape");
    pub const LINE: Self = Self("line");
    pub const PAGE: Self = Self("page");
    pub const ROWS: Self = Self("rows");
    pub const COLUMNS: Self = Self("columns");
    pub const TRASH: Self = Self("trash");
    pub const SORT_ASC: Self = Self("sort-asc");
    pub const SORT_DESC: Self = Self("sort-desc");
    pub const CURRENCY: Self = Self("currency");
    pub const PERCENT: Self = Self("percent");
    pub const NUMBER: Self = Self("number");
    pub const GRID: Self = Self("grid");
    pub const MERGE: Self = Self("merge");
    pub const SPLIT: Self = Self("split");
    pub const REDACT: Self = Self("redact");
    pub const SIGNATURE: Self = Self("signature");
    pub const ZOOM_IN: Self = Self("zoom-in");
    pub const ZOOM_OUT: Self = Self("zoom-out");
    pub const FIT_PAGE: Self = Self("fit-page");
    pub const FIT_WIDTH: Self = Self("fit-width");
    pub const SIDEBAR: Self = Self("sidebar");
    pub const SPLIT_VIEW: Self = Self("split-view");
    pub const THEME: Self = Self("theme");
    pub const ADD_SLIDE: Self = Self("add-slide");
    pub const DUPLICATE: Self = Self("duplicate");
    pub const BRING_FORWARD: Self = Self("bring-forward");
    pub const SEND_BACKWARD: Self = Self("send-backward");
    pub const ROTATE: Self = Self("rotate");
    pub const PLUS: Self = Self("plus");
    pub const CLOSE: Self = Self("close");
    pub const PIN: Self = Self("pin");
    pub const SEARCH: Self = Self("search");
    pub const FOLDER: Self = Self("folder");
    pub const FILE: Self = Self("file");
    pub const HOME: Self = Self("home");
    pub const FUNCTION: Self = Self("function");
    pub const SETTINGS: Self = Self("settings");
    pub const CHECK: Self = Self("check");
    pub const WARNING: Self = Self("warning");
    pub const INFO: Self = Self("info");
    pub const EYE: Self = Self("eye");
    pub const LOCK: Self = Self("lock");
    pub const DOWNLOAD: Self = Self("download");
    pub const UPLOAD: Self = Self("upload");
    pub const CHEVRON_LEFT: Self = Self("chevron-left");
    pub const CHEVRON_RIGHT: Self = Self("chevron-right");
    pub const CHEVRON_DOWN: Self = Self("chevron-down");
    pub const MORE: Self = Self("more");
    pub const PRESENT: Self = Self("present");
    pub const PRINT: Self = Self("print");
    pub const FIND: Self = Self("find");
    pub const LINK: Self = Self("link");
    pub const COMMENT: Self = Self("comment");
    pub const PALETTE: Self = Self("palette");
    pub const BORDER: Self = Self("border");
    pub const FILL: Self = Self("fill");
    pub const ARROW_UP: Self = Self("arrow-up");
    pub const ARROW_DOWN: Self = Self("arrow-down");
    pub const ARROW_LEFT: Self = Self("arrow-left");
    pub const ARROW_RIGHT: Self = Self("arrow-right");
    pub const SELECT: Self = Self("select");
    pub const TEXT: Self = Self("text");
    pub const HIGHLIGHT_TOOL: Self = Self("highlight-tool");
    pub const SPLIT_PDF: Self = Self("split-pdf");
    pub const MERGE_PDF: Self = Self("merge-pdf");
}

/// One ribbon control. `action` is a function pointer so the spec stays
/// lightweight and `Clone`; invoking it boxes a fresh action value.
#[derive(Clone)]
pub struct RibbonButton {
    pub id: &'static str,
    pub label: &'static str,
    pub icon: RibbonIcon,
    pub tooltip: &'static str,
    pub shortcut: Option<&'static str>,
    pub toggled: bool,
    pub enabled: bool,
    pub action: fn() -> Box<dyn Action>,
}

impl RibbonButton {
    pub fn new(
        id: &'static str,
        label: &'static str,
        icon: RibbonIcon,
        tooltip: &'static str,
        shortcut: Option<&'static str>,
        action: fn() -> Box<dyn Action>,
    ) -> Self {
        Self {
            id,
            label,
            icon,
            tooltip,
            shortcut,
            toggled: false,
            enabled: true,
            action,
        }
    }

    pub fn toggled(mut self, toggled: bool) -> Self {
        self.toggled = toggled;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

#[derive(Clone)]
pub struct RibbonGroup {
    pub label: &'static str,
    pub buttons: Vec<RibbonButton>,
}

impl RibbonGroup {
    pub fn new(label: &'static str, buttons: Vec<RibbonButton>) -> Self {
        Self { label, buttons }
    }
}

#[derive(Clone)]
pub struct RibbonTab {
    pub id: &'static str,
    pub label: &'static str,
    pub groups: Vec<RibbonGroup>,
}

impl RibbonTab {
    pub fn new(id: &'static str, label: &'static str, groups: Vec<RibbonGroup>) -> Self {
        Self { id, label, groups }
    }
}

#[derive(Clone, Default)]
pub struct RibbonSpec {
    pub tabs: Vec<RibbonTab>,
}

impl RibbonSpec {
    pub fn new(tabs: Vec<RibbonTab>) -> Self {
        Self { tabs }
    }

    pub fn empty() -> Self {
        Self { tabs: Vec::new() }
    }

    pub fn tab(&self, index: usize) -> Option<&RibbonTab> {
        self.tabs.get(index)
    }

    pub fn active(&self, index: usize) -> Option<&RibbonTab> {
        self.tabs.get(index).or_else(|| self.tabs.first())
    }
}

#[derive(Clone, Default)]
pub struct StatusSpec {
    pub primary: String,
    pub secondary: String,
    pub zoom_percent: u32,
    pub show_zoom: bool,
}
