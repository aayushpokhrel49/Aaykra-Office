//! Main PDF editor view.

use std::path::PathBuf;

use gpui::{
    App, Context, FocusHandle, Focusable, IntoElement, KeyDownEvent, MouseButton, Render, Window,
    div, point, prelude::*, px, quad, size,
};
use office_core::{
    DocColor, DocPoint, DocRect, DocSize, EditorStats, EditorView,
    actions as core_actions, CommandHistory,
};
use office_io::pdf::{PdfAnnotation, PdfDocument};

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
    model: PdfEditorModel,
    config: PdfEditorConfig,
    history: CommandHistory<PdfEditorModel>,
    focus: FocusHandle,
    path: Option<PathBuf>,
    dirty: bool,
    sidebar: bool,
    tool: PdfTool,
    active_ink: Option<Vec<DocPoint>>,
    active_highlight: Option<(DocPoint, DocRect)>,
    pending_note: Option<DocPoint>,
    text_selection: Option<PdfTextSelection>,
}

impl PdfEditor {
    pub fn new(
        document: PdfDocument,
        path: Option<PathBuf>,
        config: PdfEditorConfig,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            model: PdfEditorModel::new(document),
            config,
            history: CommandHistory::new(200),
            focus: cx.focus_handle(),
            path,
            dirty: false,
            sidebar: true,
            tool: PdfTool::default(),
            active_ink: None,
            active_highlight: None,
            pending_note: None,
            text_selection: None,
        }
    }

    fn zoom_to(&mut self, zoom: f32) {
        let zoom = zoom.clamp(self.config.min_zoom, self.config.max_zoom);
        if (self.model.zoom - zoom).abs() > f32::EPSILON {
            self.model.zoom = zoom;
            self.dirty = true;
        }
    }

    fn zoom_fit_page(&mut self, viewport: DocSize) {
        if let Some(page) = self.model.current_page_ref() {
            let zx = viewport.width / page.width;
            let zy = viewport.height / page.height;
            self.zoom_to(zx.min(zy) * 0.95);
        }
    }

    fn zoom_fit_width(&mut self, width: f32) {
        if let Some(page) = self.model.current_page_ref() {
            self.zoom_to(width / page.width * 0.98);
        }
    }

    fn record_command(&mut self, command: Box<dyn office_core::Command<PdfEditorModel>>) {
        self.history.execute(&mut self.model, command);
        self.dirty = true;
    }

    fn add_annotation(&mut self, annotation: PdfAnnotation) {
        let idx = self.model.annotations.len();
        self.record_command(Box::new(AddAnnotationCommand { index: idx, annotation }));
    }

    fn undo(&mut self) -> bool {
        if self.history.undo(&mut self.model).is_some() {
            self.dirty = true;
            true
        } else {
            false
        }
    }

    fn redo(&mut self) -> bool {
        if self.history.redo(&mut self.model).is_some() {
            self.dirty = true;
            true
        } else {
            false
        }
    }

    fn on_mouse_down(
        &mut self,
        event: &gpui::MouseDownEvent,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        let bounds = window.bounds();
        let pos = DocPoint::new(
            (f32::from(event.position.x) - f32::from(bounds.left()) + self.model.scroll_offset.x)
                / self.model.zoom,
            (f32::from(event.position.y) - f32::from(bounds.top()) + self.model.scroll_offset.y)
                / self.model.zoom,
        );

        match self.tool {
            PdfTool::Pan => {
                self.pending_note = Some(pos);
                self.active_ink = None;
            }
            PdfTool::Select | PdfTool::TextSelect => {
                self.text_selection = None;
                self.pending_note = Some(pos);
            }
            PdfTool::Highlight => {
                self.active_highlight = Some((pos, DocRect::new(pos.x, pos.y, 0.0, 0.0)));
            }
            PdfTool::Ink => {
                self.active_ink = Some(vec![pos]);
            }
            PdfTool::Note => {
                self.pending_note = Some(pos);
            }
        }
        _cx.notify();
    }

    fn on_mouse_up(
        &mut self,
        event: &gpui::MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bounds = _window.bounds();
        let pos = DocPoint::new(
            (f32::from(event.position.x) - f32::from(bounds.left()) + self.model.scroll_offset.x)
                / self.model.zoom,
            (f32::from(event.position.y) - f32::from(bounds.top()) + self.model.scroll_offset.y)
                / self.model.zoom,
        );

        match self.tool {
            PdfTool::Highlight => {
                if let Some((_start, rect)) = self.active_highlight.take() {
                    if rect.width > 5.0 && rect.height > 5.0 {
                        self.add_annotation(PdfAnnotation::Highlight {
                            page: self.model.current_page,
                            rects: vec![rect],
                            color: DocColor::rgb(255, 255, 0),
                        });
                    }
                }
            }
            PdfTool::Ink => {
                if let Some(points) = self.active_ink.take() {
                    if points.len() > 2 {
                        self.add_annotation(PdfAnnotation::Ink {
                            page: self.model.current_page,
                            points,
                            color: DocColor::rgb(0, 0, 255),
                            width: 2.0,
                        });
                    }
                }
            }
            PdfTool::Note => {
                if let Some(pos) = self.pending_note.take() {
                    self.add_annotation(PdfAnnotation::Note {
                        page: self.model.current_page,
                        position: pos,
                        text: String::new(),
                        color: DocColor::rgb(255, 255, 0),
                    });
                }
            }
            PdfTool::Select | PdfTool::TextSelect => {
                if let Some(start) = self.pending_note.take() {
                    let rect = DocRect::new(
                        start.x.min(pos.x),
                        start.y.min(pos.y),
                        (pos.x - start.x).abs(),
                        (pos.y - start.y).abs(),
                    );
                    self.text_selection = Some(PdfTextSelection {
                        page: self.model.current_page,
                        rects: vec![rect],
                        text: self.extract_text_in_rect(rect),
                    });
                }
            }
            PdfTool::Pan => {}
        }
        cx.notify();
    }

    fn on_mouse_move(
        &mut self,
        event: &gpui::MouseMoveEvent,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        let bounds = window.bounds();
        let pos = DocPoint::new(
            (f32::from(event.position.x) - f32::from(bounds.left()) + self.model.scroll_offset.x)
                / self.model.zoom,
            (f32::from(event.position.y) - f32::from(bounds.top()) + self.model.scroll_offset.y)
                / self.model.zoom,
        );

        if let Some(start) = self.pending_note {
            match self.tool {
                PdfTool::Highlight => {
                    let rect = DocRect::new(
                        start.x.min(pos.x),
                        start.y.min(pos.y),
                        (pos.x - start.x).abs(),
                        (pos.y - start.y).abs(),
                    );
                    self.active_highlight = Some((start, rect));
                }
                PdfTool::Ink => {
                    if let Some(points) = &mut self.active_ink {
                        points.push(pos);
                    }
                }
                _ => {}
            }
        }
        _cx.notify();
    }

    fn on_scroll_wheel(
        &mut self,
        event: &gpui::ScrollWheelEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (dx, dy) = match event.delta {
            gpui::ScrollDelta::Pixels(delta) => (f32::from(delta.x), f32::from(delta.y)),
            gpui::ScrollDelta::Lines(delta) => (delta.x * 32.0, delta.y * 32.0),
        };
        if event.modifiers.secondary() {
            if dy > 0.0 {
                self.zoom_to(self.model.zoom - self.config.zoom_step);
            } else {
                self.zoom_to(self.model.zoom + self.config.zoom_step);
            }
        } else {
            self.model.scroll_offset.x += dx;
            self.model.scroll_offset.y += dy;
        }
        cx.notify();
    }

    fn extract_text_in_rect(&self, rect: DocRect) -> String {
        let Some(page) = self.model.current_page_ref() else {
            return String::new();
        };
        let mut text = String::new();
        for item in &page.items {
            if let office_io::pdf::PdfItem::Text(t) = item {
                let item_rect = DocRect::new(
                    t.x,
                    t.y - t.size,
                    t.text.len() as f32 * t.size * 0.5,
                    t.size * 1.5,
                );
                if item_rect.x < rect.right()
                    && item_rect.right() > rect.x
                    && item_rect.y < rect.bottom()
                    && item_rect.bottom() > rect.y
                {
                    if !text.is_empty() {
                        text.push(' ');
                    }
                    text.push_str(&t.text);
                }
            }
        }
        text
    }
}

impl Focusable for PdfEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EditorView for PdfEditor {
    fn kind(&self) -> office_core::DocKind {
        office_core::DocKind::Pdf
    }

    fn title(&self) -> String {
        self.path
            .as_ref()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str())
            .map(str::to_string)
            .unwrap_or_else(|| self.model.document.title.clone())
    }

    fn is_dirty(&self) -> bool {
        self.dirty
    }

    fn mark_clean(&mut self) {
        self.dirty = false;
    }

    fn file_path(&self) -> Option<PathBuf> {
        self.path.clone()
    }

    fn set_file_path(&mut self, path: Option<PathBuf>) {
        self.path = path;
        self.dirty = false;
    }

    fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    fn undo(&mut self) -> bool {
        PdfEditor::undo(self)
    }

    fn redo(&mut self) -> bool {
        PdfEditor::redo(self)
    }

    fn stats(&self) -> EditorStats {
        EditorStats::new(
            format!(
                "Page {} of {}",
                self.model.current_page + 1,
                self.model.page_count()
            ),
            self
                .path
                .as_ref()
                .map(|path| format!("Saved to {}", path.display()))
                .unwrap_or_else(|| "Not saved yet".to_string()),
            self.model.zoom,
        )
    }

    fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    fn has_sidebar(&self) -> bool {
        self.sidebar
    }

    fn sidebar_title(&self) -> &'static str {
        "Thumbnails"
    }

    fn selection_summary(&self) -> String {
        if let Some(selection) = &self.text_selection {
            format!("{} characters selected", selection.text.len())
        } else {
            String::new()
        }
    }
}

impl Render for PdfEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = office_ui::active_theme(cx);
        let page = self.model.current_page_ref().cloned();
        let page_count = self.model.page_count();
        let zoom = self.model.zoom;
        let scroll = self.model.scroll_offset;
        let annotations = self.model.annotations.clone();
        let current = self.model.current_page;
        let active_highlight = self.active_highlight;
        let active_ink = self.active_ink.clone();
        let pending_note = self.pending_note;

        div()
            .id("pdf-editor")
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.bg_surface)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(|this, _: &NextPage, _, cx| {
                if this.model.current_page + 1 < this.model.page_count() {
                    this.model.current_page += 1;
                    this.model.scroll_offset = DocPoint::new(0.0, 0.0);
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &PrevPage, _, cx| {
                if this.model.current_page > 0 {
                    this.model.current_page -= 1;
                    this.model.scroll_offset = DocPoint::new(0.0, 0.0);
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FirstPage, _, cx| {
                this.model.current_page = 0;
                this.model.scroll_offset = DocPoint::new(0.0, 0.0);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &LastPage, _, cx| {
                this.model.current_page = this.model.page_count().saturating_sub(1);
                this.model.scroll_offset = DocPoint::new(0.0, 0.0);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| {
                this.zoom_to(this.model.zoom + this.config.zoom_step);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| {
                this.zoom_to(this.model.zoom - this.config.zoom_step);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ZoomReset, _, cx| {
                this.zoom_to(this.config.default_zoom);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ZoomFitPage, window, cx| {
                let bounds = window.bounds();
                this.zoom_fit_page(DocSize::new(
                    f32::from(bounds.size.width),
                    f32::from(bounds.size.height),
                ));
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ZoomFitWidth, window, cx| {
                let bounds = window.bounds();
                this.zoom_fit_width(f32::from(bounds.size.width));
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToolSelect, _, cx| {
                this.tool = PdfTool::Select;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToolPan, _, cx| {
                this.tool = PdfTool::Pan;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToolHighlight, _, cx| {
                this.tool = PdfTool::Highlight;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToolInk, _, cx| {
                this.tool = PdfTool::Ink;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToolNote, _, cx| {
                this.tool = PdfTool::Note;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToolTextSelect, _, cx| {
                this.tool = PdfTool::TextSelect;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &DeleteAnnotation, _, cx| {
                let idx = this
                    .model
                    .annotations
                    .iter()
                    .enumerate()
                    .rev()
                    .find(|(_, a)| a.page() == this.model.current_page)
                    .map(|(i, _)| i);
                if let Some(i) = idx {
                    this.history
                        .execute(&mut this.model, Box::new(RemoveAnnotationCommand { index: i }));
                    this.dirty = true;
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ClearAnnotations, _, cx| {
                if !this.model.annotations.is_empty() {
                    let count = this.model.annotations.len();
                    this.history.execute(
                        &mut this.model,
                        Box::new(ClearAnnotationsCommand { count }),
                    );
                    this.dirty = true;
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.sidebar = !this.sidebar;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &RotateLeft, _, cx| {
                this.rotate_page(-90, cx);
            }))
            .on_action(cx.listener(|this, _: &RotateRight, _, cx| {
                this.rotate_page(90, cx);
            }))
            .on_action(cx.listener(|this, _: &Save, _, cx| {
                this.save(cx);
            }))
            .on_action(cx.listener(|this, _: &SaveAs, _, cx| {
                this.save_as(cx);
            }))
            .on_action(cx.listener(|this, _: &core_actions::Undo, _, cx| {
                this.undo();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &core_actions::Redo, _, cx| {
                this.redo();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &core_actions::Copy, _, cx| {
                if let Some(selection) = &this.text_selection {
                    let _ = arboard::Clipboard::new().map(|mut cb| {
                        cb.set_text(selection.text.clone())
                    });
                }
            }))
            .child(
                // Page viewport
                div()
                    .flex_1()
                    .relative()
                    .overflow_hidden()
                    .bg(theme.bg_canvas_backdrop)
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
                    .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
                    .on_mouse_move(cx.listener(Self::on_mouse_move))
                    .on_scroll_wheel(cx.listener(Self::on_scroll_wheel))
                    .child(
                        gpui::canvas(
                            move |_, _, _| {
                                (page.clone(), zoom, scroll, annotations.clone(), current, active_highlight, active_ink.clone(), pending_note)
                            },
                            move |bounds, paint, window, cx| {
                                let (page, zoom, scroll, annotations, current, hl, ink, note) = paint;
                                draw_page(window, bounds, cx, &page, zoom, scroll, &annotations, current, hl, ink, note);
                            },
                        )
                        .size_full(),
                    ),
            )
            .child(
                // Status strip
                div()
                    .h(px(26.0))
                    .bg(theme.bg_ribbon)
                    .border_t_1()
                    .border_color(theme.border_subtle)
                    .flex()
                    .items_center()
                    .px_3()
                    .text_size(px(11.0))
                    .text_color(theme.text_secondary)
                    .child(format!(
                        "Page {} of {}  ·  {:.0}%",
                        current + 1,
                        page_count,
                        zoom * 100.0
                    )),
            )
    }
}

impl PdfEditor {
    fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        let command = modifiers.secondary();
        let shift = modifiers.shift;

        match key {
            "pagedown" => {
                if self.model.current_page + 1 < self.model.page_count() {
                    self.model.current_page += 1;
                    self.model.scroll_offset = DocPoint::new(0.0, 0.0);
                }
            }
            "pageup" => {
                if self.model.current_page > 0 {
                    self.model.current_page -= 1;
                    self.model.scroll_offset = DocPoint::new(0.0, 0.0);
                }
            }
            "home" => {
                self.model.current_page = 0;
                self.model.scroll_offset = DocPoint::new(0.0, 0.0);
            }
            "end" => {
                self.model.current_page = self.model.page_count().saturating_sub(1);
                self.model.scroll_offset = DocPoint::new(0.0, 0.0);
            }
            "+" | "=" if command => self.zoom_to(self.model.zoom + self.config.zoom_step),
            "-" if command => self.zoom_to(self.model.zoom - self.config.zoom_step),
            "0" if command => self.zoom_to(self.config.default_zoom),
            "s" if command && shift => self.save_as(cx),
            "s" if command => self.save(cx),
            "delete" => {
                let idx = self
                    .model
                    .annotations
                    .iter()
                    .enumerate()
                    .rev()
                    .find(|(_, a)| a.page() == self.model.current_page)
                    .map(|(i, _)| i);
                if let Some(i) = idx {
                    self.history
                        .execute(&mut self.model, Box::new(RemoveAnnotationCommand { index: i }));
                    self.dirty = true;
                }
            }
            "escape" => {
                self.tool = PdfTool::Select;
                self.text_selection = None;
            }
            _ => {}
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn rotate_page(&mut self, degrees: i32, _cx: &mut Context<Self>) {
        use office_io::pdf::ops::rotate_page;
        if let Some(path) = self.path.clone() {
            if let Ok(bytes) = std::fs::read(&path) {
                if let Ok(new_bytes) = rotate_page(&bytes, self.model.current_page, degrees) {
                    if let Ok(new_doc) = PdfDocument::load(&new_bytes) {
                        self.model.document = new_doc;
                        self.dirty = true;
                    }
                }
            }
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.path.clone() {
            let document = self.model.document.clone();
            let annotations = self.model.annotations.clone();
            cx.background_executor().spawn(async move {
                if let Ok(bytes) = document.save_incremental(&annotations) {
                    let _ = std::fs::write(path, bytes);
                }
            })
            .detach();
            self.dirty = false;
        }
    }

    fn save_as(&mut self, cx: &mut Context<Self>) {
        let document = self.model.document.clone();
        let annotations = self.model.annotations.clone();
        cx.background_executor().spawn(async move {
            let _ = document.export_flattened(&annotations);
        })
        .detach();
        self.dirty = false;
    }
}

/// Draw the page viewport. Renders the display-list items as quads.
fn draw_page(
    window: &mut Window,
    bounds: gpui::Bounds<gpui::Pixels>,
    cx: &mut App,
    page: &Option<office_io::pdf::PdfPage>,
    zoom: f32,
    scroll: DocPoint,
    annotations: &[PdfAnnotation],
    current: usize,
    active_highlight: Option<(DocPoint, DocRect)>,
    active_ink: Option<Vec<DocPoint>>,
    pending_note: Option<DocPoint>,
) {
    use gpui::PathBuilder;

    // Backdrop
    window.paint_quad(quad(
        bounds,
        gpui::Corners::default(),
        gpui::hsla(0.0, 0.0, 0.16, 1.0),
        gpui::Edges::default(),
        gpui::transparent_black(),
        gpui::BorderStyle::Solid,
    ));

    let Some(page) = page else {
        return;
    };

    let pw = page.width * zoom;
    let ph = page.height * zoom;
    let px0 = bounds.left() + gpui::px((f32::from(bounds.size.width) - pw) / 2.0 - scroll.x);
    let py0 = bounds.top() + gpui::px((f32::from(bounds.size.height) - ph) / 2.0 - scroll.y);

    // Page shadow
    window.paint_quad(quad(
        gpui::Bounds::new(
            point(px0 + gpui::px(4.0), py0 + gpui::px(4.0)),
            size(gpui::px(pw), gpui::px(ph)),
        ),
        gpui::Corners::default(),
        gpui::hsla(0.0, 0.0, 0.0, 0.2),
        gpui::Edges::default(),
        gpui::transparent_black(),
        gpui::BorderStyle::Solid,
    ));

    // Page background
    let page_bounds = gpui::Bounds::new(
        point(px0, py0),
        size(gpui::px(pw), gpui::px(ph)),
    );
    window.paint_quad(quad(
        page_bounds,
        gpui::Corners::default(),
        gpui::hsla(0.0, 0.0, 1.0, 1.0),
        gpui::Edges::all(gpui::px(1.0)),
        gpui::hsla(0.0, 0.0, 0.8, 1.0),
        gpui::BorderStyle::Solid,
    ));

    // Draw page items (text as gray bars, paths as shapes)
    for item in &page.items {
        match item {
            office_io::pdf::PdfItem::Text(t) => {
                if t.text.is_empty() {
                    continue;
                }
                let w = t.text.len() as f32 * t.size * 0.5 * zoom;
                let h = t.size * 1.2 * zoom;
                let x = px0 + gpui::px(t.x * zoom);
                let y = py0 + gpui::px((page.height - t.y) * zoom - h * 0.5);
                window.paint_quad(quad(
                    gpui::Bounds::new(point(x, y), size(gpui::px(w), gpui::px(h))),
                    gpui::Corners::default(),
                    gpui::hsla(0.0, 0.0, 0.35, 1.0),
                    gpui::Edges::default(),
                    gpui::transparent_black(),
                    gpui::BorderStyle::Solid,
                ));
            }
            office_io::pdf::PdfItem::Path(path) => {
                if path.points.len() < 2 {
                    continue;
                }
                if let Some(fill) = path.fill {
                    let mut builder = PathBuilder::fill();
                    let first = path.points[0];
                    builder.move_to(point(
                        px0 + gpui::px(first.x * zoom),
                        py0 + gpui::px((page.height - first.y) * zoom),
                    ));
                    for p in &path.points[1..] {
                        builder.line_to(point(
                            px0 + gpui::px(p.x * zoom),
                            py0 + gpui::px((page.height - p.y) * zoom),
                        ));
                    }
                    if path.closed {
                        builder.close();
                    }
                    if let Ok(path) = builder.build() {
                        window.paint_path(
                            path,
                            gpui::hsla(
                                fill.r as f32 / 255.0,
                                fill.g as f32 / 255.0,
                                fill.b as f32 / 255.0,
                                1.0,
                            ),
                        );
                    }
                }
                if let Some(stroke) = path.stroke {
                    let mut builder =
                        PathBuilder::stroke(gpui::px((path.stroke_width * zoom).max(0.5)));
                    let first = path.points[0];
                    builder.move_to(point(
                        px0 + gpui::px(first.x * zoom),
                        py0 + gpui::px((page.height - first.y) * zoom),
                    ));
                    for p in &path.points[1..] {
                        builder.line_to(point(
                            px0 + gpui::px(p.x * zoom),
                            py0 + gpui::px((page.height - p.y) * zoom),
                        ));
                    }
                    if path.closed {
                        builder.close();
                    }
                    if let Ok(path) = builder.build() {
                        window.paint_path(
                            path,
                            gpui::hsla(
                                stroke.r as f32 / 255.0,
                                stroke.g as f32 / 255.0,
                                stroke.b as f32 / 255.0,
                                1.0,
                            ),
                        );
                    }
                }
            }
            office_io::pdf::PdfItem::Image(image) => {
                let rect = image.rect;
                let x = px0 + gpui::px(rect.x * zoom);
                let y = py0 + gpui::px((page.height - rect.bottom()) * zoom);
                window.paint_quad(quad(
                    gpui::Bounds::new(
                        point(x, y),
                        size(gpui::px(rect.width * zoom), gpui::px(rect.height * zoom)),
                    ),
                    gpui::Corners::default(),
                    gpui::hsla(0.0, 0.0, 0.9, 1.0),
                    gpui::Edges::all(gpui::px(1.0)),
                    gpui::hsla(0.0, 0.0, 0.75, 1.0),
                    gpui::BorderStyle::Solid,
                ));
            }
        }
    }

    // Annotations overlay
    for annotation in annotations {
        if annotation.page() != current {
            continue;
        }
        match annotation {
            PdfAnnotation::Highlight { rects, color, .. } => {
                let light = gpui::hsla(
                    (color.r as f32 * 0.35 + 255.0 * 0.65) / 255.0,
                    (color.g as f32 * 0.35 + 255.0 * 0.65) / 255.0,
                    (color.b as f32 * 0.35 + 255.0 * 0.65) / 255.0,
                    0.5,
                );
                for rect in rects {
                    let x = px0 + gpui::px(rect.x * zoom);
                    let y = py0 + gpui::px((page.height - rect.bottom()) * zoom);
                    window.paint_quad(quad(
                        gpui::Bounds::new(
                            point(x, y),
                            size(gpui::px(rect.width * zoom), gpui::px(rect.height * zoom)),
                        ),
                        gpui::Corners::default(),
                        light,
                        gpui::Edges::default(),
                        gpui::transparent_black(),
                        gpui::BorderStyle::Solid,
                    ));
                }
            }
            PdfAnnotation::Ink { points, color, width, .. } => {
                if points.len() < 2 {
                    continue;
                }
                let mut builder = PathBuilder::stroke(gpui::px((width * zoom).max(1.0)));
                for (i, p) in points.iter().enumerate() {
                    let x = px0 + gpui::px(p.x * zoom);
                    let y = py0 + gpui::px((page.height - p.y) * zoom);
                    if i == 0 {
                        builder.move_to(point(x, y));
                    } else {
                        builder.line_to(point(x, y));
                    }
                }
                if let Ok(path) = builder.build() {
                    window.paint_path(
                        path,
                        gpui::hsla(
                            color.r as f32 / 255.0,
                            color.g as f32 / 255.0,
                            color.b as f32 / 255.0,
                            1.0,
                        ),
                    );
                }
            }
            PdfAnnotation::Note { position, color, .. } => {
                let x = px0 + gpui::px(position.x * zoom);
                let y = py0 + gpui::px((page.height - position.y) * zoom);
                window.paint_quad(quad(
                    gpui::Bounds::new(
                        point(x, y),
                        size(gpui::px(18.0 * zoom), gpui::px(18.0 * zoom)),
                    ),
                    gpui::Corners::default(),
                    gpui::hsla(
                        color.r as f32 / 255.0,
                        color.g as f32 / 255.0,
                        color.b as f32 / 255.0,
                        1.0,
                    ),
                    gpui::Edges::all(gpui::px(1.0)),
                    gpui::hsla(0.0, 0.0, 0.0, 1.0),
                    gpui::BorderStyle::Solid,
                ));
            }
        }
    }

    // Active tool previews
    if let Some((_start, rect)) = active_highlight {
        let x = px0 + gpui::px(rect.x * zoom);
        let y = py0 + gpui::px((page.height - rect.bottom()) * zoom);
        window.paint_quad(quad(
            gpui::Bounds::new(
                point(x, y),
                size(gpui::px(rect.width * zoom), gpui::px(rect.height * zoom)),
            ),
            gpui::Corners::default(),
            gpui::hsla(0.12, 1.0, 0.5, 0.4),
            gpui::Edges::all(gpui::px(1.0)),
            gpui::hsla(0.12, 1.0, 0.5, 1.0),
            gpui::BorderStyle::Dashed,
        ));
    }
    if let Some(points) = active_ink {
        if points.len() >= 2 {
            let mut builder = PathBuilder::stroke(gpui::px(2.0));
            for (i, p) in points.iter().enumerate() {
                let x = px0 + gpui::px(p.x * zoom);
                let y = py0 + gpui::px((page.height - p.y) * zoom);
                if i == 0 {
                    builder.move_to(point(x, y));
                } else {
                    builder.line_to(point(x, y));
                }
            }
            if let Ok(path) = builder.build() {
                window.paint_path(path, gpui::hsla(0.66, 1.0, 0.5, 1.0));
            }
        }
    }
    if let Some(pos) = pending_note {
        let x = px0 + gpui::px(pos.x * zoom);
        let y = py0 + gpui::px((page.height - pos.y) * zoom);
        window.paint_quad(quad(
            gpui::Bounds::new(
                point(x, y),
                size(gpui::px(18.0 * zoom), gpui::px(18.0 * zoom)),
            ),
            gpui::Corners::default(),
            gpui::hsla(0.12, 1.0, 0.5, 0.4),
            gpui::Edges::all(gpui::px(2.0)),
            gpui::hsla(0.0, 0.0, 0.0, 1.0),
            gpui::BorderStyle::Dashed,
        ));
    }
}