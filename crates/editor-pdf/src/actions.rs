//! PDF editor specific actions.

use gpui::actions;

actions!(pdf_editor, [
    // Navigation
    NextPage,
    PrevPage,
    FirstPage,
    LastPage,
    GoToPage,

    // Zoom
    ZoomIn,
    ZoomOut,
    ZoomReset,
    ZoomFitPage,
    ZoomFitWidth,

    // Tools
    ToolSelect,
    ToolPan,
    ToolHighlight,
    ToolInk,
    ToolNote,
    ToolTextSelect,

    // Annotations
    AddHighlight,
    AddInk,
    AddNote,
    DeleteAnnotation,
    ClearAnnotations,

    // File
    Save,
    SaveAs,
    ExportPdf,
    Print,

    // View
    ToggleSidebar,
    ToggleThumbnails,
    ToggleAnnotations,
    EnterFullscreen,
    ExitFullscreen,

    // Editing
    Copy,
    SelectAll,
    DeselectAll,
    Find,
    FindNext,
    FindPrev,

    // Page operations
    RotateLeft,
    RotateRight,
    DeletePage,
    InsertPage,
    ExtractPages,
]);