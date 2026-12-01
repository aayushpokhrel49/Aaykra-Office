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
    pub viewport_size: DocSize,
}

impl PdfEditorModel {
    pub fn new(document: PdfDocument) -> Self {
        Self {
            document,
            annotations: Vec::new(),
            current_page: 0,
            zoom: 1.0,
            scroll_offset: DocPoint::new(0.0, 0.0),
            viewport_size: DocSize::new(800.0, 600.0),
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

/// Snapshot of the editor state for rendering. Contains only the data needed for painting.
#[derive(Clone)]
pub struct PdfViewSnapshot {
    pub document: PdfDocument,
    pub annotations: Vec<PdfAnnotation>,
    pub current_page: usize,
    pub zoom: f32,
    pub scroll_offset: DocPoint,
    pub tool: PdfTool,
    pub active_highlight: Option<(DocPoint, DocRect)>,
    pub active_ink: Option<Vec<DocPoint>>,
    pub pending_note: Option<DocPoint>,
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
                RibbonTab::new("home", "Home", vec![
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
                ),
                // View tab
                RibbonTab::new("view", "View", vec![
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
                ),
                // Annotations tab
                RibbonTab::new("annotations", "Annotations", vec![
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
                ),
            ],
        }
    }
}

impl Render for PdfEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Update viewport size in state
        self.state.update(cx, |state, cx| {
            state.model.viewport_size = DocSize::new(
                f32::from(window.bounds().size.width),
                f32::from(window.bounds().size.height),
            );
        });
        let state = self.state.read(cx);
        let theme = office_ui::active_theme(cx);

        // Build a snapshot for rendering
        let snapshot = PdfViewSnapshot {
            document: state.model.document.clone(),
            annotations: state.model.annotations.clone(),
            current_page: state.model.current_page,
            zoom: state.model.zoom,
            scroll_offset: state.model.scroll_offset,
            tool: state.tool,
            active_highlight: state.active_highlight,
            active_ink: state.active_ink.clone(),
            pending_note: state.pending_note,
        };

        div()
            .id("pdf-editor")
            .flex()
            .flex_col()
            .size_full()
            .bg(theme.bg_app)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(|this, _: &NextPage, _, cx| { this.next_page(cx); }))
            .on_action(cx.listener(|this, _: &PrevPage, _, cx| { this.prev_page(cx); }))
            .on_action(cx.listener(|this, _: &FirstPage, _, cx| { this.first_page(cx); }))
            .on_action(cx.listener(|this, _: &LastPage, _, cx| { this.last_page(cx); }))
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| { this.zoom_in(cx); }))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| { this.zoom_out(cx); }))
            .on_action(cx.listener(|this, _: &ZoomReset, _, cx| { this.zoom_reset(cx); }))
            .on_action(cx.listener(|this, _: &ZoomFitPage, _, cx| { this.zoom_fit_page(cx); }))
            .on_action(cx.listener(|this, _: &ZoomFitWidth, _, cx| { this.zoom_fit_width(cx); }))
            .on_action(cx.listener(|this, _: &ToolSelect, _, cx| { this.set_tool(PdfTool::Select, cx); }))
            .on_action(cx.listener(|this, _: &ToolPan, _, cx| { this.set_tool(PdfTool::Pan, cx); }))
            .on_action(cx.listener(|this, _: &ToolHighlight, _, cx| { this.set_tool(PdfTool::Highlight, cx); }))
            .on_action(cx.listener(|this, _: &ToolInk, _, cx| { this.set_tool(PdfTool::Ink, cx); }))
            .on_action(cx.listener(|this, _: &ToolNote, _, cx| { this.set_tool(PdfTool::Note, cx); }))
            .on_action(cx.listener(|this, _: &ToolTextSelect, _, cx| { this.set_tool(PdfTool::TextSelect, cx); }))
            .on_action(cx.listener(|this, _: &AddHighlight, _, cx| {}))
            .on_action(cx.listener(|this, _: &AddInk, _, cx| {}))
            .on_action(cx.listener(|this, _: &AddNote, _, cx| {}))
            .on_action(cx.listener(|this, _: &DeleteAnnotation, _, cx| { this.delete_selected_annotation(cx); }))
            .on_action(cx.listener(|this, _: &ClearAnnotations, _, cx| { this.clear_annotations(cx); }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| { this.toggle_sidebar(cx); }))
            .on_action(cx.listener(|this, _: &RotateLeft, _, cx| { this.rotate_page(-90, cx); }))
            .on_action(cx.listener(|this, _: &RotateRight, _, cx| { this.rotate_page(90, cx); }))
            .on_action(cx.listener(|this, _: &Save, _, cx| { this.save(cx); }))
            .on_action(cx.listener(|this, _: &SaveAs, _, cx| { this.save_as(cx); }))
            .on_action(cx.listener(|this, _: &core_actions::Undo, _, _| { this.undo(); }))
            .on_action(cx.listener(|this, _: &core_actions::Redo, _, _| { this.redo(); }))
            .on_action(cx.listener(|this, _: &core_actions::Copy, _, cx| { this.copy(cx); }))
            .child(
                div().h(px(38.0)).bg(theme.bg_ribbon),
            )
            .child(
                div()
                    .h(px(76.0))
                    .bg(theme.bg_ribbon)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_4()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme.text_primary)
                                    .child("PDF Editor"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.text_muted)
                                    .child("Ribbon placeholder"),
                            ),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .relative()
                    .overflow_hidden()
                    .bg(theme.bg_canvas_backdrop)
                    .child(
                        div()
                            .relative()
                            .size_full()
                            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
                            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
                            .on_mouse_move(cx.listener(Self::on_mouse_move))
                            .on_scroll_wheel(cx.listener(Self::on_scroll_wheel))
                            .child(
                                gpui::canvas(
                                    move |_, _, _| {
                                        // Setup function - return snapshot for paint function
                                        snapshot.clone()
                                    },
                                    move |bounds, paint_data, window, cx| {
                                        // Paint function
                                        let snapshot = paint_data;
                                        draw_page_viewport_from_snapshot(window, &snapshot, bounds, cx);
                                    },
                                )
                                .size_full()
                            ),
                    ),
            )
            .child(
                div()
                    .h(px(26.0))
                    .bg(theme.bg_ribbon)
                    .border_t(px(1.0))
                    .border_color(theme.border_subtle)
                    .child(status_bar(
                        &office_core::StatusSpec {
                            primary: format!(
                                "Page {} of {}  •  {}%",
                                state.model.current_page + 1,
                                state.page_count(),
                                (state.model.zoom * 100.0) as u32
                            ),
                            secondary: "".to_string(),
                            zoom_percent: (state.model.zoom * 100.0) as u32,
                            show_zoom: true,
                        },
                        office_core::DocKind::Pdf,
                        &theme,
                    )),
            )
    }
}

/// Draw the page viewport from a snapshot.
fn draw_page_viewport_from_snapshot(
    window: &mut gpui::Window,
    snapshot: &PdfViewSnapshot,
    bounds: gpui::Bounds<gpui::Pixels>,
    cx: &mut gpui::App,
) {
    use gpui::{quad, Corners, Edges, BorderStyle, px, point, size, rgb, transparent_black};

    let Some(page) = snapshot.document.page(snapshot.current_page) else {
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

    let page_width_px = page.width * snapshot.zoom;
    let page_height_px = page.height * snapshot.zoom;
    let page_x = bounds.left() + px((f32::from(bounds.size.width) - page_width_px) / 2.0 - snapshot.scroll_offset.x);
    let page_y = bounds.top() + px((f32::from(bounds.size.height) - page_height_px) / 2.0 - snapshot.scroll_offset.y);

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
    for annotation in &snapshot.annotations {
        if annotation.page() == snapshot.current_page {
            draw_annotation_overlay(window, annotation, snapshot.zoom, page_height_px, page_x, page_y);
        }
    }

    // Draw active tool preview
    draw_tool_preview(window, snapshot, page_x, page_y, page_height_px);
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
                window.paint_quad(gpui::quad(
                    gpui::Bounds::new(point(x, y), size(w, h)),
                    Corners::default(),
                    highlight_color,
                    Edges::default(),
                    transparent_black(),
                    gpui::BorderStyle::Solid,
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
            window.paint_quad(gpui::quad(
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
                gpui::BorderStyle::Solid,
            ));
        }
    }
}

fn draw_tool_preview(
    window: &mut gpui::Window,
    snapshot: &PdfViewSnapshot,
    page_x: gpui::Pixels,
    page_y: gpui::Pixels,
    page_height_px: f32,
) {
    use gpui::{PathBuilder, quad, Corners, Edges, BorderStyle, px, point, size, rgb, hsla};

    if let Some((start, rect)) = snapshot.active_highlight {
        let highlight_color = hsla(1.0, 1.0, 0.0, 1.0);
        let x = page_x + px(rect.x * snapshot.zoom);
        let y = page_y + px(page_height_px - rect.bottom() * snapshot.zoom);
        let w = px(rect.width * snapshot.zoom);
        let h = px(rect.height * snapshot.zoom);
        window.paint_quad(gpui::quad(
            gpui::Bounds::new(point(x, y), size(w, h)),
            Corners::default(),
            highlight_color,
            Edges::all(px(1.0)),
            hsla(1.0, 0.78, 0.0, 1.0),
            gpui::BorderStyle::Dashed,
        ));
    }

    if let Some(points) = &snapshot.active_ink {
        if points.len() >= 2 {
            let mut builder = PathBuilder::stroke(px(2.0));
            for (i, p) in points.iter().enumerate() {
                let x = page_x + px(p.x * snapshot.zoom);
                let y = page_y + px(page_height_px - p.y * snapshot.zoom);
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

    if let Some(pos) = snapshot.pending_note {
        let x = page_x + px(pos.x * snapshot.zoom);
        let y = page_y + px(page_height_px - pos.y * snapshot.zoom);
        let w = px(18.0 * snapshot.zoom);
        let h = px(18.0 * snapshot.zoom);
        window.paint_quad(gpui::quad(
            gpui::Bounds::new(point(x, y), size(w, h)),
            Corners::default(),
            hsla(1.0, 1.0, 0.0, 1.0),
            Edges::all(px(2.0)),
            hsla(0.0, 0.0, 0.0, 1.0),
            gpui::BorderStyle::Dashed,
        ));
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

impl PdfEditor {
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
            "1" if is_ctrl => self.zoom_fit_page(cx),
            "2" if is_ctrl => self.zoom_fit_width(cx),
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

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mut editor = self.state.update(cx);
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
        let mut editor = self.state.update(cx);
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
        let mut editor = self.state.update(cx);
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
        let mut editor = self.state.update(cx);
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
        let mut editor = self.state.update(cx);
        cx.notify();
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

    fn zoom_fit_page(&self, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            let viewport_size = state.model.viewport_size;
            state.set_zoom_fit_page(viewport_size);
            cx.notify();
        });
    }

    fn zoom_fit_width(&self, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            state.set_zoom_fit_width(state.model.viewport_size.width);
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