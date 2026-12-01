//! Page rendering and texture caching.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use gpui::{
    App, Bounds, Pixels, Point, RenderImage, Window, px, rgb, size,
    Font, FontWeight, TextRun, Corners, Edges, BorderStyle, point, quad,
    SharedString,
};
use lru::LruCache;
use office_core::{DocColor, DocPoint, DocRect, DocSize, InlineStyle};
use office_io::pdf::{PdfAnnotation, PdfItem, PdfPage};

use crate::state::PdfEditorState;

/// Zoom bucket for texture caching (round zoom to nearest 0.25).
pub fn zoom_bucket(zoom: f32) -> f32 {
    (zoom * 4.0).round() / 4.0
}

/// Cache key for page textures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CacheKey {
    page_index: usize,
    zoom_bucket: u16, // zoom * 1000 as integer
}

impl CacheKey {
    pub fn new(page_index: usize, zoom: f32) -> Self {
        Self {
            page_index,
            zoom_bucket: (zoom_bucket(zoom) * 1000.0) as u16,
        }
    }
}

/// LRU cache for rasterized page textures.
pub struct PageTextureCache {
    cache: LruCache<CacheKey, Arc<RenderImage>>,
    max_size: usize,
}

impl PageTextureCache {
    pub fn new(max_size: usize) -> Self {
        Self {
            cache: LruCache::new(std::num::NonZeroUsize::new(max_size).unwrap()),
            max_size,
        }
    }

    pub fn get(&mut self, key: CacheKey) -> Option<Arc<RenderImage>> {
        self.cache.get(&key).cloned()
    }

    pub fn put(&mut self, key: CacheKey, image: Arc<RenderImage>) {
        self.cache.put(key, image);
    }

    pub fn evict_page(&mut self, page_index: usize) {
        let keys_to_remove: Vec<_> = self
            .cache
            .iter()
            .filter(|(k, _)| k.page_index == page_index)
            .map(|(k, _)| *k)
            .collect();
        for key in keys_to_remove {
            self.cache.pop(&key);
        }
    }

    pub fn clear(&mut self) {
        self.cache.clear();
    }
}

/// Rasterize a PDF page to a GPUI RenderImage.
pub async fn rasterize_page(
    page: &PdfPage,
    zoom: f32,
    annotations: &[&PdfAnnotation],
    window: &Window,
    cx: &mut App,
) -> Option<Arc<RenderImage>> {
    use gpui::Canvas;

    let width = (page.width * zoom).max(1.0) as u32;
    let height = (page.height * zoom).max(1.0) as u32;

    const MAX_TEXTURE_DIM: u32 = 4096;
    if width > MAX_TEXTURE_DIM || height > MAX_TEXTURE_DIM {
        return None;
    }

    let mut canvas = Canvas::new(window, size(px(width as f32), px(height as f32)));

    // Draw page background
    canvas.paint_quad(quad(
        Bounds::new(Point::new(px(0.0), px(0.0)), size(px(width as f32), px(height as f32))),
        Corners::default(),
        rgb(0xFFFFFF),
        Edges::default(),
        gpui::transparent_black(),
        BorderStyle::Solid,
    ));

    for item in &page.items {
        draw_pdf_item(&mut canvas, item, zoom, page.height);
    }

    for annotation in annotations {
        draw_annotation(&mut canvas, annotation, zoom, page.height);
    }

    canvas.finish().await.ok().map(Arc::new)
}

fn draw_pdf_item(
    canvas: &mut gpui::Canvas,
    item: &PdfItem,
    zoom: f32,
    page_height: f32,
) {
    match item {
        PdfItem::Text(text) => {
            draw_text(canvas, text, zoom, page_height);
        }
        PdfItem::Path(path) => {
            draw_path(canvas, path, zoom, page_height);
        }
        PdfItem::Image(image_rect) => {
            draw_image(canvas, image_rect, zoom, page_height);
        }
    }
}

fn draw_text(
    canvas: &mut gpui::Canvas,
    text: &office_io::pdf::PdfText,
    zoom: f32,
    page_height: f32,
) {
    if text.text.is_empty() {
        return;
    }

    let font = font_for_face(&text.font, text.size * zoom);
    let color = gpui::hsla(
        text.color.r as f32 / 255.0,
        text.color.g as f32 / 255.0,
        text.color.b as f32 / 255.0,
        1.0,
    );

    let x = text.x * zoom;
    let y = (page_height - text.y) * zoom;

    let shaped = canvas.window().text_system().shape_line(
        SharedString::from(text.text.clone()),
        px(text.size * zoom),
        &[TextRun {
            len: text.text.len(),
            font: font.clone(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        }],
        None,
    );

    let paint_origin = point(px(x), px(y - text.size * zoom * 0.82));
    let _ = shaped.paint(paint_origin, px(text.size * zoom * 1.2), canvas.window(), canvas.cx());
}

fn draw_path(
    canvas: &mut gpui::Canvas,
    path: &office_io::pdf::PdfPath,
    zoom: f32,
    page_height: f32,
) {
    use gpui::PathBuilder;

    if path.points.len() < 2 {
        return;
    }

    if let Some(fill) = path.fill {
        let mut builder = PathBuilder::fill();
        let first = path.points[0];
        builder.move_to(point(
            px(first.x * zoom),
            px((page_height - first.y) * zoom),
        ));
        for p in &path.points[1..] {
            builder.line_to(point(
                px(p.x * zoom),
                px((page_height - p.y) * zoom),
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
        let mut builder = PathBuilder::stroke(px((path.stroke_width * zoom).max(0.5)));
        let first = path.points[0];
        builder.move_to(point(
            px(first.x * zoom),
            px((page_height - first.y) * zoom),
        ));
        for p in &path.points[1..] {
            builder.line_to(point(
                px(p.x * zoom),
                px((page_height - p.y) * zoom),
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

fn draw_image(
    canvas: &mut gpui::Canvas,
    image_rect: &office_io::pdf::PdfImageRect,
    zoom: f32,
    page_height: f32,
) {
    let x = image_rect.rect.x * zoom;
    let y = (page_height - image_rect.rect.bottom()) * zoom;
    let w = image_rect.rect.width * zoom;
    let h = image_rect.rect.height * zoom;

    canvas.paint_quad(quad(
        Bounds::new(point(px(x), px(y)), size(px(w), px(h))),
        Corners::default(),
        rgb(0xE7E2D8),
        Edges::all(px(1.0)),
        rgb(0xA89F8F),
        BorderStyle::Solid,
    ));
}

fn draw_annotation(
    canvas: &mut gpui::Canvas,
    annotation: &PdfAnnotation,
    zoom: f32,
    page_height: f32,
) {
    use gpui::PathBuilder;

    match annotation {
        PdfAnnotation::Highlight { rects, color, .. } => {
            let highlight_color = gpui::hsla(
                (color.r as f32 * 0.35 + 255.0 * 0.65) / 255.0,
                (color.g as f32 * 0.35 + 255.0 * 0.65) / 255.0,
                (color.b as f32 * 0.35 + 255.0 * 0.65) / 255.0,
                1.0,
            );
            for rect in rects {
                let x = rect.x * zoom;
                let y = (page_height - rect.bottom()) * zoom;
                let w = rect.width * zoom;
                let h = rect.height * zoom;
                canvas.paint_quad(quad(
                    Bounds::new(point(px(x), px(y)), size(px(w), px(h))),
                    Corners::default(),
                    highlight_color,
                    Edges::default(),
                    gpui::transparent_black(),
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
                let x = p.x * zoom;
                let y = (page_height - p.y) * zoom;
                if i == 0 {
                    builder.move_to(point(px(x), px(y)));
                } else {
                    builder.line_to(point(px(x), px(y)));
                }
            }
            if let Ok(path) = builder.build() {
                canvas.paint_path(path, gpui::hsla(
                    color.r as f32 / 255.0,
                    color.g as f32 / 255.0,
                    color.b as f32 / 255.0,
                    1.0,
                ));
            }
        }
        PdfAnnotation::Note { position, color, .. } => {
            let x = position.x * zoom;
            let y = (page_height - position.y) * zoom;
            let w = 18.0 * zoom;
            let h = 18.0 * zoom;
            canvas.paint_quad(quad(
                Bounds::new(point(px(x), px(y)), size(px(w), px(h))),
                Corners::default(),
                gpui::hsla(
                    color.r as f32 / 255.0,
                    color.g as f32 / 255.0,
                    color.b as f32 / 255.0,
                    1.0,
                ),
                Edges::all(px(1.0)),
                gpui::hsla(0.0, 0.0, 0.0, 1.0),
                BorderStyle::Solid,
            ));
        }
    }
}

/// Get a GPUI font for a PDF font face.
pub fn font_for_face(face: &office_io::pdf::fonts::PdfFontFace, _size: f32) -> Font {
    let mut font = match face {
        office_io::pdf::fonts::PdfFontFace::Helvetica
        | office_io::pdf::fonts::PdfFontFace::HelveticaBold
        | office_io::pdf::fonts::PdfFontFace::HelveticaOblique
        | office_io::pdf::fonts::PdfFontFace::HelveticaBoldOblique => {
            gpui::font(".SystemUIFont")
        }
        office_io::pdf::fonts::PdfFontFace::TimesRoman
        | office_io::pdf::fonts::PdfFontFace::TimesBold
        | office_io::pdf::fonts::PdfFontFace::TimesItalic
        | office_io::pdf::fonts::PdfFontFace::TimesBoldItalic => {
            gpui::font("Georgia")
        }
        office_io::pdf::fonts::PdfFontFace::Courier
        | office_io::pdf::fonts::PdfFontFace::CourierBold
        | office_io::pdf::fonts::PdfFontFace::CourierOblique
        | office_io::pdf::fonts::PdfFontFace::CourierBoldOblique => {
            gpui::font("Monospace")
        }
    };

    match face {
        office_io::pdf::fonts::PdfFontFace::HelveticaBold
        | office_io::pdf::fonts::PdfFontFace::HelveticaBoldOblique
        | office_io::pdf::fonts::PdfFontFace::TimesBold
        | office_io::pdf::fonts::PdfFontFace::TimesBoldItalic
        | office_io::pdf::fonts::PdfFontFace::CourierBold
        | office_io::pdf::fonts::PdfFontFace::CourierBoldOblique => {
            font.weight = FontWeight::BOLD;
        }
        _ => {}
    }

    match face {
        office_io::pdf::fonts::PdfFontFace::HelveticaOblique
        | office_io::pdf::fonts::PdfFontFace::HelveticaBoldOblique
        | office_io::pdf::fonts::PdfFontFace::TimesItalic
        | office_io::pdf::fonts::PdfFontFace::TimesBoldItalic
        | office_io::pdf::fonts::PdfFontFace::CourierOblique
        | office_io::pdf::fonts::PdfFontFace::CourierBoldOblique => {
            font.style = gpui::FontStyle::Italic;
        }
        _ => {}
    }

    font
}

/// Draw the page viewport (visible portion of current page).
pub fn draw_page_viewport(
    window: &mut Window,
    state: &PdfEditorState,
    bounds: Bounds<Pixels>,
    cx: &mut App,
) {
    let Some(page) = state.current_page_ref() else {
        return;
    };

    // Draw page backdrop (canvas backdrop)
    window.paint_quad(quad(
        bounds,
        Corners::default(),
        rgb(0x2A2D34),
        Edges::default(),
        gpui::transparent_black(),
        BorderStyle::Solid,
    ));

    // Draw page shadow
    let page_width_px = page.width * state.model.zoom;
    let page_height_px = page.height * state.model.zoom;
    let page_x = bounds.left() + px((f32::from(bounds.size.width) - page_width_px) / 2.0 - state.model.scroll_offset.x);
    let page_y = bounds.top() + px((f32::from(bounds.size.height) - page_height_px) / 2.0 - state.model.scroll_offset.y);

    // Drop shadow
    let shadow_bounds = Bounds::new(
        point(page_x + px(4.0), page_y + px(4.0)),
        size(px(page_width_px), px(page_height_px)),
    );
    window.paint_quad(quad(
        shadow_bounds,
        Corners::default(),
        rgb(0x00000033),
        Edges::default(),
        gpui::transparent_black(),
        BorderStyle::Solid,
    ));

    // Page background
    let page_bounds = Bounds::new(point(page_x, page_y), size(px(page_width_px), px(page_height_px)));
    window.paint_quad(quad(
        page_bounds,
        Corners::default(),
        rgb(0xFFFFFF),
        Edges::all(px(1.0)),
        rgb(0xCCCCCC),
        BorderStyle::Solid,
    ));

    // Try to get cached texture
    let key = CacheKey::new(state.model.current_page, state.model.zoom);
    if let Some(texture) = state.texture_cache.get(key) {
        // Draw cached texture - simplified for now
        window.paint_image(page_bounds, Corners::default(), texture.clone(), 0, false);
    } else {
        // Draw placeholder while loading
        draw_page_placeholder(window, page, state.model.zoom, page_bounds);
    }

    // Draw annotations overlay (always live, not cached)
    for annotation in state.annotations_for_page(state.model.current_page) {
        draw_annotation_overlay(window, annotation, state.model.zoom, page_height_px, page_x, page_y);
    }

    // Draw active tool preview
    draw_tool_preview(window, state, page_x, page_y, page_height_px);
}

fn draw_page_placeholder(
    window: &mut Window,
    page: &PdfPage,
    zoom: f32,
    bounds: Bounds<Pixels>,
) {
    for item in &page.items {
        match item {
            PdfItem::Text(text) => {
                let x = bounds.left() + px(text.x * zoom);
                let y = bounds.top() + px((page.height - text.y) * zoom);
                let w = px(text.text.len() as f32 * text.size * 0.5 * zoom);
                let h = px(text.size * 1.2 * zoom);
                window.paint_quad(quad(
                    Bounds::new(point(x, y), size(w, h)),
                    Corners::default(),
                    rgb(0xE0E0E0),
                    Edges::default(),
                    gpui::transparent_black(),
                    BorderStyle::Solid,
                ));
            }
            PdfItem::Path(path) => {
                if path.fill.is_some() {
                    for i in 0..path.points.len().saturating_sub(2) {
                        let p0 = &path.points[0];
                        let p1 = &path.points[i + 1];
                        let p2 = &path.points[i + 2];
                    }
                }
            }
            PdfItem::Image(_) => {
                // Draw image placeholder
            }
        }
    }
}

fn draw_annotation_overlay(
    window: &mut Window,
    annotation: &PdfAnnotation,
    zoom: f32,
    page_height_px: f32,
    page_x: Pixels,
    page_y: Pixels,
) {
    use gpui::PathBuilder;

    match annotation {
        PdfAnnotation::Highlight { rects, color, .. } => {
            let highlight_color = gpui::hsla(
                (color.r as f32 * 0.35 + 255.0 * 0.65) / 255.0,
                (color.g as f32 * 0.35 + 255.0 * 0.65) / 255.0,
                (color.b as f32 * 0.35 + 255.0 * 0.65) / 255.0,
                1.0,
            );
            for rect in rects {
                let x = page_x + px(rect.x * zoom);
                let y = page_y + px((page_height_px - rect.bottom() * zoom));
                let w = px(rect.width * zoom);
                let h = px(rect.height * zoom);
                window.paint_quad(quad(
                    Bounds::new(point(x, y), size(w, h)),
                    Corners::default(),
                    highlight_color,
                    Edges::default(),
                    gpui::transparent_black(),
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
                let y = page_y + px((page_height_px - p.y * zoom));
                if i == 0 {
                    builder.move_to(point(x, y));
                } else {
                    builder.line_to(point(x, y));
                }
            }
            if let Ok(path) = builder.build() {
                window.paint_path(path, gpui::hsla(
                    color.r as f32 / 255.0,
                    color.g as f32 / 255.0,
                    color.b as f32 / 255.0,
                    1.0,
                ));
            }
        }
        PdfAnnotation::Note { position, color, .. } => {
            let x = page_x + px(position.x * zoom);
            let y = page_y + px((page_height_px - position.y * zoom));
            let w = px(18.0 * zoom);
            let h = px(18.0 * zoom);
            window.paint_quad(quad(
                Bounds::new(point(x, y), size(w, h)),
                Corners::default(),
                gpui::hsla(
                    color.r as f32 / 255.0,
                    color.g as f32 / 255.0,
                    color.b as f32 / 255.0,
                    1.0,
                ),
                Edges::all(px(1.0)),
                gpui::hsla(0.0, 0.0, 0.0, 1.0),
                BorderStyle::Solid,
            ));
        }
    }
}

fn draw_tool_preview(
    window: &mut Window,
    state: &PdfEditorState,
    page_x: Pixels,
    page_y: Pixels,
    page_height_px: f32,
) {
    use gpui::PathBuilder;

    if let Some((start, rect)) = state.active_highlight {
        let highlight_color = gpui::hsla(1.0, 1.0, 0.0, 1.0); // Yellow
        let x = page_x + px(rect.x * state.model.zoom);
        let y = page_y + px((page_height_px - rect.bottom() * state.model.zoom));
        let w = px(rect.width * state.model.zoom);
        let h = px(rect.height * state.model.zoom);
        window.paint_quad(quad(
            Bounds::new(point(x, y), size(w, h)),
            Corners::default(),
            highlight_color,
            Edges::all(px(1.0)),
            gpui::hsla(1.0, 0.78, 0.0, 1.0),
            BorderStyle::Dashed,
        ));
    }

    if let Some(points) = &state.active_ink {
        if points.len() >= 2 {
            let mut builder = PathBuilder::stroke(px(2.0));
            for (i, p) in points.iter().enumerate() {
                let x = page_x + px(p.x * state.model.zoom);
                let y = page_y + px((page_height_px - p.y * state.model.zoom));
                if i == 0 {
                    builder.move_to(point(x, y));
                } else {
                    builder.line_to(point(x, y));
                }
            }
            if let Ok(path) = builder.build() {
                window.paint_path(path, gpui::hsla(0.0, 0.0, 1.0, 1.0));
            }
        }
    }

    if let Some(pos) = state.pending_note {
        let x = page_x + px(pos.x * state.model.zoom);
        let y = page_y + px((page_height_px - pos.y * state.model.zoom));
        let w = px(18.0 * state.model.zoom);
        let h = px(18.0 * state.model.zoom);
        window.paint_quad(quad(
            Bounds::new(point(x, y), size(w, h)),
            Corners::default(),
            gpui::hsla(1.0, 1.0, 0.0, 1.0),
            Edges::all(px(2.0)),
            gpui::hsla(0.0, 0.0, 0.0, 1.0),
            BorderStyle::Dashed,
        ));
    }
}