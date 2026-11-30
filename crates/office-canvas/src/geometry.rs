//! Pure canvas geometry: handles, hit tests, and rectangle transforms.

use office_core::{DocPoint, DocRect};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Handle {
    NorthWest,
    North,
    NorthEast,
    East,
    SouthEast,
    South,
    SouthWest,
    West,
}

impl Handle {
    pub const ALL: [Self; 8] = [
        Self::NorthWest,
        Self::North,
        Self::NorthEast,
        Self::East,
        Self::SouthEast,
        Self::South,
        Self::SouthWest,
        Self::West,
    ];

    pub fn cursor_name(self) -> &'static str {
        match self {
            Self::NorthWest | Self::SouthEast => "nwse-resize",
            Self::NorthEast | Self::SouthWest => "nesw-resize",
            Self::North | Self::South => "ns-resize",
            Self::East | Self::West => "ew-resize",
        }
    }
}

pub fn rect_contains(rect: DocRect, point: DocPoint) -> bool {
    point.x >= rect.x
        && point.y >= rect.y
        && point.x <= rect.right()
        && point.y <= rect.bottom()
}

pub fn rect_intersects(a: DocRect, b: DocRect) -> bool {
    a.x < b.right() && a.right() > b.x && a.y < b.bottom() && a.bottom() > b.y
}

pub fn rect_from_points(a: DocPoint, b: DocPoint) -> DocRect {
    DocRect::new(
        a.x.min(b.x),
        a.y.min(b.y),
        (a.x - b.x).abs(),
        (a.y - b.y).abs(),
    )
}

/// A handle's square in document coordinates.
pub fn handle_rect(rect: DocRect, handle: Handle, size: f32) -> DocRect {
    let (cx, cy) = match handle {
        Handle::NorthWest => (rect.x, rect.y),
        Handle::North => (rect.x + rect.width * 0.5, rect.y),
        Handle::NorthEast => (rect.right(), rect.y),
        Handle::East => (rect.right(), rect.y + rect.height * 0.5),
        Handle::SouthEast => (rect.right(), rect.bottom()),
        Handle::South => (rect.x + rect.width * 0.5, rect.bottom()),
        Handle::SouthWest => (rect.x, rect.bottom()),
        Handle::West => (rect.x, rect.y + rect.height * 0.5),
    };
    DocRect::new(cx - size * 0.5, cy - size * 0.5, size, size)
}

pub fn corner_handles(rect: DocRect, size: f32) -> [(Handle, DocRect); 8] {
    Handle::ALL.map(|handle| (handle, handle_rect(rect, handle, size)))
}

pub fn handle_at(rect: DocRect, point: DocPoint, size: f32) -> Option<Handle> {
    Handle::ALL
        .into_iter()
        .find(|handle| rect_contains(handle_rect(rect, *handle, size), point))
}

/// Resize a rectangle by dragging `handle` by `delta`. The opposite edge stays
/// fixed and the rectangle never inverts.
pub fn resize_rect(rect: DocRect, handle: Handle, delta: DocPoint) -> DocRect {
    let mut left = rect.x;
    let mut top = rect.y;
    let mut right = rect.right();
    let mut bottom = rect.bottom();

    match handle {
        Handle::NorthWest => {
            left += delta.x;
            top += delta.y;
        }
        Handle::North => top += delta.y,
        Handle::NorthEast => {
            right += delta.x;
            top += delta.y;
        }
        Handle::East => right += delta.x,
        Handle::SouthEast => {
            right += delta.x;
            bottom += delta.y;
        }
        Handle::South => bottom += delta.y,
        Handle::SouthWest => {
            left += delta.x;
            bottom += delta.y;
        }
        Handle::West => left += delta.x,
    }

    let left = left.min(right - 8.0);
    let top = top.min(bottom - 8.0);
    DocRect::new(left, top, (right - left).max(8.0), (bottom - top).max(8.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_keeps_opposite_corner() {
        let rect = DocRect::new(10.0, 10.0, 100.0, 50.0);
        let resized = resize_rect(rect, Handle::SouthEast, DocPoint::new(20.0, 10.0));
        assert_eq!(resized.x, 10.0);
        assert_eq!(resized.y, 10.0);
        assert!((resized.width - 120.0).abs() < 0.001);
        assert!((resized.height - 60.0).abs() < 0.001);
    }

    #[test]
    fn handles_hit_their_centres() {
        let rect = DocRect::new(0.0, 0.0, 100.0, 100.0);
        assert_eq!(
            handle_at(rect, DocPoint::new(100.0, 0.0), 8.0),
            Some(Handle::NorthEast)
        );
        assert_eq!(handle_at(rect, DocPoint::new(50.0, 50.0), 8.0), None);
    }
}
