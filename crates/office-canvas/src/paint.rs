//! Low-level GPUI painting for canvases. Everything is drawn into one
//! `canvas()` primitive, which keeps large slides and annotation overlays
//! cheap to render.

use gpui::{
    App, BorderStyle, Bounds, Corners, Edges, Font, FontStyle, FontWeight, Hsla, PathBuilder,
    Pixels, Point, SharedString, TextRun, Window, point, px, quad, size,
};
use office_core::{DocColor, DocPoint, DocRect, InlineStyle};

use crate::geometry::corner_handles;
use crate::scene::{ObjectKind, Scene, SceneObject};

#[derive(Clone, Copy, Debug)]
pub struct PaintOptions {
    /// Document units are multiplied by this factor.
    pub scale: f32,
    /// Selection outline colour.
    pub selection: Hsla,
    /// Handle fill colour.
    pub handle_fill: Hsla,
    /// Handle border colour.
    pub handle_border: Hsla,
    /// Paint selection chrome.
    pub show_selection: bool,
    /// Paint object text.
    pub show_text: bool,
}

fn rect_to_bounds(origin: Point<Pixels>, scale: f32, rect: DocRect) -> Bounds<Pixels> {
    Bounds::new(
        point(
            origin.x + px(rect.x * scale),
            origin.y + px(rect.y * scale),
        ),
        size(
            px((rect.width * scale).max(1.0)),
            px((rect.height * scale).max(1.0)),
        ),
    )
}

fn to_point(origin: Point<Pixels>, scale: f32, point: DocPoint) -> Point<Pixels> {
    point2(
        origin.x + px(point.x * scale),
        origin.y + px(point.y * scale),
    )
}

fn point2(x: Pixels, y: Pixels) -> Point<Pixels> {
    Point { x, y }
}

fn hsla(color: DocColor) -> Hsla {
    color.to_hsla()
}

fn paint_rect(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    radius: Pixels,
    fill: Option<DocColor>,
    stroke: Option<DocColor>,
    stroke_width: f32,
    scale: f32,
) {
    let border_widths = if stroke.is_some() {
        Edges::all(px((stroke_width * scale).max(1.0)))
    } else {
        Edges::all(px(0.0))
    };
    window.paint_quad(quad(
        bounds,
        Corners::all(radius),
        fill.map(hsla).unwrap_or(gpui::transparent_black()),
        border_widths,
        stroke.map(hsla).unwrap_or(gpui::transparent_black()),
        BorderStyle::Solid,
    ));
}

fn paint_polygon(
    window: &mut Window,
    points: &[Point<Pixels>],
    fill: Option<DocColor>,
    stroke: Option<DocColor>,
    stroke_width: f32,
    closed: bool,
) {
    if points.len() < 2 {
        return;
    }
    if let Some(fill) = fill {
        let mut builder = PathBuilder::fill();
        builder.move_to(points[0]);
        for point in points.iter().skip(1) {
            builder.line_to(*point);
        }
        if closed {
            builder.close();
        }
        if let Ok(path) = builder.build() {
            window.paint_path(path, hsla(fill));
        }
    }
    if let Some(stroke) = stroke {
        let mut builder = PathBuilder::stroke(px(stroke_width.max(0.5)));
        builder.move_to(points[0]);
        for point in points.iter().skip(1) {
            builder.line_to(*point);
        }
        if closed {
            builder.close();
        }
        if let Ok(path) = builder.build() {
            window.paint_path(path, hsla(stroke));
        }
    }
}

fn text_lines(text: &str, max_width: f32, size: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        if paragraph.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut current = String::new();
        let mut width = 0.0f32;
        for word in paragraph.split(' ') {
            let word_width = estimate_width(word, size);
            let space = if current.is_empty() { 0.0 } else { estimate_width(" ", size) };
            if width + space + word_width > max_width && !current.is_empty() {
                lines.push(std::mem::take(&mut current));
                width = 0.0;
            }
            if !current.is_empty() {
                current.push(' ');
                width += space;
            }
            current.push_str(word);
            width += word_width;
        }
        lines.push(current);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn estimate_width(text: &str, size: f32) -> f32 {
    text.chars()
        .map(|ch| match ch {
            ' ' => 0.28,
            'i' | 'l' | '.' | ',' | ':' | ';' | '\'' => 0.26,
            'm' | 'w' | 'M' | 'W' => 0.82,
            _ => 0.53,
        })
        .sum::<f32>()
        * size
}

fn font_for(style: &InlineStyle) -> Font {
    let mut font = gpui::font(style.font_family.clone().unwrap_or_else(|| ".SystemUIFont".into()));
    if style.bold {
        font.weight = FontWeight::BOLD;
    }
    if style.italic {
        font.style = FontStyle::Italic;
    }
    font
}

fn paint_text_frame(
    window: &mut Window,
    origin: Point<Pixels>,
    scale: f32,
    object: &SceneObject,
    cx: &mut App,
) {
    let Some(frame) = &object.text else {
        return;
    };
    let style = frame
        .runs
        .first()
        .map(|run| run.style.clone())
        .unwrap_or_default();
    let size = style.font_size.unwrap_or(20.0);
    let color = style.color.unwrap_or(DocColor::BLACK);
    let padding = frame.padding.max(2.0);
    let width = (object.rect.width - padding * 2.0).max(8.0);
    let lines = text_lines(&frame.plain_text(), width, size);
    let line_height = (size * frame.line_height.max(1.0)).max(size);
    let total = lines.len() as f32 * line_height;
    let start_y = match frame.vertical_align {
        office_core::VerticalAlign::Top => object.rect.y + padding,
        office_core::VerticalAlign::Middle => {
            object.rect.y + (object.rect.height - total) * 0.5
        }
        office_core::VerticalAlign::Bottom => object.rect.bottom() - padding - total,
    };
    let font = font_for(&style);
    for (index, line) in lines.iter().enumerate() {
        if line.is_empty() {
            continue;
        }
        let line_width = estimate_width(line, size);
        let x = match frame.align {
            office_core::TextAlign::Center => {
                object.rect.x + padding + (width - line_width) * 0.5
            }
            office_core::TextAlign::Right => object.rect.x + padding + width - line_width,
            _ => object.rect.x + padding,
        };
        let baseline = start_y + index as f32 * line_height + size * 0.82;
        let shaped = window.text_system().shape_line(
            SharedString::from(line.clone()),
            px(size * scale),
            &[TextRun {
                len: line.len(),
                font: font.clone(),
                color: hsla(color),
                background_color: None,
                underline: None,
                strikethrough: None,
            }],
            None,
        );
        let paint_origin = point(
            origin.x + px(x * scale),
            origin.y + px(baseline * scale) - px(size * scale * 0.82),
        );
        let _ = shaped.paint(paint_origin, px(line_height * scale), window, cx);
    }
}

fn paint_object(
    window: &mut Window,
    origin: Point<Pixels>,
    scale: f32,
    object: &SceneObject,
    options: &PaintOptions,
    cx: &mut App,
) {
    let bounds = rect_to_bounds(origin, scale, object.rect);
    let stroke_width = object.stroke_width.max(0.5) * scale;
    match object.kind {
        ObjectKind::Rectangle => {
            paint_rect(
                window,
                bounds,
                px(object.corner_radius * scale),
                object.fill,
                object.stroke,
                object.stroke_width,
                scale,
            );
        }
        ObjectKind::Ellipse => {
            paint_rect(
                window,
                bounds,
                px(f32::from(bounds.size.height.min(bounds.size.width)) * 0.5),
                object.fill,
                object.stroke,
                object.stroke_width,
                scale,
            );
        }
        ObjectKind::Triangle => {
            let points = [
                point(bounds.center().x, bounds.top()),
                point(bounds.right(), bounds.bottom()),
                point(bounds.left(), bounds.bottom()),
            ];
            paint_polygon(
                window,
                &points,
                object.fill,
                object.stroke,
                stroke_width,
                true,
            );
        }
        ObjectKind::Line | ObjectKind::Arrow => {
            let from = to_point(origin, scale, DocPoint::new(object.rect.x, object.rect.y));
            let to = to_point(
                origin,
                scale,
                DocPoint::new(object.rect.right(), object.rect.bottom()),
            );
            let color = object.stroke.unwrap_or(DocColor::BLACK);
            let mut builder = PathBuilder::stroke(px(stroke_width.max(1.0)));
            builder.move_to(from);
            builder.line_to(to);
            if let Ok(path) = builder.build() {
                window.paint_path(path, hsla(color));
            }
            if object.kind == ObjectKind::Arrow {
                let dx = f32::from(to.x - from.x);
                let dy = f32::from(to.y - from.y);
                let angle = dy.atan2(dx);
                let length = 14.0 * scale;
                let left = point(
                    to.x - px(angle.cos() * length - angle.sin() * length * 0.5),
                    to.y - px(angle.sin() * length + angle.cos() * length * 0.5),
                );
                let right = point(
                    to.x - px(angle.cos() * length + angle.sin() * length * 0.5),
                    to.y - px(angle.sin() * length - angle.cos() * length * 0.5),
                );
                paint_polygon(window, &[to, left, right], Some(color), None, 0.0, true);
            }
        }
        ObjectKind::Image => {
            paint_rect(
                window,
                bounds,
                px(6.0),
                object.fill,
                object.stroke,
                object.stroke_width,
                scale,
            );
            let shaped = window.text_system().shape_line(
                SharedString::from("IMAGE"),
                px(11.0),
                &[TextRun {
                    len: 5,
                    font: gpui::font(".SystemUIFont"),
                    color: gpui::rgb(0x8A8275).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }],
                None,
            );
            let _ = shaped.paint(
                point(bounds.left() + px(10.0), bounds.top() + px(8.0)),
                px(14.0),
                window,
                cx,
            );
        }
        ObjectKind::Ink => {
            if let Some(ink) = &object.ink {
                if ink.points.len() > 1 {
                    let mut builder = PathBuilder::stroke(px((ink.width * scale).max(1.0)));
                    for (index, point) in ink.points.iter().enumerate() {
                        let p = to_point(origin, scale, *point);
                        if index == 0 {
                            builder.move_to(p);
                        } else {
                            builder.line_to(p);
                        }
                    }
                    if let Ok(path) = builder.build() {
                        window.paint_path(path, hsla(ink.color));
                    }
                }
            }
        }
        ObjectKind::Text => {
            if object.fill.is_some() || object.stroke.is_some() {
                paint_rect(
                    window,
                    bounds,
                    px(object.corner_radius * scale),
                    object.fill,
                    object.stroke,
                    object.stroke_width,
                    scale,
                );
            }
            if options.show_text {
                paint_text_frame(window, origin, scale, object, cx);
            }
        }
    }
}

/// Paint every object in z-order.
pub fn paint_scene(
    scene: &Scene,
    origin: Point<Pixels>,
    options: &PaintOptions,
    window: &mut Window,
    cx: &mut App,
) {
    for object in scene.sorted() {
        paint_object(window, origin, options.scale, object, options, cx);
    }
}

/// Paint the selection rectangle and its eight resize handles.
pub fn paint_selection(
    rect: DocRect,
    origin: Point<Pixels>,
    scale: f32,
    options: &PaintOptions,
    window: &mut Window,
) {
    let bounds = rect_to_bounds(origin, scale, rect);
    window.paint_quad(quad(
        Bounds::new(
            point(bounds.left() - px(1.0), bounds.top() - px(1.0)),
            size(bounds.size.width + px(2.0), bounds.size.height + px(2.0)),
        ),
        Corners::default(),
        gpui::transparent_black(),
        Edges::all(px(1.5)),
        options.selection,
        BorderStyle::Solid,
    ));
    let handle_size = 7.0;
    for (_, handle) in corner_handles(rect, handle_size / scale.max(0.001)) {
        let handle_bounds = rect_to_bounds(origin, scale, handle);
        window.paint_quad(quad(
            handle_bounds,
            Corners::all(px(1.5)),
            options.handle_fill,
            Edges::all(px(1.0)),
            options.handle_border,
            BorderStyle::Solid,
        ));
    }
}
