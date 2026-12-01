//! Thumbnail rendering for sidebar.

use std::sync::Arc;

use gpui::{
    div, App, Bounds, Canvas, Pixels, Point, RenderImage, SharedString, Window, px, rgb, size,
    Font, FontWeight, TextRun, Corners, Edges, BorderStyle, point, quad,
    IntoElement, ParentElement, Styled,
};
use office_io::pdf::{PdfPage, PdfItem};

use crate::render::{font_for_face, PageTextureCache, CacheKey};

#[derive(Clone)]
pub struct ThumbnailRenderer {
    pub thumbnail_width: f32,
    pub thumbnail_height: f32,
}

impl Default for ThumbnailRenderer {
    fn default() -> Self {
        Self {
            thumbnail_width: 160.0,
            thumbnail_height: 226.0,
        }
    }
}

impl ThumbnailRenderer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn render_thumbnail(
        &self,
        page: &PdfPage,
        page_index: usize,
        cache: &PageTextureCache,
        _window: &Window,
        _cx: &mut App,
    ) -> impl IntoElement {
        let key = CacheKey::new(page_index, 0.25);
        if let Some(texture) = cache.get(key) {
            return div()
                .w_full()
                .h_full()
                .child(gpui::img(texture));
        }

        div()
            .w_full()
            .h_full()
            .bg(rgb(0xFFFFFF))
            .child(ThumbnailCanvas {
                page: page.clone(),
                scale: 0.25,
            })
    }
}

struct ThumbnailCanvas {
    page: PdfPage,
    scale: f32,
}

impl gpui::Render for ThumbnailCanvas {
    fn render(
        &mut self,
        window: &mut Window,
        _cx: &mut App,
    ) -> impl IntoElement {
        let width = self.page.width * self.scale;
        let height = self.page.height * self.scale;

        div()
            .w(px(width))
            .h(px(height))
            .child(gpui::canvas(
                move |bounds, window, _cx| {
                    let mut canvas = Canvas::new(window, bounds.size);

                    canvas.paint_quad(quad(
                        Bounds::new(Point::new(px(0.0), px(0.0)), bounds.size),
                        Corners::default(),
                        rgb(0xFFFFFF),
                        Edges::default(),
                        gpui::transparent_black(),
                        BorderStyle::Solid,
                    ));

                    for item in &self.page.items {
                        draw_thumbnail_item(&mut canvas, item, self.scale, self.page.height);
                    }

                    canvas.finish().await.ok();
                },
                |_, _, _| {},
            ))
    }
}

fn draw_thumbnail_item(
    canvas: &mut gpui::Canvas,
    item: &PdfItem,
    scale: f32,
    page_height: f32,
) {
    use gpui::PathBuilder;

    match item {
        PdfItem::Text(text) => {
            if text.text.is_empty() {
                return;
            }
            let x = text.x * scale;
            let y = (page_height - text.y) * scale;
            let w = text.text.len() as f32 * text.size * 0.5 * scale;
            let h = text.size * 1.2 * scale;
            canvas.paint_quad(quad(
                Bounds::new(point(px(x), px(y)), size(px(w), px(h))),
                Corners::default(),
                rgb(0x333333),
                Edges::default(),
                gpui::transparent_black(),
                BorderStyle::Solid,
            ));
        }
        PdfItem::Path(path) => {
            if path.points.len() < 2 {
                return;
            }
            if let Some(fill) = path.fill {
                let mut builder = PathBuilder::fill();
                let first = path.points[0];
                builder.move_to(point(
                    px(first.x * scale),
                    px((page_height - first.y) * scale),
                ));
                for p in &path.points[1..] {
                    builder.line_to(point(
                        px(p.x * scale),
                        px((page_height - p.y) * scale),
                    ));
                }
                if path.closed {
                    builder.close();
                }
                if let Ok(path) = builder.build() {
                    canvas.paint_path(path, gpui::hsla(
                        fill.r as f32 / 255.0,
                        fill.g as f32 / 255.0,
                        fill.b as f32 / 255.0,
                        1.0,
                    ));
                }
            }
            if let Some(stroke) = path.stroke {
                let mut builder = PathBuilder::stroke(px((path.stroke_width * scale).max(0.5)));
                let first = path.points[0];
                builder.move_to(point(
                    px(first.x * scale),
                    px((page_height - first.y) * scale),
                ));
                for p in &path.points[1..] {
                    builder.line_to(point(
                        px(p.x * scale),
                        px((page_height - p.y) * scale),
                    ));
                }
                if path.closed {
                    builder.close();
                }
                if let Ok(path) = builder.build() {
                    canvas.paint_path(path, gpui::hsla(
                        stroke.r as f32 / 255.0,
                        stroke.g as f32 / 255.0,
                        stroke.b as f32 / 255.0,
                        1.0,
                    ));
                }
            }
        }
        PdfItem::Image(image_rect) => {
            let x = image_rect.rect.x * scale;
            let y = (page_height - image_rect.rect.bottom()) * scale;
            let w = image_rect.rect.width * scale;
            let h = image_rect.rect.height * scale;
            canvas.paint_quad(quad(
                Bounds::new(point(px(x), px(y)), size(px(w), px(h))),
                Corners::default(),
                rgb(0xE7E2D8),
                Edges::all(px(0.5)),
                rgb(0xA89F8F),
                BorderStyle::Solid,
            ));
        }
    }
}