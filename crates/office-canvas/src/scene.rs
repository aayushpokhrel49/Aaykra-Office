//! Editable scene graph shared by slide editing and PDF markup.

use office_core::{DocColor, DocPoint, DocRect, InlineRun, TextFrame};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectKind {
    Text,
    Rectangle,
    Ellipse,
    Triangle,
    Line,
    Arrow,
    Image,
    Ink,
}

impl ObjectKind {
    pub fn is_shape(self) -> bool {
        matches!(
            self,
            Self::Rectangle | Self::Ellipse | Self::Triangle | Self::Line | Self::Arrow
        )
    }

    pub fn is_text(self) -> bool {
        self == Self::Text
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Rectangle => "Rectangle",
            Self::Ellipse => "Ellipse",
            Self::Triangle => "Triangle",
            Self::Line => "Line",
            Self::Arrow => "Arrow",
            Self::Image => "Image",
            Self::Ink => "Ink",
        }
    }
}

#[derive(Clone, Debug)]
pub struct InkStroke {
    pub points: Vec<DocPoint>,
    pub color: DocColor,
    pub width: f32,
}

impl InkStroke {
    pub fn bounds(&self) -> DocRect {
        let mut min = DocPoint::new(f32::MAX, f32::MAX);
        let mut max = DocPoint::new(f32::MIN, f32::MIN);
        for point in &self.points {
            min.x = min.x.min(point.x);
            min.y = min.y.min(point.y);
            max.x = max.x.max(point.x);
            max.y = max.y.max(point.y);
        }
        if self.points.is_empty() {
            return DocRect::new(0.0, 0.0, 1.0, 1.0);
        }
        DocRect::new(
            min.x - self.width,
            min.y - self.width,
            (max.x - min.x + self.width * 2.0).max(1.0),
            (max.y - min.y + self.width * 2.0).max(1.0),
        )
    }
}

#[derive(Clone, Debug)]
pub struct SceneObject {
    pub id: u64,
    pub kind: ObjectKind,
    pub rect: DocRect,
    pub rotation: f32,
    pub fill: Option<DocColor>,
    pub stroke: Option<DocColor>,
    pub stroke_width: f32,
    pub corner_radius: f32,
    pub text: Option<TextFrame>,
    pub image_path: Option<String>,
    pub ink: Option<InkStroke>,
    pub z: i32,
    pub locked: bool,
}

impl SceneObject {
    pub fn new(id: u64, kind: ObjectKind, rect: DocRect) -> Self {
        Self {
            id,
            kind,
            rect,
            rotation: 0.0,
            fill: default_fill_for(kind),
            stroke: default_stroke(kind),
            stroke_width: 1.5,
            corner_radius: 0.0,
            text: kind.is_text().then(|| {
                let mut frame = TextFrame::default();
                frame.set_plain_text("Type something");
                frame
            }),
            image_path: None,
            ink: None,
            z: 0,
            locked: false,
        }
    }

    pub fn plain_text(&self) -> String {
        self.text
            .as_ref()
            .map(TextFrame::plain_text)
            .unwrap_or_default()
    }

    pub fn set_text(&mut self, text: impl Into<String>) {
        let frame = self.text.get_or_insert_with(TextFrame::default);
        frame.set_plain_text(text);
    }

    pub fn runs(&self) -> &[InlineRun] {
        self.text
            .as_ref()
            .map(|frame| frame.runs.as_slice())
            .unwrap_or(&[])
    }

    pub fn contains(&self, point: DocPoint) -> bool {
        if self.kind == ObjectKind::Ink {
            return self
                .ink
                .as_ref()
                .map(|ink| {
                    ink.points.iter().any(|candidate| {
                        (candidate.x - point.x).abs() <= ink.width + 3.0
                            && (candidate.y - point.y).abs() <= ink.width + 3.0
                    })
                })
                .unwrap_or(false);
        }
        super::geometry::rect_contains(self.rect, point)
    }
}

pub fn default_fill_for(kind: ObjectKind) -> Option<DocColor> {
    match kind {
        ObjectKind::Text => None,
        ObjectKind::Line | ObjectKind::Arrow | ObjectKind::Ink => None,
        ObjectKind::Image => Some(DocColor::from_hex("#E7E2D8").unwrap_or(DocColor::WHITE)),
        _ => Some(DocColor::from_hex("#DCE7F7").unwrap_or(DocColor::WHITE)),
    }
}

pub fn default_stroke(kind: ObjectKind) -> Option<DocColor> {
    match kind {
        ObjectKind::Text | ObjectKind::Image => None,
        _ => Some(DocColor::from_hex("#5B7DA8").unwrap_or(DocColor::BLACK)),
    }
}

#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub objects: Vec<SceneObject>,
    next_id: u64,
}

impl Scene {
    pub fn new() -> Self {
        Self {
            objects: Vec::new(),
            next_id: 1,
        }
    }

    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_id.max(1);
        self.next_id = id.saturating_add(1);
        id
    }

    pub fn observe_id(&mut self, id: u64) {
        self.next_id = self.next_id.max(id.saturating_add(1));
    }

    pub fn add(&mut self, mut object: SceneObject) -> u64 {
        if object.id == 0 {
            object.id = self.alloc_id();
        } else {
            self.observe_id(object.id);
        }
        if object.z == 0
            && let Some(max) = self.objects.iter().map(|existing| existing.z).max()
        {
            object.z = max + 1;
        }
        let id = object.id;
        self.objects.push(object);
        id
    }

    pub fn remove(&mut self, id: u64) -> Option<SceneObject> {
        let index = self.objects.iter().position(|object| object.id == id)?;
        Some(self.objects.remove(index))
    }

    pub fn object(&self, id: u64) -> Option<&SceneObject> {
        self.objects.iter().find(|object| object.id == id)
    }

    pub fn object_mut(&mut self, id: u64) -> Option<&mut SceneObject> {
        self.objects.iter_mut().find(|object| object.id == id)
    }

    pub fn sorted(&self) -> Vec<&SceneObject> {
        let mut objects = self.objects.iter().collect::<Vec<_>>();
        objects.sort_by_key(|object| (object.z, object.id));
        objects
    }

    /// Topmost object under `point`, ignoring locked objects.
    pub fn hit_test(&self, point: DocPoint) -> Option<u64> {
        let mut candidates = self
            .objects
            .iter()
            .filter(|object| !object.locked && object.contains(point))
            .collect::<Vec<_>>();
        candidates.sort_by_key(|object| (object.z, object.id));
        candidates.last().map(|object| object.id)
    }

    pub fn objects_in_rect(&self, rect: DocRect) -> Vec<u64> {
        let mut objects = self
            .objects
            .iter()
            .filter(|object| !object.locked && super::geometry::rect_intersects(object.rect, rect))
            .collect::<Vec<_>>();
        objects.sort_by_key(|object| (object.z, object.id));
        objects.into_iter().map(|object| object.id).collect()
    }

    pub fn bounds_of(&self, ids: &[u64]) -> Option<DocRect> {
        let mut bounds: Option<DocRect> = None;
        for id in ids {
            if let Some(object) = self.object(*id) {
                bounds = Some(match bounds {
                    Some(existing) => {
                        let left = existing.x.min(object.rect.x);
                        let top = existing.y.min(object.rect.y);
                        let right = existing.right().max(object.rect.right());
                        let bottom = existing.bottom().max(object.rect.bottom());
                        DocRect::new(left, top, right - left, bottom - top)
                    }
                    None => object.rect,
                });
            }
        }
        bounds
    }

    pub fn move_by(&mut self, ids: &[u64], delta: DocPoint) {
        for id in ids {
            if let Some(object) = self.object_mut(*id)
                && !object.locked
            {
                object.rect.x += delta.x;
                object.rect.y += delta.y;
                if let Some(ink) = &mut object.ink {
                    for point in &mut ink.points {
                        point.x += delta.x;
                        point.y += delta.y;
                    }
                }
            }
        }
    }

    pub fn bring_forward(&mut self, id: u64) {
        let Some(index) = self.objects.iter().position(|object| object.id == id) else {
            return;
        };
        let z = self.objects[index].z;
        if let Some(next) = self
            .objects
            .iter()
            .filter(|object| object.z > z)
            .map(|object| object.z)
            .min()
        {
            self.objects[index].z = next;
            for (other_index, object) in self.objects.iter_mut().enumerate() {
                if other_index != index && object.z == next {
                    object.z = z;
                }
            }
        }
    }

    pub fn send_backward(&mut self, id: u64) {
        let Some(index) = self.objects.iter().position(|object| object.id == id) else {
            return;
        };
        let z = self.objects[index].z;
        if let Some(previous) = self
            .objects
            .iter()
            .filter(|object| object.z < z)
            .map(|object| object.z)
            .max()
        {
            self.objects[index].z = previous;
            for (other_index, object) in self.objects.iter_mut().enumerate() {
                if other_index != index && object.z == previous {
                    object.z = z;
                }
            }
        }
    }

    pub fn bring_to_front(&mut self, id: u64) {
        let max = self.objects.iter().map(|object| object.z).max().unwrap_or(0);
        if let Some(object) = self.object_mut(id) {
            object.z = max + 1;
        }
    }

    pub fn send_to_back(&mut self, id: u64) {
        let min = self.objects.iter().map(|object| object.z).min().unwrap_or(0);
        if let Some(object) = self.object_mut(id) {
            object.z = min - 1;
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Selection {
    pub ids: Vec<u64>,
    pub primary: Option<u64>,
}

impl Selection {
    pub fn single(id: u64) -> Self {
        Self {
            ids: vec![id],
            primary: Some(id),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub fn contains(&self, id: u64) -> bool {
        self.ids.contains(&id)
    }

    pub fn select(&mut self, id: u64) {
        self.ids = vec![id];
        self.primary = Some(id);
    }

    pub fn toggle(&mut self, id: u64) {
        if let Some(index) = self.ids.iter().position(|candidate| *candidate == id) {
            self.ids.remove(index);
            if self.primary == Some(id) {
                self.primary = self.ids.last().copied();
            }
        } else {
            self.ids.push(id);
            self.primary = Some(id);
        }
    }

    pub fn clear(&mut self) {
        self.ids.clear();
        self.primary = None;
    }
}
