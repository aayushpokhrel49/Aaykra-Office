//! Shared vector canvas used by Slides and the PDF annotation overlay.
//!
//! The canvas owns no document state. Editors keep their model and hand a
//! [`Scene`] to [`paint_scene`], which draws every object through GPUI's low
//! level `canvas()` API. Hit testing, selection handles, resizing, and z-order
//! are pure geometry so they can be unit tested without a window.

mod geometry;
mod paint;
mod scene;

pub use geometry::{
    Handle, corner_handles, handle_at, rect_contains, rect_from_points, rect_intersects,
    resize_rect,
};
pub use paint::{PaintOptions, paint_scene, paint_selection};
pub use scene::{
    InkStroke, ObjectKind, Scene, SceneObject, Selection, default_fill_for, default_stroke,
};
