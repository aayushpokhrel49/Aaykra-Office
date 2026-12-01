//! Thumbnail sidebar using virtualized uniform_list.

use gpui::{
    div, px, App, ClickEvent, Context, Entity, FocusHandle, IntoElement,
    MouseEvent, ParentElement, Render, SharedString, Styled, Window,
    actions,
};
use office_core::Theme;
use office_io::pdf::{PdfDocument, PdfPage};

use crate::state::PdfEditorState;
use crate::thumbnail::ThumbnailRenderer;
use crate::render::PageTextureCache;

actions!(pdf_sidebar, [SelectPageAction]);

/// Thumbnail item for the uniform list.
#[derive(Clone, Debug)]
struct ThumbnailItem {
    index: usize,
    page: PdfPage,
    is_current: bool,
    has_annotations: bool,
}

/// Sidebar state.
pub struct PdfSidebar {
    editor: Entity<PdfEditorState>,
    thumbnail_renderer: ThumbnailRenderer,
    texture_cache: PageTextureCache,
    focus_handle: FocusHandle,
}

impl PdfSidebar {
    pub fn new(editor: Entity<PdfEditorState>, cx: &mut Context<Self>) -> Self {
        Self {
            editor,
            thumbnail_renderer: ThumbnailRenderer::new(),
            texture_cache: PageTextureCache::new(100),
            focus_handle: cx.focus_handle(),
        }
    }
}

impl Render for PdfSidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let editor = self.editor.read(cx);
        let theme = cx.theme();
        let annotations_by_page: std::collections::HashMap<usize, usize> = editor
            .annotations
            .iter()
            .fold(std::collections::HashMap::new(), |mut acc, a| {
                *acc.entry(a.page()).or_insert(0) += 1;
                acc
            });

        let items: Vec<ThumbnailItem> = editor
            .document
            .pages
            .iter()
            .enumerate()
            .map(|(index, page)| ThumbnailItem {
                index,
                page: page.clone(),
                is_current: index == editor.current_page,
                has_annotations: annotations_by_page.get(&index).copied().unwrap_or(0) > 0,
            })
            .collect();

        let count = items.len();

        div()
            .id("pdf-sidebar")
            .flex()
            .flex_col()
            .w(px(220.0))
            .bg(theme.bg_surface)
            .border_r(px(1.0))
            .border_color(theme.border_subtle)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|_, action: &SelectPageAction, _, cx| {
                self.editor.update(cx, |editor, cx| {
                    editor.current_page = action.0.min(editor.page_count().saturating_sub(1));
                    editor.scroll_offset = DocPoint::new(0.0, 0.0);
                    cx.notify();
                });
            }))
            .child(
                // Header
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(theme.border_subtle)
                    .child(
                        div()
                            .text_sm()
                            .font_medium()
                            .text_color(theme.text_primary)
                            .child("Thumbnails"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.text_muted)
                            .child(format!("{} pages", count)),
                    ),
            )
            .child(
                // Virtualized list
                gpui::uniform_list(
                    "pdf-thumbnails",
                    items.len(),
                    move |index, _window, _cx| {
                        let item = &items[index];
                        let editor = self.editor.clone();
                        let renderer = self.thumbnail_renderer.clone();
                        let cache = self.texture_cache.clone();

                        div()
                            .key(format!("thumb-{}", index))
                            .w_full()
                            .px_2()
                            .py_2()
                            .cursor_pointer()
                            .rounded_md()
                            .bg(if item.is_current {
                                theme.accent_pdf.alpha(0.15)
                            } else {
                                gpui::transparent_black()
                            })
                            .border_1()
                            .border_color(if item.is_current {
                                theme.accent_pdf
                            } else {
                                gpui::transparent_black()
                            })
                            .child(
                                div()
                                    .relative()
                                    .w_full()
                                    .aspect_1_1()
                                    .child(
                                        // Thumbnail image
                                        div()
                                            .absolute()
                                            .inset_0()
                                            .rounded_sm()
                                            .overflow_hidden()
                                            .child(
                                                renderer.render_thumbnail(
                                                    &item.page,
                                                    item.index,
                                                    &cache,
                                                    window,
                                                    cx,
                                                ),
                                            ),
                                    )
                                    .child(
                                        // Page number badge
                                        div()
                                            .absolute()
                                            .bottom_1()
                                            .right_1()
                                            .px_1_5()
                                            .py_0_5()
                                            .rounded_full()
                                            .bg(theme.bg_app.alpha(0.9))
                                            .text_xs()
                                            .text_color(theme.text_primary)
                                            .child(format!("{}", item.index + 1)),
                                    )
                                    .child(
                                        // Annotation indicator
                                        if item.has_annotations {
                                            Some(
                                                div()
                                                    .absolute()
                                                    .top_1()
                                                    .right_1()
                                                    .w_3()
                                                    .h_3()
                                                    .rounded_full()
                                                    .bg(theme.accent_pdf)
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(
                                                        div()
                                                            .w_1_5()
                                                            .h_1_5()
                                                            .rounded_full()
                                                            .bg(theme.text_on_accent),
                                                    ),
                                            )
                                        } else {
                                            None
                                        },
                                    ),
                            )
                            .on_click(move |_, window, cx| {
                                editor.update(cx, |editor, cx| {
                                    editor.current_page = item.index;
                                    editor.scroll_offset = DocPoint::new(0.0, 0.0);
                                    cx.notify();
                                });
                                window.dispatch_action(SelectPageAction(item.index), cx);
                            })
                            .on_double_click(move |_, window, cx| {
                                editor.update(cx, |editor, cx| {
                                    editor.current_page = item.index;
                                    editor.scroll_offset = DocPoint::new(0.0, 0.0);
                                    cx.notify();
                                });
                                window.dispatch_action(SelectPageAction(item.index), cx);
                            })
                    },
                )
                .flex_1()
                .overflow_y_scroll()
            )
    }
}