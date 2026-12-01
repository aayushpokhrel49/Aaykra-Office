//! Main PDF editor view.

use std::path::PathBuf;

use gpui::{
    div, px, App, Bounds, ClickEvent, Context, Entity, FocusHandle, IntoElement,
    KeyDownEvent, MouseEvent, ParentElement, Render, SharedString,
    Styled, Window, MouseButton,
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

use crate::state::{PdfEditorState, PdfEditorConfig, PdfTool};
use crate::render::{draw_page_viewport, PageTextureCache};
use crate::sidebar::PdfSidebar;
use crate::thumbnail::ThumbnailRenderer;
use crate::actions::*;

/// Main PDF editor entity.
pub struct PdfEditor {
    state: Entity<PdfEditorState>,
    sidebar: Entity<PdfSidebar>,
    thumbnail_renderer: ThumbnailRenderer,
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

        let sidebar = cx.new(|cx| PdfSidebar::new(state.clone(), cx));

        let editor = Self {
            state,
            sidebar,
            thumbnail_renderer: ThumbnailRenderer::new(),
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
                                    "paste",
                                    "Paste",
                                    RibbonIcon::new("paste"),
                                    "Paste (Ctrl+V)",
                                    Some("Ctrl+V"),
                                    || Box::new(core_actions::Paste),
                                ),
                                RibbonButton::new(
                                    "copy",
                                    "Copy",
                                    RibbonIcon::new("copy"),
                                    "Copy (Ctrl+C)",
                                    Some("Ctrl+C"),
                                    || Box::new(core_actions::Copy),
                                ),
                            ],
                        },
                        RibbonGroup {
                            label: "Tools".into(),
                            buttons: vec![
                                RibbonButton::new(
                                    "select",
                                    "Select",
                                    RibbonIcon::new("cursor"),
                                    "Select Tool (V)",
                                    Some("V"),
                                    || Box::new(ToolSelect),
                                ),
                                RibbonButton::new(
                                    "pan",
                                    "Pan",
                                    RibbonIcon::new("hand"),
                                    "Pan Tool (H)",
                                    Some("H"),
                                    || Box::new(ToolPan),
                                ),
                                RibbonButton::new(
                                    "highlight",
                                    "Highlight",
                                    RibbonIcon::new("highlight"),
                                    "Highlight Tool (Shift+H)",
                                    Some("Shift+H"),
                                    || Box::new(ToolHighlight),
                                ),
                                RibbonButton::new(
                                    "ink",
                                    "Ink",
                                    RibbonIcon::new("pen"),
                                    "Ink Tool (I)",
                                    Some("I"),
                                    || Box::new(ToolInk),
                                ),
                                RibbonButton::new(
                                    "note",
                                    "Note",
                                    RibbonIcon::new("note"),
                                    "Note Tool (N)",
                                    Some("N"),
                                    || Box::new(ToolNote),
                                ),
                            ],
                        },
                        RibbonGroup {
                            label: "Zoom".into(),
                            buttons: vec![
                                RibbonButton::new(
                                    "zoom_out",
                                    "Zoom Out",
                                    RibbonIcon::new("zoom_out"),
                                    "Zoom Out (Ctrl+-)",
                                    Some("Ctrl+-"),
                                    || Box::new(ZoomOut),
                                ),
                                RibbonButton::new(
                                    "zoom_in",
                                    "Zoom In",
                                    RibbonIcon::new("zoom_in"),
                                    "Zoom In (Ctrl+=)",
                                    Some("Ctrl+="),
                                    || Box::new(ZoomIn),
                                ),
                                RibbonButton::new(
                                    "zoom_fit_page",
                                    "Fit Page",
                                    RibbonIcon::new("fit_page"),
                                    "Fit Page",
                                    None,
                                    || Box::new(ZoomFitPage),
                                ),
                                RibbonButton::new(
                                    "zoom_fit_width",
                                    "Fit Width",
                                    RibbonIcon::new("fit_width"),
                                    "Fit Width",
                                    None,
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
                                    "prev_page",
                                    "Previous",
                                    RibbonIcon::new("chevron_left"),
                                    "Previous Page (PgUp)",
                                    Some("PgUp"),
                                    || Box::new(PrevPage),
                                ),
                                RibbonButton::new(
                                    "next_page",
                                    "Next",
                                    RibbonIcon::new("chevron_right"),
                                    "Next Page (PgDn)",
                                    Some("PgDn"),
                                    || Box::new(NextPage),
                                ),
                                RibbonButton::new(
                                    "first_page",
                                    "First",
                                    RibbonIcon::new("first_page"),
                                    "First Page (Home)",
                                    Some("Home"),
                                    || Box::new(FirstPage),
                                ),
                                RibbonButton::new(
                                    "last_page",
                                    "Last",
                                    RibbonIcon::new("last_page"),
                                    "Last Page (End)",
                                    Some("End"),
                                    || Box::new(LastPage),
                                ),
                            ],
                        },
                        RibbonGroup {
                            label: "Layout".into(),
                            buttons: vec![
                                RibbonButton::new(
                                    "toggle_sidebar",
                                    "Thumbnails",
                                    RibbonIcon::new("sidebar_left"),
                                    "Toggle Thumbnails (F4)",
                                    Some("F4"),
                                    || Box::new(ToggleSidebar),
                                ),
                                RibbonButton::new(
                                    "fullscreen",
                                    "Fullscreen",
                                    RibbonIcon::new("fullscreen"),
                                    "Fullscreen (F11)",
                                    Some("F11"),
                                    || Box::new(EnterFullscreen),
                                ),
                            ],
                        },
                        RibbonGroup {
                            label: "Rotation".into(),
                            buttons: vec![
                                RibbonButton::new(
                                    "rotate_left",
                                    "Rotate Left",
                                    RibbonIcon::new("rotate_ccw"),
                                    "Rotate Left (Ctrl+Shift+Left)",
                                    Some("Ctrl+Shift+Left"),
                                    || Box::new(RotateLeft),
                                ),
                                RibbonButton::new(
                                    "rotate_right",
                                    "Rotate Right",
                                    RibbonIcon::new("rotate_cw"),
                                    "Rotate Right (Ctrl+Shift+Right)",
                                    Some("Ctrl+Shift+Right"),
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
                                    "add_highlight",
                                    "Highlight",
                                    RibbonIcon::new("highlight"),
                                    "Add Highlight",
                                    None,
                                    || Box::new(AddHighlight),
                                ),
                                RibbonButton::new(
                                    "add_ink",
                                    "Ink",
                                    RibbonIcon::new("pen"),
                                    "Add Ink",
                                    None,
                                    || Box::new(AddInk),
                                ),
                                RibbonButton::new(
                                    "add_note",
                                    "Note",
                                    RibbonIcon::new("note"),
                                    "Add Note",
                                    None,
                                    || Box::new(AddNote),
                                ),
                            ],
                        },
                        RibbonGroup {
                            label: "Manage".into(),
                            buttons: vec![
                                RibbonButton::new(
                                    "delete_annotation",
                                    "Delete",
                                    RibbonIcon::new("delete"),
                                    "Delete Annotation (Del)",
                                    Some("Del"),
                                    || Box::new(DeleteAnnotation),
                                ),
                                RibbonButton::new(
                                    "clear_annotations",
                                    "Clear All",
                                    RibbonIcon::new("clear"),
                                    "Clear All Annotations",
                                    None,
                                    || Box::new(ClearAnnotations),
                                ),
                            ],
                        },
                    ],
                },
            ],
        }
    }

    fn status_spec(&self, state: &PdfEditorState, theme: &Theme) -> office_core::StatusSpec {
        let page = state.model.current_page + 1;
        let total = state.page_count();
        let zoom_pct = (state.zoom * 100.0) as u32;

        office_core::StatusSpec {
            left: format!("Page {} of {}  •  {}%", page, total, zoom_pct),
            right: "".to_string(),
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
                // Title bar + Tab bar (handled by shell)
                div().h(px(38.0)).bg(theme.bg_ribbon),
            )
            .child(
                // Ribbon
                div()
                    .h(px(76.0))
                    .bg(theme.bg_ribbon)
                    .child(ribbon_groups(self.ribbon_spec(theme), theme, theme.accent_pdf)),
            )
            .child(
                // Main workspace
                div()
                    .flex_1()
                    .flex()
                    .overflow_hidden()
                    .child(
                        // Sidebar
                        div()
                            .when(state.sidebar_open, |d| d.w(px(220.0)))
                            .when(!state.sidebar_open, |d| d.w(px(0.0)))
                            .child(self.sidebar.clone()),
                    )
                    .child(
                        // Page viewport
                        div()
                            .flex_1()
                            .relative()
                            .overflow_hidden()
                            .bg(theme.canvas_backdrop)
                            .child(PageViewport {
                                editor: self.state.clone(),
                            }),
                    ),
            )
            .child(
                // Status bar
                div()
                    .h(px(26.0))
                    .bg(theme.bg_ribbon)
                    .border_t(px(1.0))
                    .border_color(theme.border_subtle)
                    .child(status_bar(self.status_spec(&state, theme), office_core::DocKind::Pdf, theme)),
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
    fn on_mouse_down(&mut self, event: &MouseEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mut editor = self.editor.update(cx);
        let bounds = window.bounds();
        let pos = DocPoint::new(
            (event.position.x.into_raw() - bounds.left().into_raw() + editor.scroll_offset.x) / editor.zoom,
            (event.position.y.into_raw() - bounds.top().into_raw() + editor.scroll_offset.y) / editor.zoom,
        );

        match editor.tool {
            PdfTool::Pan => {
                editor.drag_start = Some(pos);
                editor.is_panning = true;
                window.set_cursor(gpui::CursorStyle::Grabbing);
            }
            PdfTool::Select | PdfTool::TextSelect => {
                editor.drag_start = Some(pos);
                editor.model.text_selection = None;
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

    fn on_mouse_up(&mut self, event: &MouseEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mut editor = self.editor.update(cx);
        let bounds = window.bounds();
        let pos = DocPoint::new(
            (event.position.x.into_raw() - bounds.left().into_raw() + editor.scroll_offset.x) / editor.zoom,
            (event.position.y.into_raw() - bounds.top().into_raw() + editor.scroll_offset.y) / editor.zoom,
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
                    editor.model.text_selection = Some(crate::state::PdfTextSelection {
                        page: editor.current_page,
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
                            page: editor.current_page,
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
                            page: editor.current_page,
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
                        page: editor.current_page,
                        position: pos,
                        text: String::new(),
                        color: DocColor::rgb(255, 255, 0),
                    });
                }
            }
        }
        cx.notify();
    }

    fn on_mouse_move(&mut self, event: &MouseEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mut editor = self.editor.update(cx);
        let bounds = window.bounds();
        let pos = DocPoint::new(
            (event.position.x.into_raw() - bounds.left().into_raw() + editor.scroll_offset.x) / editor.zoom,
            (event.position.y.into_raw() - bounds.top().into_raw() + editor.scroll_offset.y) / editor.zoom,
        );

        if editor.is_panning {
            if let Some(start) = editor.drag_start {
                let delta = DocPoint::new(pos.x - start.x, pos.y - start.y);
                editor.scroll_offset.x -= delta.x * editor.zoom;
                editor.scroll_offset.y -= delta.y * editor.zoom;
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
                PdfTool::Select | PdfTool::TextSelect => {
                    // Update selection preview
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
        if event.modifiers.contains(Modifiers::CONTROL) {
            // Zoom
            if dy > 0.0 {
                editor.zoom_out();
            } else {
                editor.zoom_in();
            }
        } else {
            // Pan
            editor.scroll_offset.x += dx;
            editor.scroll_offset.y += dy;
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
    let Some(page) = editor.current_page_ref() else {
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
        } else if let Some(_) = action.downcast_ref::<AddHighlight>() {
            // Handled by mouse interaction
        } else if let Some(_) = action.downcast_ref::<AddInk>() {
            // Handled by mouse interaction
        } else if let Some(_) = action.downcast_ref::<AddNote>() {
            // Handled by mouse interaction
        } else if let Some(_) = action.downcast_ref::<DeleteAnnotation>() {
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
            if self.do_undo(cx) {
                cx.notify();
            }
        } else if let Some(_) = action.downcast_ref::<core_actions::Redo>() {
            if self.do_redo(cx) {
                cx.notify();
            }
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
                    e.model.text_selection = None;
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
                if let Ok(bytes) = state.save() {
                    let _ = std::fs::write(&path, bytes);
                    state.mark_clean();
                    cx.notify();
                }
            }
        });
    }

    fn save_as(&self, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            if let Ok(_bytes) = state.save_as(FileFormat::Pdf) {
                state.mark_clean();
                cx.notify();
            }
        });
    }

    fn copy(&self, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            if let Some(selection) = &state.model.text_selection {
                let _ = arboard::Clipboard::new().map(|mut cb| cb.set_text(selection.text.clone()));
            }
        });
    }

    fn do_undo(&self, cx: &mut Context<Self>) -> bool {
        self.state.update(cx, |state, cx| {
            state.undo();
            true
        })
    }

    fn do_redo(&self, cx: &mut Context<Self>) -> bool {
        self.state.update(cx, |state, cx| {
            state.redo();
            true
        })
    }
}

impl EditorView for PdfEditor {
    fn kind(&self) -> office_core::DocKind {
        office_core::DocKind::Pdf
    }

    fn title(&self) -> String {
        // The actual title will be rendered in the tab bar by the shell
        "PDF Document".to_string()
    }

    fn is_dirty(&self) -> bool {
        false
    }

    fn mark_clean(&mut self) {}

    fn file_path(&self) -> Option<&std::path::Path> {
        None
    }

    fn set_file_path(&mut self, _path: Option<std::path::PathBuf>) {}

    fn can_undo(&self) -> bool {
        false
    }

    fn can_redo(&self) -> bool {
        false
    }

    fn undo(&mut self, _cx: &mut gpui::App) {}

    fn redo(&mut self, _cx: &mut gpui::App) {}

    fn stats(&self) -> EditorStats {
        EditorStats::new("".to_string(), "".to_string(), 100.0)
    }

    fn focus_handle(&self) -> &FocusHandle {
        &self.focus_handle
    }

    fn has_sidebar(&self) -> bool {
        true
    }

    fn sidebar_title(&self) -> String {
        "Thumbnails".to_string()
    }

    fn selection_summary(&self) -> Option<String> {
        None
    }
}