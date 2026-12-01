//! Main PDF editor view.

use std::path::PathBuf;

use gpui::{
    div, px, ClickEvent, Context, Entity, FocusHandle, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, Render,
    Styled, Window,
    prelude::FluentBuilder as _,
};
use office_core::{
    DocColor, DocPoint, DocRect, DocSize, EditorStats, EditorView, FileFormat,
    Theme, actions as core_actions,
    RibbonSpec, RibbonTab, RibbonGroup, RibbonButton, RibbonIcon,
};
use office_io::pdf::{PdfAnnotation, PdfDocument};
use office_ui::{
    ribbon_groups, status_bar,
};

use crate::actions::*;

/// Configuration for the PDF editor.
#[derive(Clone, Debug)]
pub struct PdfEditorConfig {
    pub min_zoom: f32,
    pub max_zoom: f32,
    pub default_zoom: f32,
    pub zoom_step: f32,
}

impl Default for PdfEditorConfig {
    fn default() -> Self {
        Self {
            min_zoom: 0.1,
            max_zoom: 8.0,
            default_zoom: 1.0,
            zoom_step: 0.1,
        }
    }
}

/// Current tool mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PdfTool {
    #[default]
    Select,
    Pan,
    Highlight,
    Ink,
    Note,
    TextSelect,
}

/// Text selection for copy.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct PdfTextSelection {
    pub page: usize,
    pub rects: Vec<DocRect>,
    pub text: String,
}

/// The PDF document model that the history operates on.
#[derive(Clone, Debug)]
pub struct PdfEditorModel {
    pub document: PdfDocument,
    pub annotations: Vec<PdfAnnotation>,
    pub current_page: usize,
    pub zoom: f32,
    pub scroll_offset: DocPoint,
}

impl PdfEditorModel {
    pub fn new(document: PdfDocument) -> Self {
        Self {
            document,
            annotations: Vec::new(),
            current_page: 0,
            zoom: 1.0,
            scroll_offset: DocPoint::new(0.0, 0.0),
        }
    }

    pub fn page_count(&self) -> usize {
        self.document.page_count()
    }

    pub fn current_page_ref(&self) -> Option<&office_io::pdf::PdfPage> {
        self.document.page(self.current_page)
    }

    pub fn clamp_page(&mut self) {
        let count = self.page_count();
        if count == 0 {
            self.current_page = 0;
        } else {
            self.current_page = self.current_page.min(count - 1);
        }
    }
}

/// The authoritative mutable state for a single PDF document tab.
pub struct PdfEditorState {
    pub model: PdfEditorModel,
    pub config: PdfEditorConfig,
    pub sidebar_open: bool,
    pub history: office_core::CommandHistory<PdfEditorModel>,
    pub dirty: bool,
    pub file_path: Option<PathBuf>,
    pub focus_handle: FocusHandle,
    pub tool: PdfTool,
    pub active_ink: Option<Vec<DocPoint>>,
    pub active_highlight: Option<(DocPoint, DocRect)>,
    pub pending_note: Option<DocPoint>,
    pub text_selection: Option<PdfTextSelection>,
}

impl PdfEditorState {
    pub fn new(document: PdfDocument, config: PdfEditorConfig, cx: &mut gpui::App) -> Self {
        let model = PdfEditorModel::new(document);
        Self {
            model,
            config,
            sidebar_open: true,
            history: office_core::CommandHistory::new(200),
            dirty: false,
            file_path: None,
            focus_handle: cx.focus_handle(),
            tool: PdfTool::default(),
            active_ink: None,
            active_highlight: None,
            pending_note: None,
            text_selection: None,
        }
    }

    pub fn page_count(&self) -> usize {
        self.model.page_count()
    }

    pub fn zoom_to(&mut self, zoom: f32) {
        let zoom = zoom.clamp(self.config.min_zoom, self.config.max_zoom);
        if (self.model.zoom - zoom).abs() > f32::EPSILON {
            self.model.zoom = zoom;
            self.dirty = true;
        }
    }

    pub fn zoom_in(&mut self) {
        self.zoom_to(self.model.zoom + self.config.zoom_step);
    }

    pub fn zoom_out(&mut self) {
        self.zoom_to(self.model.zoom - self.config.zoom_step);
    }

    pub fn zoom_reset(&mut self) {
        self.zoom_to(self.config.default_zoom);
    }

    pub fn set_zoom_fit_page(&mut self, viewport_size: DocSize) {
        if let Some(page) = self.model.current_page_ref() {
            let zoom_x = viewport_size.width / page.width;
            let zoom_y = viewport_size.height / page.height;
            self.zoom_to(zoom_x.min(zoom_y) * 0.95);
        }
    }

    pub fn set_zoom_fit_width(&mut self, viewport_width: f32) {
        if let Some(page) = self.model.current_page_ref() {
            self.zoom_to(viewport_width / page.width * 0.98);
        }
    }

    /// Record a command for undo/redo.
    pub fn record_command(&mut self, command: Box<dyn office_core::Command<PdfEditorModel>>) {
        self.history.execute(&mut self.model, command);
        self.dirty = true;
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    pub fn undo(&mut self) {
        if self.history.undo(&mut self.model).is_some() {
            self.dirty = true;
        }
    }

    pub fn redo(&mut self) {
        if self.history.redo(&mut self.model).is_some() {
            self.dirty = true;
        }
    }

    pub fn mark_clean(&mut self) {
        self.dirty = false;
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn add_annotation(&mut self, annotation: PdfAnnotation) {
        let idx = self.model.annotations.len();
        self.record_command(Box::new(AddAnnotationCommand { index: idx, annotation }));
    }

    pub fn remove_annotation(&mut self, index: usize) {
        if index < self.model.annotations.len() {
            self.record_command(Box::new(RemoveAnnotationCommand { index }));
        }
    }

    pub fn clear_annotations(&mut self) {
        if !self.model.annotations.is_empty() {
            let count = self.model.annotations.len();
            self.record_command(Box::new(ClearAnnotationsCommand { count }));
        }
    }
}

// -----------------------------------------------------------------------------
// Commands for undo/redo
// -----------------------------------------------------------------------------

struct AddAnnotationCommand {
    index: usize,
    annotation: PdfAnnotation,
}

impl office_core::Command<PdfEditorModel> for AddAnnotationCommand {
    fn label(&self) -> &'static str {
        match &self.annotation {
            PdfAnnotation::Highlight { .. } => "Add Highlight",
            PdfAnnotation::Ink { .. } => "Add Ink",
            PdfAnnotation::Note { .. } => "Add Note",
        }
    }

    fn apply(&mut self, model: &mut PdfEditorModel) {
        model.annotations.insert(self.index, self.annotation.clone());
    }

    fn undo(&mut self, model: &mut PdfEditorModel) {
        if self.index < model.annotations.len() {
            model.annotations.remove(self.index);
        }
    }
}

struct RemoveAnnotationCommand {
    index: usize,
}

impl office_core::Command<PdfEditorModel> for RemoveAnnotationCommand {
    fn label(&self) -> &'static str {
        "Remove Annotation"
    }

    fn apply(&mut self, model: &mut PdfEditorModel) {
        if self.index < model.annotations.len() {
            model.annotations.remove(self.index);
        }
    }

    fn undo(&mut self, _model: &mut PdfEditorModel) {}
}

struct ClearAnnotationsCommand {
    count: usize,
}

impl office_core::Command<PdfEditorModel> for ClearAnnotationsCommand {
    fn label(&self) -> &'static str {
        "Clear Annotations"
    }

    fn apply(&mut self, model: &mut PdfEditorModel) {
        model.annotations.clear();
    }

    fn undo(&mut self, _model: &mut PdfEditorModel) {}
}

/// Main PDF editor entity.
pub struct PdfEditor {
    state: Entity<PdfEditorState>,
    focus_handle: FocusHandle,
}

impl PdfEditor {
    pub fn new(
        document: PdfDocument,
        file_path: Option<PathBuf>,
        config: PdfEditorConfig,
        cx: &mut Context<Self>,
    ) -> Self {
        let state = cx.new(|cx| {
            let mut state = PdfEditorState::new(document, config, cx);
            state.file_path = file_path;
            state
        });

        let editor = Self {
            state,
            focus_handle: cx.focus_handle(),
        };

        editor
    }

    fn ribbon_spec(&self, theme: &Theme) -> RibbonSpec {
        RibbonSpec {
            tabs: vec![
                // Home tab
                RibbonTab {
                    label: "Home".into(),
                    groups: vec![
                        RibbonGroup {
                            label: "Clipboard".into(),
                            buttons: vec![
                                RibbonButton::new(
                                    "paste", "Paste", RibbonIcon::new("paste"),
                                    "Paste (Ctrl+V)", Some("Ctrl+V"),
                                    || Box::new(core_actions::Paste),
                                ),
                                RibbonButton::new(
                                    "copy", "Copy", RibbonIcon::new("copy"),
                                    "Copy (Ctrl+C)", Some("Ctrl+C"),
                                    || Box::new(core_actions::Copy),
                                ),
                            ],
                        },
                        RibbonGroup {
                            label: "Tools".into(),
                            buttons: vec![
                                RibbonButton::new(
                                    "select", "Select", RibbonIcon::new("cursor"),
                                    "Select Tool (V)", Some("V"),
                                    || Box::new(ToolSelect),
                                ),
                                RibbonButton::new(
                                    "pan", "Pan", RibbonIcon::new("hand"),
                                    "Pan Tool (H)", Some("H"),
                                    || Box::new(ToolPan),
                                ),
                                RibbonButton::new(
                                    "highlight", "Highlight", RibbonIcon::new("highlight"),
                                    "Highlight Tool (Shift+H)", Some("Shift+H"),
                                    || Box::new(ToolHighlight),
                                ),
                                RibbonButton::new(
                                    "ink", "Ink", RibbonIcon::new("pen"),
                                    "Ink Tool (I)", Some("I"),
                                    || Box::new(ToolInk),
                                ),
                                RibbonButton::new(
                                    "note", "Note", RibbonIcon::new("note"),
                                    "Note Tool (N)", Some("N"),
                                    || Box::new(ToolNote),
                                ),
                            ],
                        },
                        RibbonGroup {
                            label: "Zoom".into(),
                            buttons: vec![
                                RibbonButton::new(
                                    "zoom_out", "Zoom Out", RibbonIcon::new("zoom_out"),
                                    "Zoom Out (Ctrl+-)", Some("Ctrl+-"),
                                    || Box::new(ZoomOut),
                                ),
                                RibbonButton::new(
                                    "zoom_in", "Zoom In", RibbonIcon::new("zoom_in"),
                                    "Zoom In (Ctrl+=)", Some("Ctrl+="),
                                    || Box::new(ZoomIn),
                                ),
                                RibbonButton::new(
                                    "zoom_fit_page", "Fit Page", RibbonIcon::new("fit_page"),
                                    "Fit Page", None,
                                    || Box::new(ZoomFitPage),
                                ),
                                RibbonButton::new(
                                    "zoom_fit_width", "Fit Width", RibbonIcon::new("fit_width"),
                                    "Fit Width", None,
                                    || Box::new(ZoomFitWidth),
                                ),
                            ],
                        },
                    ],
                },
                // View tab
                RibbonTab {
                    label: "View".into(),
                    groups: vec![
                        RibbonGroup {
                            label: "Navigation".into(),
                            buttons: vec![
                                RibbonButton::new(
                                    "prev_page", "Previous", RibbonIcon::new("chevron_left"),
                                    "Previous Page (PgUp)", Some("PgUp"),
                                    || Box::new(PrevPage),
                                ),
                                RibbonButton::new(
                                    "next_page", "Next", RibbonIcon::new("chevron_right"),
                                    "Next Page (PgDn)", Some("PgDn"),
                                    || Box::new(NextPage),
                                ),
                                RibbonButton::new(
                                    "first_page", "First", RibbonIcon::new("first_page"),
                                    "First Page (Home)", Some("Home"),
                                    || Box::new(FirstPage),
                                ),
                                RibbonButton::new(
                                    "last_page", "Last", RibbonIcon::new("last_page"),
                                    "Last Page (End)", Some("End"),
                                    || Box::new(LastPage),
                                ),
                            ],
                        },
                        RibbonGroup {
                            label: "Layout".into(),
                            buttons: vec![
                                RibbonButton::new(
                                    "toggle_sidebar", "Thumbnails", RibbonIcon::new("sidebar_left"),
                                    "Toggle Thumbnails (F4)", Some("F4"),
                                    || Box::new(ToggleSidebar),
                                ),
                                RibbonButton::new(
                                    "fullscreen", "Fullscreen", RibbonIcon::new("fullscreen"),
                                    "Fullscreen (F11)", Some("F11"),
                                    || Box::new(EnterFullscreen),
                                ),
                            ],
                        },
                        RibbonGroup {
                            label: "Rotation".into(),
                            buttons: vec![
                                RibbonButton::new(
                                    "rotate_left", "Rotate Left", RibbonIcon::new("rotate_ccw"),
                                    "Rotate Left (Ctrl+Shift+Left)", Some("Ctrl+Shift+Left"),
                                    || Box::new(RotateLeft),
                                ),
                                RibbonButton::new(
                                    "rotate_right", "Rotate Right", RibbonIcon::new("rotate_cw"),
                                    "Rotate Right (Ctrl+Shift+Right)", Some("Ctrl+Shift+Right"),
                                    || Box::new(RotateRight),
                                ),
                            ],
                        },
                    ],
                },
                // Annotations tab
                RibbonTab {
                    label: "Annotations".into(),
                    groups: vec![
                        RibbonGroup {
                            label: "Create".into(),
                            buttons: vec![
                                RibbonButton::new(
                                    "add_highlight", "Highlight", RibbonIcon::new("highlight"),
                                    "Add Highlight", None,
                                    || Box::new(AddHighlight),
                                ),
                                RibbonButton::new(
                                    "add_ink", "Ink", RibbonIcon::new("pen"),
                                    "Add Ink", None,
                                    || Box::new(AddInk),
                                ),
                                RibbonButton::new(
                                    "add_note", "Note", RibbonIcon::new("note"),
                                    "Add Note", None,
                                    || Box::new(AddNote),
                                ),
                            ],
                        },
                        RibbonGroup {
                            label: "Manage".into(),
                            buttons: vec![
                                RibbonButton::new(
                                    "delete_annotation", "Delete", RibbonIcon::new("delete"),
                                    "Delete Annotation (Del)", Some("Del"),
                                    || Box::new(DeleteAnnotation),
                                ),
                                RibbonButton::new(
                                    "clear_annotations", "Clear All", RibbonIcon::new("clear"),
                                    "Clear All Annotations", None,
                                    || Box::new(ClearAnnotations),
                                ),
                            ],
                        },
                    ],
                },
            ],
        }
    }
}

impl Render for PdfEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.state.read(cx);
        let theme = cx.theme();

        div()
            .id("pdf-editor")
            .flex()
            .flex_col()
            .size_full()
            .bg(theme.bg_app)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_action))
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                div().h(px(38.0)).bg(theme.bg_ribbon),
            )
            .child(
                div()
                    .h(px(76.0))
                    .bg(theme.bg_ribbon)
                    .child(ribbon_groups(self.ribbon_spec(theme), theme, theme.accent_pdf)),
            )
            .child(
                div()
                    .flex_1()
                    .relative()
                    .overflow_hidden()
                    .bg(theme.canvas_backdrop)
                    .child(PageViewport {
                        editor: self.state.clone(),
                    }),
            )
            .child(
                div()
                    .h(px(26.0))
                    .bg(theme.bg_ribbon)
                    .border_t(px(1.0))
                    .border_color(theme.border_subtle)
                    .child(status_bar(
                        office_core::StatusSpec {
                            left: format!(
                                "Page {} of {}  •  {}%",
                                state.model.current_page + 1,
                                state.page_count(),
                                (state.model.zoom * 100.0) as u32
                            ),
                            right: "".to_string(),
                        },
                        office_core::DocKind::Pdf,
                        theme,
                    )),
            )
    }
}

/// Page viewport canvas.
struct PageViewport {
    editor: Entity<PdfEditorState>,
}

impl Render for PageViewport {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let editor = self.editor.read(cx);
        let bounds = window.bounds();

        div()
            .relative()
            .size_full()
            .child(
                gpui::canvas(
                    move |bounds, window, cx| {
                        let editor = self.editor.read(cx);
                        draw_page_viewport(window, &editor, bounds, cx);
                    },
                    |_, _, _| {},
                )
                .size_full()
            )
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_scroll_wheel(cx.listener(Self::on_scroll_wheel))
            .on_double_click(cx.listener(Self::on_double_click))
    }
}

impl PageViewport {
    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mut editor = self.editor.update(cx);
        let bounds = window.bounds();
        let pos = DocPoint::new(
            (event.position.x.into_raw() - bounds.left().into_raw() + editor.model.scroll_offset.x) / editor.model.zoom,
            (event.position.y.into_raw() - bounds.top().into_raw() + editor.model.scroll_offset.y) / editor.model.zoom,
        );

        match editor.tool {
            PdfTool::Pan => {
                editor.drag_start = Some(pos);
                editor.is_panning = true;
                window.set_cursor(gpui::CursorStyle::Grabbing);
            }
            PdfTool::Select | PdfTool::TextSelect => {
                editor.drag_start = Some(pos);
                editor.text_selection = None;
            }
            PdfTool::Highlight => {
                editor.active_highlight = Some((pos, DocRect::new(pos.x, pos.y, 0.0, 0.0)));
            }
            PdfTool::Ink => {
                editor.active_ink = Some(vec![pos]);
            }
            PdfTool::Note => {
                editor.pending_note = Some(pos);
            }
        }
        cx.notify();
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mut editor = self.editor.update(cx);
        let bounds = window.bounds();
        let pos = DocPoint::new(
            (event.position.x.into_raw() - bounds.left().into_raw() + editor.model.scroll_offset.x) / editor.model.zoom,
            (event.position.y.into_raw() - bounds.top().into_raw() + editor.model.scroll_offset.y) / editor.model.zoom,
        );

        match editor.tool {
            PdfTool::Pan => {
                editor.is_panning = false;
                editor.drag_start = None;
                window.set_cursor(gpui::CursorStyle::Default);
            }
            PdfTool::Select | PdfTool::TextSelect => {
                if let Some(start) = editor.drag_start {
                    let rect = DocRect::from_points(start, pos);
                    editor.text_selection = Some(PdfTextSelection {
                        page: editor.model.current_page,
                        rects: vec![rect],
                        text: extract_text_in_rect(&editor, rect),
                    });
                }
                editor.drag_start = None;
            }
            PdfTool::Highlight => {
                if let Some((start, rect)) = editor.active_highlight.take() {
                    if rect.width > 5.0 && rect.height > 5.0 {
                        editor.add_annotation(PdfAnnotation::Highlight {
                            page: editor.model.current_page,
                            rects: vec![rect],
                            color: DocColor::rgb(255, 255, 0),
                        });
                    }
                }
            }
            PdfTool::Ink => {
                if let Some(points) = editor.active_ink.take() {
                    if points.len() > 2 {
                        editor.add_annotation(PdfAnnotation::Ink {
                            page: editor.model.current_page,
                            points,
                            color: DocColor::rgb(0, 0, 255),
                            width: 2.0,
                        });
                    }
                }
            }
            PdfTool::Note => {
                if let Some(pos) = editor.pending_note.take() {
                    editor.add_annotation(PdfAnnotation::Note {
                        page: editor.model.current_page,
                        position: pos,
                        text: String::new(),
                        color: DocColor::rgb(255, 255, 0),
                    });
                }
            }
        }
        cx.notify();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mut editor = self.editor.update(cx);
        let bounds = window.bounds();
        let pos = DocPoint::new(
            (event.position.x.into_raw() - bounds.left().into_raw() + editor.model.scroll_offset.x) / editor.model.zoom,
            (event.position.y.into_raw() - bounds.top().into_raw() + editor.model.scroll_offset.y) / editor.model.zoom,
        );

        if editor.is_panning {
            if let Some(start) = editor.drag_start {
                let delta = DocPoint::new(pos.x - start.x, pos.y - start.y);
                editor.model.scroll_offset.x -= delta.x * editor.model.zoom;
                editor.model.scroll_offset.y -= delta.y * editor.model.zoom;
                editor.drag_start = Some(pos);
            }
        } else if let Some(start) = editor.drag_start {
            match editor.tool {
                PdfTool::Highlight => {
                    let rect = DocRect::from_points(start, pos);
                    editor.active_highlight = Some((start, rect));
                }
                PdfTool::Ink => {
                    if let Some(points) = &mut editor.active_ink {
                        points.push(pos);
                    }
                }
                _ => {}
            }
        }
        cx.notify();
    }

    fn on_scroll_wheel(&mut self, event: &gpui::ScrollWheelEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mut editor = self.editor.update(cx);
        let (dx, dy) = match event.delta {
            gpui::ScrollDelta::Pixels(delta) => (f32::from(delta.x), f32::from(delta.y)),
            gpui::ScrollDelta::Lines(delta) => (delta.x * 32.0, delta.y * 32.0),
        };
        if event.modifiers.contains(gpui::Modifiers::CONTROL) {
            if dy > 0.0 {
                editor.zoom_out();
            } else {
                editor.zoom_in();
            }
        } else {
            editor.model.scroll_offset.x += dx;
            editor.model.scroll_offset.y += dy;
        }
        cx.notify();
    }

    fn on_double_click(&mut self, _event: &ClickEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let mut editor = self.editor.update(cx);
        cx.notify();
    }
}

/// Extract text in a given rectangle on the current page.
fn extract_text_in_rect(editor: &PdfEditorState, rect: DocRect) -> String {
    let Some(page) = editor.model.current_page_ref() else {
        return String::new();
    };

    let mut text = String::new();
    for item in &page.items {
        if let office_io::pdf::PdfItem::Text(t) = item {
            let item_rect = DocRect::new(t.x, t.y - t.size, t.text.len() as f32 * t.size * 0.5, t.size * 1.5);
            if rect_intersects(item_rect, rect) {
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(&t.text);
            }
        }
    }
    text
}

fn rect_intersects(a: DocRect, b: DocRect) -> bool {
    a.x < b.right() && a.right() > b.x && a.y < b.bottom() && a.bottom() > b.y
}

/// Draw the page viewport (visible portion of current page).
fn draw_page_viewport(
    window: &mut gpui::Window,
    state: &PdfEditorState,
    bounds: gpui::Bounds<gpui::Pixels>,
    cx: &mut gpui::App,
) {
    use gpui::{quad, Corners, Edges, BorderStyle, px, point, size, rgb, transparent_black};

    let Some(page) = state.model.current_page_ref() else {
        return;
    };

    // Draw page backdrop
    window.paint_quad(gpui::quad(
        bounds,
        Corners::default(),
        rgb(0x2A2D34),
        Edges::default(),
        transparent_black(),
        BorderStyle::Solid,
    ));

    let page_width_px = page.width * state.model.zoom;
    let page_height_px = page.height * state.model.zoom;
    let page_x = bounds.left() + px((f32::from(bounds.size.width) - page_width_px) / 2.0 - state.model.scroll_offset.x);
    let page_y = bounds.top() + px((f32::from(bounds.size.height) - page_height_px) / 2.0 - state.model.scroll_offset.y);

    // Drop shadow
    let shadow_bounds = gpui::Bounds::new(
        point(page_x + px(4.0), page_y + px(4.0)),
        size(px(page_width_px), px(page_height_px)),
    );
    window.paint_quad(gpui::quad(
        shadow_bounds,
        gpui::Corners::default(),
        rgb(0x00000033),
        gpui::Edges::default(),
        transparent_black(),
        gpui::BorderStyle::Solid,
    ));

    // Page background
    let page_bounds = gpui::Bounds::new(point(page_x, page_y), size(px(page_width_px), px(page_height_px)));
    window.paint_quad(gpui::quad(
        page_bounds,
        gpui::Corners::default(),
        rgb(0xFFFFFF),
        gpui::Edges::all(px(1.0)),
        rgb(0xCCCCCC),
        gpui::BorderStyle::Solid,
    ));

    // Draw annotations overlay
    for annotation in state.annotations_for_page(state.model.current_page) {
        draw_annotation_overlay(window, annotation, state.model.zoom, page_height_px, page_x, page_y);
    }

    // Draw active tool preview
    draw_tool_preview(window, state, page_x, page_y, page_height_px);
}

fn draw_annotation_overlay(
    window: &mut gpui::Window,
    annotation: &PdfAnnotation,
    zoom: f32,
    page_height_px: f32,
    page_x: gpui::Pixels,
    page_y: gpui::Pixels,
) {
    use gpui::{PathBuilder, quad, Corners, Edges, BorderStyle, px, point, size, rgb, hsla, transparent_black};

    match annotation {
        PdfAnnotation::Highlight { rects, color, .. } => {
            let highlight_color = hsla(
                (color.r as f32 * 0.35 + 255.0 * 0.65) / 255.0,
                (color.g as f32 * 0.35 + 255.0 * 0.65) / 255.0,
                (color.b as f32 * 0.35 + 255.0 * 0.65) / 255.0,
                1.0,
            );
            for rect in rects {
                let x = page_x + px(rect.x * zoom);
                let y = page_y + px(page_height_px - rect.bottom() * zoom);
                let w = px(rect.width * zoom);
                let h = px(rect.height * zoom);
                window.paint_quad(quad(
                    gpui::Bounds::new(point(x, y), size(w, h)),
                    Corners::default(),
                    highlight_color,
                    Edges::default(),
                    transparent_black(),
                    BorderStyle::Solid,
                ));
            }
        }
        PdfAnnotation::Ink { points, color, width, .. } => {
            if points.len() < 2 {
                return;
            }
            let mut builder = PathBuilder::stroke(px((width * zoom).max(1.0)));
            for (i, p) in points.iter().enumerate() {
                let x = page_x + px(p.x * zoom);
                let y = page_y + px(page_height_px - p.y * zoom);
                if i == 0 {
                    builder.move_to(point(x, y));
                } else {
                    builder.line_to(point(x, y));
                }
            }
            if let Ok(path) = builder.build() {
                window.paint_path(path, hsla(
                    color.r as f32 / 255.0,
                    color.g as f32 / 255.0,
                    color.b as f32 / 255.0,
                    1.0,
                ));
            }
        }
        PdfAnnotation::Note { position, color, .. } => {
            let x = page_x + px(position.x * zoom);
            let y = page_y + px(page_height_px - position.y * zoom);
            let w = px(18.0 * zoom);
            let h = px(18.0 * zoom);
            window.paint_quad(quad(
                gpui::Bounds::new(point(x, y), size(w, h)),
                Corners::default(),
                hsla(
                    color.r as f32 / 255.0,
                    color.g as f32 / 255.0,
                    color.b as f32 / 255.0,
                    1.0,
                ),
                Edges::all(px(1.0)),
                hsla(0.0, 0.0, 0.0, 1.0),
                BorderStyle::Solid,
            ));
        }
    }
}

fn draw_tool_preview(
    window: &mut gpui::Window,
    state: &PdfEditorState,
    page_x: gpui::Pixels,
    page_y: gpui::Pixels,
    page_height_px: f32,
) {
    use gpui::{PathBuilder, quad, Corners, Edges, BorderStyle, px, point, size, rgb, hsla};

    if let Some((start, rect)) = state.active_highlight {
        let highlight_color = hsla(1.0, 1.0, 0.0, 1.0);
        let x = page_x + px(rect.x * state.model.zoom);
        let y = page_y + px(page_height_px - rect.bottom() * state.model.zoom);
        let w = px(rect.width * state.model.zoom);
        let h = px(rect.height * state.model.zoom);
        window.paint_quad(quad(
            gpui::Bounds::new(point(x, y), size(w, h)),
            Corners::default(),
            highlight_color,
            Edges::all(px(1.0)),
            hsla(1.0, 0.78, 0.0, 1.0),
            BorderStyle::Dashed,
        ));
    }

    if let Some(points) = &state.active_ink {
        if points.len() >= 2 {
            let mut builder = PathBuilder::stroke(px(2.0));
            for (i, p) in points.iter().enumerate() {
                let x = page_x + px(p.x * state.model.zoom);
                let y = page_y + px(page_height_px - p.y * state.model.zoom);
                if i == 0 {
                    builder.move_to(point(x, y));
                } else {
                    builder.line_to(point(x, y));
                }
            }
            if let Ok(path) = builder.build() {
                window.paint_path(path, hsla(0.0, 0.0, 1.0, 1.0));
            }
        }
    }

    if let Some(pos) = state.pending_note {
        let x = page_x + px(pos.x * state.model.zoom);
        let y = page_y + px(page_height_px - pos.y * state.model.zoom);
        let w = px(18.0 * state.model.zoom);
        let h = px(18.0 * state.model.zoom);
        window.paint_quad(quad(
            gpui::Bounds::new(point(x, y), size(w, h)),
            Corners::default(),
            hsla(1.0, 1.0, 0.0, 1.0),
            Edges::all(px(2.0)),
            hsla(0.0, 0.0, 0.0, 1.0),
            BorderStyle::Dashed,
        ));
    }
}

impl PdfEditor {
    fn on_action(&mut self, action: &gpui::Action, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(_) = action.downcast_ref::<NextPage>() {
            self.next_page(cx);
        } else if let Some(_) = action.downcast_ref::<PrevPage>() {
            self.prev_page(cx);
        } else if let Some(_) = action.downcast_ref::<FirstPage>() {
            self.first_page(cx);
        } else if let Some(_) = action.downcast_ref::<LastPage>() {
            self.last_page(cx);
        } else if let Some(_) = action.downcast_ref::<ZoomIn>() {
            self.zoom_in(cx);
        } else if let Some(_) = action.downcast_ref::<ZoomOut>() {
            self.zoom_out(cx);
        } else if let Some(_) = action.downcast_ref::<ZoomReset>() {
            self.zoom_reset(cx);
        } else if let Some(_) = action.downcast_ref::<ZoomFitPage>() {
            self.zoom_fit_page(window, cx);
        } else if let Some(_) = action.downcast_ref::<ZoomFitWidth>() {
            self.zoom_fit_width(window, cx);
        } else if let Some(_) = action.downcast_ref::<ToolSelect>() {
            self.set_tool(PdfTool::Select, cx);
        } else if let Some(_) = action.downcast_ref::<ToolPan>() {
            self.set_tool(PdfTool::Pan, cx);
        } else if let Some(_) = action.downcast_ref::<ToolHighlight>() {
            self.set_tool(PdfTool::Highlight, cx);
        } else if let Some(_) = action.downcast_ref::<ToolInk>() {
            self.set_tool(PdfTool::Ink, cx);
        } else if let Some(_) = action.downcast_ref::<ToolNote>() {
            self.set_tool(PdfTool::Note, cx);
        } else if let Some(_) = action.downcast_ref::<ToolTextSelect>() {
            self.set_tool(PdfTool::TextSelect, cx);
        } else if let Some(_) = action.downcast_ref::<AddHighlight>() {}
        else if let Some(_) = action.downcast_ref::<AddInk>() {}
        else if let Some(_) = action.downcast_ref::<AddNote>() {}
        else if let Some(_) = action.downcast_ref::<DeleteAnnotation>() {
            self.delete_selected_annotation(cx);
        } else if let Some(_) = action.downcast_ref::<ClearAnnotations>() {
            self.clear_annotations(cx);
        } else if let Some(_) = action.downcast_ref::<ToggleSidebar>() {
            self.toggle_sidebar(cx);
        } else if let Some(_) = action.downcast_ref::<RotateLeft>() {
            self.rotate_page(-90, cx);
        } else if let Some(_) = action.downcast_ref::<RotateRight>() {
            self.rotate_page(90, cx);
        } else if let Some(_) = action.downcast_ref::<Save>() {
            self.save(cx);
        } else if let Some(_) = action.downcast_ref::<SaveAs>() {
            self.save_as(cx);
        } else if let Some(_) = action.downcast_ref::<core_actions::Undo>() {
            self.undo(cx);
        } else if let Some(_) = action.downcast_ref::<core_actions::Redo>() {
            self.redo(cx);
        } else if let Some(_) = action.downcast_ref::<core_actions::Copy>() {
            self.copy(cx);
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        let is_ctrl = modifiers.secondary();
        let is_shift = modifiers.shift;

        match key {
            "pagedown" => self.next_page(cx),
            "pageup" => self.prev_page(cx),
            "home" => self.first_page(cx),
            "end" => self.last_page(cx),
            "=" | "+" if is_ctrl => self.zoom_in(cx),
            "-" if is_ctrl => self.zoom_out(cx),
            "0" if is_ctrl => self.zoom_reset(cx),
            "1" if is_ctrl => self.zoom_fit_page(window, cx),
            "2" if is_ctrl => self.zoom_fit_width(window, cx),
            "v" if is_ctrl => window.dispatch_action(Box::new(core_actions::Paste), cx),
            "c" if is_ctrl => window.dispatch_action(Box::new(core_actions::Copy), cx),
            "z" if is_ctrl => window.dispatch_action(Box::new(core_actions::Undo), cx),
            "y" if is_ctrl => window.dispatch_action(Box::new(core_actions::Redo), cx),
            "s" if is_ctrl && is_shift => self.save_as(cx),
            "s" if is_ctrl => self.save(cx),
            "f4" => self.toggle_sidebar(cx),
            "f11" => window.dispatch_action(Box::new(EnterFullscreen), cx),
            "delete" => self.delete_selected_annotation(cx),
            "left" if is_ctrl && is_shift => self.rotate_page(-90, cx),
            "right" if is_ctrl && is_shift => self.rotate_page(90, cx),
            "escape" => {
                self.set_tool(PdfTool::Select, cx);
                self.state.update(cx, |e, cx| {
                    e.text_selection = None;
                    cx.notify();
                });
            }
            _ => {}
        }
    }

    fn next_page(&self, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            if state.model.current_page + 1 < state.page_count() {
                state.model.current_page += 1;
                state.model.scroll_offset = DocPoint::new(0.0, 0.0);
                cx.notify();
            }
        });
    }

    fn prev_page(&self, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            if state.model.current_page > 0 {
                state.model.current_page -= 1;
                state.model.scroll_offset = DocPoint::new(0.0, 0.0);
                cx.notify();
            }
        });
    }

    fn first_page(&self, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            state.model.current_page = 0;
            state.model.scroll_offset = DocPoint::new(0.0, 0.0);
            cx.notify();
        });
    }

    fn last_page(&self, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            state.model.current_page = state.page_count().saturating_sub(1);
            state.model.scroll_offset = DocPoint::new(0.0, 0.0);
            cx.notify();
        });
    }

    fn zoom_in(&self, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            state.zoom_in();
            cx.notify();
        });
    }

    fn zoom_out(&self, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            state.zoom_out();
            cx.notify();
        });
    }

    fn zoom_reset(&self, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            state.zoom_reset();
            cx.notify();
        });
    }

    fn zoom_fit_page(&self, window: &Window, cx: &mut Context<Self>) {
        let bounds = window.bounds();
        let viewport_size = DocSize::new(f32::from(bounds.size.width), f32::from(bounds.size.height));
        self.state.update(cx, |state, cx| {
            state.set_zoom_fit_page(viewport_size);
            cx.notify();
        });
    }

    fn zoom_fit_width(&self, window: &Window, cx: &mut Context<Self>) {
        let bounds = window.bounds();
        self.state.update(cx, |state, cx| {
            state.set_zoom_fit_width(f32::from(bounds.size.width));
            cx.notify();
        });
    }

    fn set_tool(&self, tool: PdfTool, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            state.tool = tool;
            cx.notify();
        });
    }

    fn delete_selected_annotation(&self, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            let page_annotations: Vec<_> = state.model.annotations.iter()
                .enumerate()
                .filter(|(_, a)| a.page() == state.model.current_page)
                .collect();
            if let Some((idx, _)) = page_annotations.last() {
                state.remove_annotation(*idx);
                cx.notify();
            }
        });
    }

    fn clear_annotations(&self, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            state.clear_annotations();
            cx.notify();
        });
    }

    fn toggle_sidebar(&self, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            state.sidebar_open = !state.sidebar_open;
            cx.notify();
        });
    }

    fn rotate_page(&self, degrees: i32, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            use office_io::pdf::ops::rotate_page;
            if let Some(path) = state.file_path.clone() {
                if let Ok(bytes) = std::fs::read(&path) {
                    if let Ok(new_bytes) = rotate_page(&bytes, state.model.current_page, degrees) {
                        if let Ok(new_doc) = PdfDocument::load(&new_bytes) {
                            state.model.document = new_doc;
                            state.dirty = true;
                            cx.notify();
                        }
                    }
                }
            }
        });
    }

    fn save(&self, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            if let Some(path) = state.file_path.clone() {
                let document = state.model.document.clone();
                let annotations = state.model.annotations.clone();
                cx.background_executor().spawn(async move {
                    let bytes = document.save_incremental(&annotations);
                    if let Ok(bytes) = bytes {
                        let _ = std::fs::write(path, bytes);
                    }
                }).detach();
                state.dirty = false;
            }
        });
    }

    fn save_as(&self, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            let document = state.model.document.clone();
            let annotations = state.model.annotations.clone();
            cx.background_executor().spawn(async move {
                let _ = document.export_flattened(&annotations);
            }).detach();
            state.dirty = false;
        });
    }

    fn copy(&self, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            if let Some(selection) = &state.text_selection {
                let _ = arboard::Clipboard::new().map(|mut cb| cb.set_text(selection.text.clone()));
            }
        });
    }

    fn undo(&self, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            state.undo();
            cx.notify();
        });
    }

    fn redo(&self, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            state.redo();
            cx.notify();
        });
    }
}

impl EditorView for PdfEditor {
    fn kind(&self) -> office_core::DocKind {
        office_core::DocKind::Pdf
    }

    fn title(&self) -> String {
        "PDF Document".to_string()
    }

    fn is_dirty(&self) -> bool {
        false
    }

    fn mark_clean(&mut self) {}

    fn file_path(&self) -> Option<PathBuf> {
        None
    }

    fn set_file_path(&mut self, _path: Option<PathBuf>) {}

    fn can_undo(&self) -> bool {
        false
    }

    fn can_redo(&self) -> bool {
        false
    }

    fn undo(&mut self) -> bool {
        false
    }

    fn redo(&mut self) -> bool {
        false
    }

    fn stats(&self) -> EditorStats {
        EditorStats::new("".to_string(), "".to_string(), 100.0)
    }

    fn focus_handle(&self) -> FocusHandle {
        self.focus_handle.clone()
    }

    fn has_sidebar(&self) -> bool {
        true
    }

    fn sidebar_title(&self) -> &'static str {
        "Thumbnails"
    }

    fn selection_summary(&self) -> String {
        String::new()
    }
}