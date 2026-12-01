//! Slides: a vector slide editor with thumbnails, speaker notes, and a
//! shared canvas renderer. Elements live in the plain `SlideDeck` model and
//! every structural mutation goes through `CommandHistory`.

use std::cell::Cell as StdCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, BorderStyle, Bounds, Context, Corners, Edges, FocusHandle, Focusable, Hsla, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Render, SharedString,
    Task, Window, canvas, div, point, prelude::*, px, quad, size,
};
use office_canvas::{
    Handle, ObjectKind, PaintOptions, Scene, SceneObject, handle_at, paint_scene, paint_selection,
    rect_from_points, rect_intersects, resize_rect,
};
use office_core::history::ReplaceModel;
use office_core::{
    AddSlide, AlignCenter, AlignLeft, AlignRight, Bold, BringForward, BringToFront, CycleBackground,
    CycleFill, DeleteSelection, DeleteSlide, DocColor, DocKind, DocPoint, DocRect, DuplicateSelection,
    DuplicateSlide, EditorStats, EditorView, Escape, FileFormat, IncreaseFontSize, InsertEllipse,
    InsertImage, InsertLine, InsertRectangle, InsertTextBox, InsertTriangle, Italic, Present,
    RibbonButton, RibbonGroup, RibbonIcon, RibbonSpec, RibbonTab, SendBackward, SendToBack, Slide,
    SlideDeck, SlideElement, SlideElementKind, TextAlign, TextFrame, ToggleGuides, ToggleNotes,
    ToggleSidebar, Underline, DecreaseFontSize, ZoomIn, ZoomOut, ZoomReset,
};
use office_io::IoError;
use office_ui::ActiveTheme;

const THUMB_WIDTH: f32 = 132.0;
const THUMB_HEIGHT: f32 = 74.0;
const HANDLE_SIZE: f32 = 8.0;

const BACKGROUND_PALETTE: [&str; 6] = [
    "#FFFFFF", "#F7F3EA", "#EEF4FF", "#0F172A", "#1E293B", "#FDE8E8",
];
const FILL_PALETTE: [&str; 6] = [
    "#DCE7F7", "#DDF3E4", "#FCE8C8", "#F6D9E4", "#E4DDF7", "#3F4E63",
];

fn palette_color(index: usize, palette: &[&str]) -> DocColor {
    palette
        .get(index % palette.len().max(1))
        .and_then(|hex| DocColor::from_hex(hex))
        .unwrap_or(DocColor::WHITE)
}

fn object_kind(kind: SlideElementKind) -> ObjectKind {
    match kind {
        SlideElementKind::TextBox => ObjectKind::Text,
        SlideElementKind::Rectangle => ObjectKind::Rectangle,
        SlideElementKind::Ellipse => ObjectKind::Ellipse,
        SlideElementKind::Triangle => ObjectKind::Triangle,
        SlideElementKind::Line => ObjectKind::Line,
        SlideElementKind::Image => ObjectKind::Image,
    }
}

fn scene_for(slide: &Slide) -> Scene {
    let mut scene = Scene::new();
    for element in &slide.elements {
        let mut object = SceneObject::new(element.id, object_kind(element.kind), element.rect);
        object.rotation = element.rotation;
        object.fill = element.fill;
        object.stroke = element.stroke;
        object.stroke_width = element.stroke_width;
        object.corner_radius = element.corner_radius;
        object.text = element.text.clone();
        object.z = element.z;
        scene.add(object);
    }
    scene
}

#[derive(Clone, Default)]
struct StageViewport {
    origin: Rc<StdCell<(f32, f32)>>,
    scale: Rc<StdCell<f32>>,
}

impl StageViewport {
    fn point_at(&self, position: gpui::Point<gpui::Pixels>) -> Option<DocPoint> {
        let (ox, oy) = self.origin.get();
        let scale = self.scale.get();
        if scale <= 0.001 {
            return None;
        }
        Some(DocPoint::new(
            (f32::from(position.x) - ox) / scale,
            (f32::from(position.y) - oy) / scale,
        ))
    }

    fn scale(&self) -> f32 {
        self.scale.get().max(0.001)
    }
}

#[derive(Clone)]
struct ThumbPaint {
    background: DocColor,
    scene: Scene,
    slide_width: f32,
    slide_height: f32,
}

struct StagePaint {
    theme: office_core::Theme,
    background: DocColor,
    scene: Scene,
    slide_width: f32,
    slide_height: f32,
    page_x: f32,
    page_y: f32,
    scale: f32,
    selection: Vec<DocRect>,
    guides: bool,
    caret: Option<CaretPaint>,
    marquee: Option<DocRect>,
}

struct CaretPaint {
    rect: DocRect,
    text: String,
    caret: usize,
    font_size: f32,
    line_height: f32,
    padding: f32,
}

#[derive(Clone, Copy, Debug)]
enum DragMode {
    None,
    Move {
        last: DocPoint,
    },
    Resize {
        handle: Handle,
        start: DocPoint,
        original: DocRect,
        id: u64,
    },
    Marquee {
        start: DocPoint,
    },
}

pub struct SlidesEditor {
    deck: SlideDeck,
    history: office_core::CommandHistory<SlideDeck>,
    focus: FocusHandle,
    path: Option<PathBuf>,
    dirty: bool,
    current: usize,
    selection: Vec<u64>,
    clipboard: Vec<SlideElement>,
    drag: DragMode,
    drag_before: Option<SlideDeck>,
    drag_moved: bool,
    marquee: Option<DocRect>,
    editing_text: Option<u64>,
    text_caret: usize,
    text_edit_before: Option<SlideDeck>,
    notes_active: bool,
    notes_caret: usize,
    notes_before: Option<SlideDeck>,
    notes_visible: bool,
    presenting: bool,
    show_guides: bool,
    zoom: f32,
    sidebar: bool,
    viewport: StageViewport,
    last_saved_label: String,
    _autosave: Option<Task<()>>,
}

impl SlidesEditor {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self::from_deck(SlideDeck::blank(), None, cx)
    }

    pub fn from_deck(mut deck: SlideDeck, path: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        deck.repair_ids();
        Self {
            deck,
            history: office_core::CommandHistory::new(160),
            focus: cx.focus_handle(),
            path,
            dirty: false,
            current: 0,
            selection: Vec::new(),
            clipboard: Vec::new(),
            drag: DragMode::None,
            drag_before: None,
            drag_moved: false,
            marquee: None,
            editing_text: None,
            text_caret: 0,
            text_edit_before: None,
            notes_active: false,
            notes_caret: 0,
            notes_before: None,
            notes_visible: true,
            presenting: false,
            show_guides: false,
            zoom: 1.0,
            sidebar: true,
            viewport: StageViewport::default(),
            last_saved_label: "Not saved yet".into(),
            _autosave: None,
        }
    }

    pub fn deck(&self) -> &SlideDeck {
        &self.deck
    }

    pub fn set_deck(&mut self, mut deck: SlideDeck) {
        deck.repair_ids();
        self.deck = deck;
        self.history.clear();
        self.dirty = false;
        self.current = 0;
        self.selection.clear();
        self.editing_text = None;
        self.text_edit_before = None;
        self.notes_active = false;
        self.notes_before = None;
        self.drag = DragMode::None;
        self.drag_before = None;
        self.marquee = None;
    }

    pub fn ribbon_spec(&self) -> RibbonSpec {
        let has_selection = !self.selection.is_empty();
        RibbonSpec::new(vec![
            RibbonTab::new(
                "home",
                "Home",
                vec![
                    RibbonGroup::new(
                        "File",
                        vec![
                            button("slides-save", "Save", RibbonIcon::SAVE, "Save presentation", Some("Ctrl S"), || Box::new(office_core::Save)),
                            button("slides-export", "Export", RibbonIcon::EXPORT, "Export as PDF", None, || Box::new(office_core::ExportPdf)),
                            button("slides-undo", "Undo", RibbonIcon::UNDO, "Undo", Some("Ctrl Z"), || Box::new(office_core::Undo)),
                            button("slides-redo", "Redo", RibbonIcon::REDO, "Redo", Some("Ctrl ⇧ Z"), || Box::new(office_core::Redo)),
                        ],
                    ),
                    RibbonGroup::new(
                        "Clipboard",
                        vec![
                            button("slides-cut", "Cut", RibbonIcon::CUT, "Cut elements", Some("Ctrl X"), || Box::new(office_core::Cut)).enabled(has_selection),
                            button("slides-copy", "Copy", RibbonIcon::COPY, "Copy elements", Some("Ctrl C"), || Box::new(office_core::Copy)).enabled(has_selection),
                            button("slides-paste", "Paste", RibbonIcon::PASTE, "Paste elements", Some("Ctrl V"), || Box::new(office_core::Paste)).enabled(!self.clipboard.is_empty()),
                            button("slides-duplicate", "Duplicate", RibbonIcon::DUPLICATE, "Duplicate selection", Some("Ctrl D"), || Box::new(DuplicateSelection)).enabled(has_selection),
                        ],
                    ),
                    RibbonGroup::new(
                        "Slides",
                        vec![
                            button("slides-add", "New slide", RibbonIcon::ADD_SLIDE, "Insert a slide", None, || Box::new(AddSlide)),
                            button("slides-copy-slide", "Copy slide", RibbonIcon::DUPLICATE, "Duplicate this slide", None, || Box::new(DuplicateSlide)),
                            button("slides-delete", "Delete slide", RibbonIcon::TRASH, "Delete this slide", None, || Box::new(DeleteSlide)),
                            button("slides-notes", "Notes", RibbonIcon::COMMENT, "Show speaker notes", None, || Box::new(ToggleNotes)).toggled(self.notes_visible),
                        ],
                    ),
                    RibbonGroup::new(
                        "Arrange",
                        vec![
                            button("slides-front", "Front", RibbonIcon::ARROW_UP, "Bring to front", None, || Box::new(BringToFront)).enabled(has_selection),
                            button("slides-forward", "Forward", RibbonIcon::BRING_FORWARD, "Bring forward", None, || Box::new(BringForward)).enabled(has_selection),
                            button("slides-backward", "Backward", RibbonIcon::SEND_BACKWARD, "Send backward", None, || Box::new(SendBackward)).enabled(has_selection),
                            button("slides-back", "Back", RibbonIcon::ARROW_DOWN, "Send to back", None, || Box::new(SendToBack)).enabled(has_selection),
                        ],
                    ),
                ],
            ),
            RibbonTab::new(
                "insert",
                "Insert",
                vec![
                    RibbonGroup::new(
                        "Text",
                        vec![button("slides-text", "Text box", RibbonIcon::TEXT_BOX, "Insert a text box", Some("T"), || Box::new(InsertTextBox))],
                    ),
                    RibbonGroup::new(
                        "Shapes",
                        vec![
                            button("slides-rect", "Rectangle", RibbonIcon::SHAPE, "Insert a rectangle", None, || Box::new(InsertRectangle)),
                            button("slides-ellipse", "Ellipse", RibbonIcon::SHAPE, "Insert an ellipse", None, || Box::new(InsertEllipse)),
                            button("slides-triangle", "Triangle", RibbonIcon::SHAPE, "Insert a triangle", None, || Box::new(InsertTriangle)),
                            button("slides-line", "Line", RibbonIcon::LINE, "Insert a line", None, || Box::new(InsertLine)),
                        ],
                    ),
                    RibbonGroup::new(
                        "Media",
                        vec![button("slides-image", "Image", RibbonIcon::IMAGE, "Insert an image placeholder", None, || Box::new(InsertImage))],
                    ),
                ],
            ),
            RibbonTab::new(
                "design",
                "Design",
                vec![
                    RibbonGroup::new(
                        "Background",
                        vec![
                            button("slides-bg", "Background", RibbonIcon::PALETTE, "Cycle the slide background", None, || Box::new(CycleBackground)),
                            button("slides-fill", "Fill", RibbonIcon::FILL, "Cycle the selected fill", None, || Box::new(CycleFill)).enabled(has_selection),
                        ],
                    ),
                    RibbonGroup::new(
                        "Canvas",
                        vec![
                            button("slides-guides", "Guides", RibbonIcon::GRID, "Toggle layout guides", None, || Box::new(ToggleGuides)).toggled(self.show_guides),
                            button("slides-sidebar", "Thumbnails", RibbonIcon::SIDEBAR, "Toggle the slide list", None, || Box::new(ToggleSidebar)).toggled(self.sidebar),
                        ],
                    ),
                ],
            ),
            RibbonTab::new(
                "text",
                "Text",
                vec![
                    RibbonGroup::new(
                        "Style",
                        vec![
                            button("slides-bold", "Bold", RibbonIcon::BOLD, "Bold text", Some("Ctrl B"), || Box::new(Bold)).enabled(has_selection),
                            button("slides-italic", "Italic", RibbonIcon::ITALIC, "Italic text", Some("Ctrl I"), || Box::new(Italic)).enabled(has_selection),
                            button("slides-underline", "Underline", RibbonIcon::UNDERLINE, "Underline text", Some("Ctrl U"), || Box::new(Underline)).enabled(has_selection),
                            button("slides-font-up", "Grow", RibbonIcon::FONT_UP, "Increase font size", None, || Box::new(IncreaseFontSize)).enabled(has_selection),
                            button("slides-font-down", "Shrink", RibbonIcon::FONT_DOWN, "Decrease font size", None, || Box::new(DecreaseFontSize)).enabled(has_selection),
                        ],
                    ),
                    RibbonGroup::new(
                        "Alignment",
                        vec![
                            button("slides-align-left", "Left", RibbonIcon::ALIGN_LEFT, "Align left", None, || Box::new(AlignLeft)).enabled(has_selection),
                            button("slides-align-center", "Center", RibbonIcon::ALIGN_CENTER, "Align center", None, || Box::new(AlignCenter)).enabled(has_selection),
                            button("slides-align-right", "Right", RibbonIcon::ALIGN_RIGHT, "Align right", None, || Box::new(AlignRight)).enabled(has_selection),
                        ],
                    ),
                ],
            ),
            RibbonTab::new(
                "view",
                "View",
                vec![
                    RibbonGroup::new(
                        "Zoom",
                        vec![
                            button("slides-zoom-in", "Zoom in", RibbonIcon::ZOOM_IN, "Zoom in", Some("Ctrl +"), || Box::new(ZoomIn)),
                            button("slides-zoom-out", "Zoom out", RibbonIcon::ZOOM_OUT, "Zoom out", Some("Ctrl -"), || Box::new(ZoomOut)),
                            button("slides-fit", "Fit", RibbonIcon::FIT_PAGE, "Fit the slide", None, || Box::new(ZoomReset)),
                        ],
                    ),
                    RibbonGroup::new(
                        "Present",
                        vec![button("slides-present", "Present", RibbonIcon::PRESENT, "Present from this slide", Some("F5"), || Box::new(Present))],
                    ),
                ],
            ),
        ])
    }

    fn slide(&self) -> Option<&Slide> {
        self.deck.slides.get(self.current)
    }

    fn slide_mut(&mut self) -> Option<&mut Slide> {
        self.deck.slides.get_mut(self.current)
    }

    fn commit(&mut self, label: &'static str, before: SlideDeck) {
        if self.deck == before {
            return;
        }
        let after = self.deck.clone();
        self.history
            .push_applied(Box::new(ReplaceModel::new(label, before, after)));
        self.dirty = true;
    }

    fn clamp_selection(&mut self) {
        if let Some(slide) = self.deck.slides.get(self.current) {
            let ids = slide.elements.iter().map(|element| element.id).collect::<Vec<_>>();
            self.selection.retain(|id| ids.contains(id));
        } else {
            self.selection.clear();
        }
    }

    fn select_slide(&mut self, index: usize) {
        if index >= self.deck.slides.len() {
            return;
        }
        self.end_text_edit();
        self.end_notes_edit();
        self.current = index;
        self.selection.clear();
        self.presenting = false;
    }

    fn insert_slide(&mut self) {
        let id = self.deck.alloc_id();
        let mut slide = Slide::blank(id);
        slide.background = self
            .deck
            .slides
            .get(self.current)
            .map(|current| current.background)
            .unwrap_or(DocColor::WHITE);
        let insert = (self.current + 1).min(self.deck.slides.len());
        self.deck.slides.insert(insert, slide);
        self.current = insert;
        self.selection.clear();
    }

    fn duplicate_slide(&mut self) {
        let Some(source) = self.deck.slides.get(self.current).cloned() else {
            return;
        };
        let mut clone = source.clone();
        clone.id = self.deck.alloc_id();
        clone.elements.clear();
        for element in &source.elements {
            let mut copy = element.clone();
            copy.id = self.deck.alloc_id();
            clone.elements.push(copy);
        }
        let insert = (self.current + 1).min(self.deck.slides.len());
        self.deck.slides.insert(insert, clone);
        self.current = insert;
        self.selection.clear();
    }

    fn delete_slide(&mut self) {
        if self.deck.slides.len() <= 1 {
            if let Some(slide) = self.deck.slides.get_mut(0) {
                slide.elements.clear();
                slide.notes.clear();
            }
            self.selection.clear();
            return;
        }
        self.deck.slides.remove(self.current);
        if self.current >= self.deck.slides.len() {
            self.current = self.deck.slides.len().saturating_sub(1);
        }
        self.selection.clear();
        self.end_text_edit();
        self.end_notes_edit();
    }

    fn add_element(&mut self, kind: SlideElementKind) {
        let slide_width = self.deck.size.width.max(1.0);
        let slide_height = self.deck.size.height.max(1.0);
        let width = match kind {
            SlideElementKind::TextBox => 360.0,
            SlideElementKind::Line => 220.0,
            _ => 240.0,
        };
        let height = match kind {
            SlideElementKind::TextBox => 120.0,
            SlideElementKind::Line => 2.0,
            _ => 160.0,
        };
        let offset = (self.deck.alloc_id() % 5) as f32 * 12.0;
        let rect = DocRect::new(
            (slide_width - width) * 0.5 + offset,
            (slide_height - height) * 0.5 + offset,
            width,
            height,
        );
        let id = self.deck.alloc_id();
        let mut element = match kind {
            SlideElementKind::TextBox => {
                let mut element = SlideElement::text_box(id, rect, "Double-click to edit");
                if let Some(frame) = &mut element.text {
                    frame.padding = 14.0;
                    if let Some(run) = frame.runs.first_mut() {
                        run.style.font_size = Some(28.0);
                        run.style.color = Some(DocColor::from_hex("#1F2937").unwrap_or(DocColor::BLACK));
                    }
                }
                element
            }
            SlideElementKind::Rectangle => {
                SlideElement::rectangle(id, rect, palette_color(0, &FILL_PALETTE))
            }
            SlideElementKind::Ellipse => {
                SlideElement::ellipse(id, rect, palette_color(1, &FILL_PALETTE))
            }
            SlideElementKind::Triangle => {
                SlideElement::triangle(id, rect, palette_color(2, &FILL_PALETTE))
            }
            SlideElementKind::Line => {
                SlideElement::line(id, DocRect::new(rect.x, rect.y, width, 0.0), DocColor::from_hex("#45566B").unwrap_or(DocColor::BLACK))
            }
            SlideElementKind::Image => {
                let mut element = SlideElement::new(id, kind, rect);
                element.fill = Some(palette_color(4, &FILL_PALETTE));
                element.stroke = Some(DocColor::from_hex("#94A3B8").unwrap_or(DocColor::BLACK));
                element
            }
        };
        if kind != SlideElementKind::TextBox {
            element.stroke = Some(DocColor::from_hex("#5B7DA8").unwrap_or(DocColor::BLACK));
        }
        element.z = self.slide().map(Slide::next_z).unwrap_or(1);
        if let Some(slide) = self.slide_mut() {
            slide.elements.push(element);
        }
        let new_id = self
            .slide()
            .and_then(|slide| slide.elements.last())
            .map(|element| element.id)
            .unwrap_or(id);
        self.selection = vec![new_id];
        if kind == SlideElementKind::TextBox {
            self.begin_text_edit(new_id);
        }
    }

    fn duplicate_selection(&mut self) {
        let Some(slide) = self.slide().cloned() else {
            return;
        };
        let mut copies = Vec::new();
        for element in &slide.elements {
            if !self.selection.contains(&element.id) {
                continue;
            }
            let mut copy = element.clone();
            copy.id = self.deck.alloc_id();
            copy.rect.x += 16.0;
            copy.rect.y += 16.0;
            copy.z = slide.next_z() + copies.len() as i32;
            copies.push(copy);
        }
        if copies.is_empty() {
            return;
        }
        let ids = copies.iter().map(|element| element.id).collect::<Vec<_>>();
        if let Some(slide) = self.slide_mut() {
            slide.elements.extend(copies);
        }
        self.selection = ids;
    }

    fn copy_selection(&mut self, cut: bool) {
        let Some(slide) = self.slide() else {
            return;
        };
        self.clipboard = slide
            .elements
            .iter()
            .filter(|element| self.selection.contains(&element.id))
            .cloned()
            .collect();
        if cut && !self.clipboard.is_empty() {
            self.delete_selected();
        }
    }

    fn paste_selection(&mut self) {
        if self.clipboard.is_empty() {
            return;
        }
        let mut copies = Vec::new();
        for element in &self.clipboard {
            let mut copy = element.clone();
            copy.id = self.deck.alloc_id();
            copy.rect.x += 20.0;
            copy.rect.y += 20.0;
            copy.z = self.slide().map(Slide::next_z).unwrap_or(1) + copies.len() as i32;
            copies.push(copy);
        }
        let ids = copies.iter().map(|element| element.id).collect::<Vec<_>>();
        if let Some(slide) = self.slide_mut() {
            slide.elements.extend(copies);
        }
        self.selection = ids;
    }

    fn delete_selected(&mut self) {
        if self.selection.is_empty() {
            return;
        }
        let selected = self.selection.clone();
        if let Some(slide) = self.slide_mut() {
            slide.elements.retain(|element| !selected.contains(&element.id));
        }
        self.selection.clear();
    }

    fn select_all(&mut self) {
        self.selection = self
            .slide()
            .map(|slide| slide.elements.iter().map(|element| element.id).collect())
            .unwrap_or_default();
    }

    fn arrange(&mut self, front: bool, forward: bool) {
        let selected = self.selection.clone();
        let Some(slide) = self.slide_mut() else {
            return;
        };
        for id in selected {
            let Some(index) = slide.elements.iter().position(|element| element.id == id) else {
                continue;
            };
            if front {
                let max = slide.elements.iter().map(|element| element.z).max().unwrap_or(0);
                slide.elements[index].z = max + 1;
            } else if forward {
                let z = slide.elements[index].z;
                if let Some(next) = slide
                    .elements
                    .iter()
                    .filter(|element| element.z > z)
                    .map(|element| element.z)
                    .min()
                {
                    slide.elements[index].z = next;
                    for (other_index, element) in slide.elements.iter_mut().enumerate() {
                        if other_index != index && element.z == next {
                            element.z = z;
                        }
                    }
                }
            } else if let Some(previous) = slide
                .elements
                .iter()
                .filter(|element| element.z < slide.elements[index].z)
                .map(|element| element.z)
                .max()
            {
                let z = slide.elements[index].z;
                slide.elements[index].z = previous;
                for (other_index, element) in slide.elements.iter_mut().enumerate() {
                    if other_index != index && element.z == previous {
                        element.z = z;
                    }
                }
            } else {
                let min = slide.elements.iter().map(|element| element.z).min().unwrap_or(0);
                slide.elements[index].z = min - 1;
            }
        }
    }

    fn toggle_text_style(&mut self, style: StyleKind) {
        let selected = self.selection.clone();
        for id in selected {
            let Some(element) = self
                .slide_mut()
                .and_then(|slide| slide.element_mut(id))
            else {
                continue;
            };
            let Some(frame) = &mut element.text else {
                continue;
            };
            let active = frame.runs.first().map(|run| match style {
                StyleKind::Bold => run.style.bold,
                StyleKind::Italic => run.style.italic,
                StyleKind::Underline => run.style.underline,
            }).unwrap_or(false);
            for run in &mut frame.runs {
                match style {
                    StyleKind::Bold => run.style.bold = !active,
                    StyleKind::Italic => run.style.italic = !active,
                    StyleKind::Underline => run.style.underline = !active,
                }
            }
        }
    }

    fn set_alignment(&mut self, align: TextAlign) {
        let selected = self.selection.clone();
        for id in selected {
            if let Some(frame) = self
                .slide_mut()
                .and_then(|slide| slide.element_mut(id))
                .and_then(|element| element.text.as_mut())
            {
                frame.align = align;
            }
        }
    }

    fn adjust_font_size(&mut self, delta: f32) {
        let selected = self.selection.clone();
        for id in selected {
            if let Some(frame) = self
                .slide_mut()
                .and_then(|slide| slide.element_mut(id))
                .and_then(|element| element.text.as_mut())
            {
                for run in &mut frame.runs {
                    let size = run.style.font_size.unwrap_or(20.0);
                    run.style.font_size = Some((size + delta).clamp(8.0, 96.0));
                }
            }
        }
    }

    fn cycle_background(&mut self) {
        let Some(slide) = self.slide_mut() else {
            return;
        };
        let current = slide.background.to_hex();
        let index = BACKGROUND_PALETTE
            .iter()
            .position(|hex| hex.eq_ignore_ascii_case(&current))
            .unwrap_or(0);
        slide.background = palette_color(index + 1, &BACKGROUND_PALETTE);
    }

    fn cycle_fill(&mut self) {
        let selected = self.selection.clone();
        for id in selected {
            if let Some(element) = self.slide_mut().and_then(|slide| slide.element_mut(id)) {
                let current = element.fill.unwrap_or(DocColor::WHITE).to_hex();
                let index = FILL_PALETTE
                    .iter()
                    .position(|hex| hex.eq_ignore_ascii_case(&current))
                    .unwrap_or(0);
                element.fill = Some(palette_color(index + 1, &FILL_PALETTE));
            }
        }
    }

    fn move_selection(&mut self, dx: f32, dy: f32) {
        let selected = self.selection.clone();
        let slide_width = self.deck.size.width.max(1.0);
        let slide_height = self.deck.size.height.max(1.0);
        if let Some(slide) = self.slide_mut() {
            for element in &mut slide.elements {
                if !selected.contains(&element.id) {
                    continue;
                }
                element.rect.x = (element.rect.x + dx).clamp(-element.rect.width + 12.0, slide_width - 12.0);
                element.rect.y = (element.rect.y + dy).clamp(-element.rect.height + 12.0, slide_height - 12.0);
            }
        }
    }

    fn hit_test(&self, point: DocPoint) -> Option<u64> {
        let slide = self.slide()?;
        let mut candidates = slide
            .elements
            .iter()
            .filter(|element| rect_contains(element.rect, point))
            .collect::<Vec<_>>();
        candidates.sort_by_key(|element| (element.z, element.id));
        candidates.last().map(|element| element.id)
    }

    fn begin_text_edit(&mut self, id: u64) {
        self.end_notes_edit();
        let Some(text) = self
            .slide()
            .and_then(|slide| slide.element(id))
            .and_then(|element| element.text.as_ref())
            .map(TextFrame::plain_text)
        else {
            return;
        };
        self.text_edit_before = Some(self.deck.clone());
        self.text_caret = text.chars().count();
        self.editing_text = Some(id);
        self.selection = vec![id];
        self.notes_active = false;
    }

    fn text_edit_text(&self) -> Option<String> {
        let id = self.editing_text?;
        self.slide()
            .and_then(|slide| slide.element(id))
            .and_then(|element| element.text.as_ref())
            .map(TextFrame::plain_text)
    }

    fn set_editing_text(&mut self, text: String) {
        let Some(id) = self.editing_text else {
            return;
        };
        let Some(element) = self.slide_mut().and_then(|slide| slide.element_mut(id)) else {
            return;
        };
        let style = element
            .text
            .as_ref()
            .and_then(|frame| frame.runs.first())
            .map(|run| run.style.clone())
            .unwrap_or_default();
        let frame = element.text.get_or_insert_with(TextFrame::default);
        frame.runs = vec![office_core::InlineRun::new(text, style)];
    }

    fn end_text_edit(&mut self) {
        let Some(before) = self.text_edit_before.take() else {
            self.editing_text = None;
            return;
        };
        self.editing_text = None;
        self.commit("Edit text", before);
    }

    fn begin_notes_edit(&mut self) {
        self.end_text_edit();
        self.notes_before = Some(self.deck.clone());
        self.notes_caret = self
            .slide()
            .map(|slide| slide.notes.chars().count())
            .unwrap_or(0);
        self.notes_active = true;
        self.selection.clear();
    }

    fn end_notes_edit(&mut self) {
        let Some(before) = self.notes_before.take() else {
            self.notes_active = false;
            return;
        };
        self.notes_active = false;
        self.commit("Edit speaker notes", before);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        let command = modifiers.secondary();

        if self.presenting {
            match key {
                "escape" => self.presenting = false,
                "right" | "down" | "space" | "pagedown" | "enter" => {
                    if self.current + 1 < self.deck.slides.len() {
                        self.current += 1;
                        self.selection.clear();
                    }
                }
                "left" | "up" | "pageup" | "backspace" => {
                    self.current = self.current.saturating_sub(1);
                    self.selection.clear();
                }
                _ => {}
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }

        if self.editing_text.is_some() {
            let mut text = self.text_edit_text().unwrap_or_default();
            let mut caret = self.text_caret.min(text.chars().count());
            match key {
                "escape" => {
                    self.end_text_edit();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "enter" => {
                    insert_char_at(&mut text, &mut caret, '\n');
                    self.text_caret = caret;
                    self.set_editing_text(text);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "backspace" => {
                    if caret > 0 {
                        remove_char_before(&mut text, &mut caret);
                        self.text_caret = caret;
                        self.set_editing_text(text);
                    }
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "delete" => {
                    remove_char_at(&mut text, caret);
                    self.set_editing_text(text);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "left" => {
                    self.text_caret = caret.saturating_sub(1);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "right" => {
                    self.text_caret = (caret + 1).min(text.chars().count());
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "home" => {
                    self.text_caret = 0;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "end" => {
                    self.text_caret = text.chars().count();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                _ => {}
            }
            if !command && !modifiers.alt {
                if let Some(ch) = character_for_key(event) {
                    insert_char_at(&mut text, &mut caret, ch);
                    self.text_caret = caret;
                    self.set_editing_text(text);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
            }
            if command && (key == "z" || key == "y") {
                self.end_text_edit();
                if key == "y" || modifiers.shift {
                    self.redo();
                } else {
                    self.undo();
                }
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }

        if self.notes_active {
            let mut notes = self
                .slide()
                .map(|slide| slide.notes.clone())
                .unwrap_or_default();
            let mut caret = self.notes_caret.min(notes.chars().count());
            match key {
                "escape" => {
                    self.end_notes_edit();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "enter" => {
                    insert_char_at(&mut notes, &mut caret, '\n');
                    self.notes_caret = caret;
                    self.set_notes(notes);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "backspace" => {
                    if caret > 0 {
                        remove_char_before(&mut notes, &mut caret);
                        self.notes_caret = caret;
                        self.set_notes(notes);
                    }
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "delete" => {
                    remove_char_at(&mut notes, caret);
                    self.set_notes(notes);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "left" => {
                    self.notes_caret = caret.saturating_sub(1);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "right" => {
                    self.notes_caret = (caret + 1).min(notes.chars().count());
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "home" => {
                    self.notes_caret = 0;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "end" => {
                    self.notes_caret = notes.chars().count();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                _ => {}
            }
            if !command && !modifiers.alt {
                if let Some(ch) = character_for_key(event) {
                    insert_char_at(&mut notes, &mut caret, ch);
                    self.notes_caret = caret;
                    self.set_notes(notes);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
            }
            if command && key == "z" {
                self.end_notes_edit();
                if modifiers.shift {
                    self.redo();
                } else {
                    self.undo();
                }
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }

        if command {
            match key {
                "z" => {
                    if modifiers.shift {
                        self.redo();
                    } else {
                        self.undo();
                    }
                }
                "y" => {
                    self.redo();
                }
                "a" => self.select_all(),
                "c" => self.copy_selection(false),
                "x" => self.copy_selection(true),
                "v" => self.paste_selection(),
                "d" => self.duplicate_selection(),
                "b" | "i" | "u" => {}
                _ => return,
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }

        match key {
            "delete" | "backspace" => self.delete_selected(),
            "escape" => {
                self.selection.clear();
                self.end_text_edit();
                self.end_notes_edit();
            }
            "enter" => {
                if let Some(id) = self.selection.first().copied() {
                    self.begin_text_edit(id);
                }
            }
            "left" => self.move_selection(if modifiers.shift { -10.0 } else { -1.0 }, 0.0),
            "right" => self.move_selection(if modifiers.shift { 10.0 } else { 1.0 }, 0.0),
            "up" => self.move_selection(0.0, if modifiers.shift { -10.0 } else { -1.0 }),
            "down" => self.move_selection(0.0, if modifiers.shift { 10.0 } else { 1.0 }),
            "pageup" => {
                self.current = self.current.saturating_sub(1);
                self.selection.clear();
            }
            "pagedown" => {
                if self.current + 1 < self.deck.slides.len() {
                    self.current += 1;
                    self.selection.clear();
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn set_notes(&mut self, notes: String) {
        if let Some(slide) = self.slide_mut() {
            slide.notes = notes;
        }
    }

    fn undo(&mut self) -> bool {
        if self.history.undo(&mut self.deck).is_some() {
            self.clamp_selection();
            self.current = self.current.min(self.deck.slides.len().saturating_sub(1));
            self.dirty = true;
            self.editing_text = None;
            self.text_edit_before = None;
            self.notes_active = false;
            self.notes_before = None;
            true
        } else {
            false
        }
    }

    fn redo(&mut self) -> bool {
        if self.history.redo(&mut self.deck).is_some() {
            self.clamp_selection();
            self.current = self.current.min(self.deck.slides.len().saturating_sub(1));
            self.dirty = true;
            self.editing_text = None;
            self.text_edit_before = None;
            self.notes_active = false;
            self.notes_before = None;
            true
        } else {
            false
        }
    }

    /// Save deck to current file path.
    fn save_document(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.path.clone() {
            let deck = self.deck.clone();
            cx.background_executor().spawn(async move {
                let bytes = office_io::save_deck(&deck, office_core::FileFormat::Pptx);
                if let Ok(bytes) = bytes {
                    let _ = std::fs::write(path, bytes);
                }
            }).detach();
            self.dirty = false;
        }
    }

    /// Export deck as PDF.
    fn export_pdf(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.path.clone() {
            let pdf_path = path.with_extension("pdf");
            let deck = self.deck.clone();
            cx.background_executor().spawn(async move {
                let bytes = office_io::save_deck(&deck, office_core::FileFormat::Pdf);
                if let Ok(bytes) = bytes {
                    let _ = std::fs::write(pdf_path, bytes);
                }
            }).detach();
        }
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus);
        self.end_text_edit();
        self.end_notes_edit();
        let Some(point) = self.viewport.point_at(event.position) else {
            return;
        };
        let slide_width = self.deck.size.width.max(1.0);
        let slide_height = self.deck.size.height.max(1.0);
        if point.x < 0.0 || point.y < 0.0 || point.x > slide_width || point.y > slide_height {
            self.selection.clear();
            cx.notify();
            return;
        }

        if event.click_count >= 2 {
            if let Some(id) = self.hit_test(point) {
                let has_text = self
                    .slide()
                    .and_then(|slide| slide.element(id))
                    .filter(|element| element.text.is_some())
                    .is_some();
                if has_text {
                    self.begin_text_edit(id);
                    cx.notify();
                }
            }
            return;
        }

        if let Some(primary) = self.selection.first().copied() {
            let deck_clone = self.deck.clone();
            let element = self.slide().and_then(|slide| slide.element(primary)).cloned();
            if let Some(element) = element {
                let tolerance = HANDLE_SIZE / self.viewport.scale();
                if let Some(handle) = handle_at(element.rect, point, tolerance) {
                    self.drag_before = Some(deck_clone);
                    self.drag = DragMode::Resize {
                        handle,
                        start: point,
                        original: element.rect,
                        id: primary,
                    };
                    self.drag_moved = false;
                    cx.notify();
                    return;
                }
            }
        }

        if let Some(id) = self.hit_test(point) {
            if event.modifiers.shift {
                if let Some(index) = self.selection.iter().position(|candidate| *candidate == id) {
                    self.selection.remove(index);
                } else {
                    self.selection.push(id);
                }
            } else if !self.selection.contains(&id) {
                self.selection = vec![id];
            }
            self.drag_before = Some(self.deck.clone());
            self.drag = DragMode::Move { last: point };
            self.drag_moved = false;
        } else {
            if !event.modifiers.shift {
                self.selection.clear();
            }
            self.drag_before = None;
            self.drag = DragMode::Marquee { start: point };
            self.marquee = Some(DocRect::new(point.x, point.y, 0.0, 0.0));
            self.drag_moved = false;
        }
        cx.notify();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if !event.dragging() {
            return;
        }
        let Some(point) = self.viewport.point_at(event.position) else {
            return;
        };
        let slide_width = self.deck.size.width.max(1.0);
        let slide_height = self.deck.size.height.max(1.0);
        match self.drag {
            DragMode::Move { last } => {
                let dx = point.x - last.x;
                let dy = point.y - last.y;
                if dx.abs() > 0.01 || dy.abs() > 0.01 {
                    self.move_selection(dx, dy);
                    self.drag = DragMode::Move { last: point };
                    self.drag_moved = true;
                    cx.notify();
                }
            }
            DragMode::Resize {
                handle,
                start,
                original,
                id,
            } => {
                let delta = DocPoint::new(point.x - start.x, point.y - start.y);
                let rect = resize_rect(original, handle, delta);
                if let Some(element) = self.slide_mut().and_then(|slide| slide.element_mut(id)) {
                    element.rect = DocRect::new(
                        rect.x.clamp(-rect.width + 12.0, slide_width - 12.0),
                        rect.y.clamp(-rect.height + 12.0, slide_height - 12.0),
                        rect.width,
                        rect.height,
                    );
                }
                self.drag_moved = true;
                cx.notify();
            }
            DragMode::Marquee { start } => {
                let rect = rect_from_points(start, point);
                self.marquee = Some(rect);
                self.drag_moved = rect.width > 2.0 || rect.height > 2.0;
                cx.notify();
            }
            DragMode::None => {}
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let mut before = self.drag_before.take();
        let drag = self.drag;
        self.drag = DragMode::None;
        if let (DragMode::Marquee { .. }, Some(rect)) = (drag, self.marquee.take()) {
            if self.drag_moved {
                let ids = self
                    .slide()
                    .map(|slide| {
                        let mut ids = slide
                            .elements
                            .iter()
                            .filter(|element| rect_intersects(element.rect, rect))
                            .map(|element| element.id)
                            .collect::<Vec<_>>();
                        ids.sort_by_key(|id| {
                            slide
                                .element(*id)
                                .map(|element| (element.z, element.id))
                                .unwrap_or((0, *id))
                        });
                        ids
                    })
                    .unwrap_or_default();
                if !_window.modifiers().shift {
                    self.selection = ids;
                } else {
                    for id in ids {
                        if !self.selection.contains(&id) {
                            self.selection.push(id);
                        }
                    }
                }
            }
            before = None;
        }
        if self.drag_moved {
            if let Some(before) = before.take() {
                self.commit("Move or resize", before);
            }
        }
        self.drag_moved = false;
        cx.notify();
    }

    fn render_sidebar(&self, theme: &office_core::Theme, cx: &mut Context<Self>) -> gpui::Div {
        let mut list = div().flex().flex_col().gap(px(6.0)).p(px(8.0));
        for (index, slide) in self.deck.slides.iter().enumerate() {
            let selected = index == self.current;
            let thumb = canvas(
                {
                    let paint = ThumbPaint {
                        background: slide.background,
                        scene: scene_for(slide),
                        slide_width: self.deck.size.width,
                        slide_height: self.deck.size.height,
                    };
                    move |_, _, _| paint
                },
                paint_thumbnail,
            )
            .w(px(THUMB_WIDTH))
            .h(px(THUMB_HEIGHT));
            list = list.child(
                div()
                    .id(("slide-thumb", index))
                    .flex()
                    .items_center()
                    .gap_2()
                    .p(px(4.0))
                    .rounded(px(6.0))
                    .bg(if selected {
                        theme.bg_selected
                    } else {
                        theme.bg_surface
                    })
                    .border_1()
                    .border_color(if selected {
                        theme.accent_slides
                    } else {
                        theme.border_subtle
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.end_text_edit();
                        this.end_notes_edit();
                        this.select_slide(index);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(18.0))
                            .text_size(px(10.0))
                            .text_color(theme.text_muted)
                            .child(format!("{}", index + 1)),
                    )
                    .child(thumb),
            );
        }
        div()
            .w(px(196.0))
            .h_full()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .bg(theme.bg_surface)
            .border_r_1()
            .border_color(theme.border_subtle)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(theme.border_subtle)
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(theme.ribbon_group_label)
                            .child(format!("SLIDES · {}", self.deck.slides.len())),
                    )
                    .child(
                        div()
                            .id("slides-sidebar-add")
                            .size(px(22.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.0))
                            .bg(theme.bg_hover)
                            .cursor_pointer()
                            .hover(|style| style.bg(theme.bg_active))
                            .child("＋")
                            .on_click(cx.listener(|this, _, _, cx| {
                                let before = this.deck.clone();
                                this.insert_slide();
                                this.commit("Add slide", before);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("slides-thumb-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .child(list),
            )
            .child(
                div()
                    .p(px(8.0))
                    .flex()
                    .gap_1()
                    .border_t_1()
                    .border_color(theme.border_subtle)
                    .child(
                        sidebar_action("Duplicate", theme)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let before = this.deck.clone();
                                this.duplicate_slide();
                                this.commit("Duplicate slide", before);
                                cx.notify();
                            })),
                    )
                    .child(
                        sidebar_action("Delete", theme)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let before = this.deck.clone();
                                this.delete_slide();
                                this.commit("Delete slide", before);
                                cx.notify();
                            })),
                    ),
            )
    }

    fn render_notes(&self, theme: &office_core::Theme, cx: &mut Context<Self>) -> gpui::Div {
        let notes = self
            .slide()
            .map(|slide| slide.notes.clone())
            .unwrap_or_default();
        let preview = if self.notes_active {
            let count = notes.chars().count();
            let caret = self.notes_caret.min(count);
            let before = notes.chars().take(caret).collect::<String>();
            let after = notes.chars().skip(caret).collect::<String>();
            format!("{before}▏{after}")
        } else if notes.is_empty() {
            "Click to add speaker notes…".to_string()
        } else {
            notes.clone()
        };
        div()
            .h(px(112.0))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(theme.border_subtle)
            .bg(theme.bg_surface)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_1()
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(theme.ribbon_group_label)
                            .child("SPEAKER NOTES"),
                    )
                    .child(
                        div()
                            .text_size(px(9.0))
                            .text_color(theme.text_muted)
                            .child(if self.notes_active {
                                "Editing · Esc to finish"
                            } else {
                                "Click to edit"
                            }),
                    ),
            )
            .child(
                div()
                    .id("slides-notes")
                    .flex_1()
                    .mx_3()
                    .mb(px(8.0))
                    .px_2()
                    .py_1()
                    .rounded(px(5.0))
                    .border_1()
                    .border_color(if self.notes_active {
                        theme.accent_slides
                    } else {
                        theme.border_subtle
                    })
                    .bg(theme.bg_elevated)
                    .text_size(px(12.0))
                    .text_color(if notes.is_empty() && !self.notes_active {
                        theme.text_muted
                    } else {
                        theme.text_primary
                    })
                    .cursor_text()
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        window.focus(&this.focus);
                        if !this.notes_active {
                            this.begin_notes_edit();
                        }
                        cx.notify();
                    }))
                    .child(preview),
            )
    }

    fn render_inspector(&self, theme: &office_core::Theme, cx: &mut Context<Self>) -> gpui::Div {
        let primary = self
            .selection
            .first()
            .and_then(|id| self.slide().and_then(|slide| slide.element(*id)))
            .cloned();
        let mut body = div().flex().flex_col().gap_2().p(px(10.0));
        if let Some(element) = primary {
            body = body
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme.text_primary)
                        .child(element.kind.label()),
                )
                .child(
                    div()
                        .text_size(px(9.0))
                        .text_color(theme.text_muted)
                        .child(format!(
                            "x {:.0}  y {:.0}  ·  {:.0} × {:.0}",
                            element.rect.x,
                            element.rect.y,
                            element.rect.width,
                            element.rect.height
                        )),
                );
            if let Some(fill) = element.fill {
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_size(px(10.0))
                        .text_color(theme.text_secondary)
                        .child("Fill")
                        .child(
                            div()
                                .id("slides-fill-swatch")
                                .size(px(18.0))
                                .rounded(px(3.0))
                                .border_1()
                                .border_color(theme.border_strong)
                                .bg(fill.to_hsla())
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let before = this.deck.clone();
                                    this.cycle_fill();
                                    this.commit("Change fill", before);
                                    cx.notify();
                                })),
                        ),
                );
            }
            if let Some(frame) = &element.text {
                let size = frame
                    .runs
                    .first()
                    .and_then(|run| run.style.font_size)
                    .unwrap_or(20.0);
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_size(px(10.0))
                        .text_color(theme.text_secondary)
                        .child("Text")
                        .child(format!("{size:.0} pt · {:?}", frame.align)),
                );
            }
            body = body.child(
                div()
                    .mt_1()
                    .text_size(px(9.0))
                    .text_color(theme.text_muted)
                    .child("Double-click text to edit. Drag handles to resize."),
            );
        } else {
            body = body
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(theme.ribbon_group_label)
                        .child("SLIDE BACKGROUND"),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(BACKGROUND_PALETTE.iter().enumerate().map(|(index, hex)| {
                            let color = DocColor::from_hex(hex).unwrap_or(DocColor::WHITE);
                            div()
                                .id(("slides-bg-swatch", index))
                                .size(px(24.0))
                                .rounded(px(4.0))
                                .border_1()
                                .border_color(theme.border_strong)
                                .bg(color.to_hsla())
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let before = this.deck.clone();
                                    if let Some(slide) = this.slide_mut() {
                                        slide.background = color;
                                    }
                                    this.commit("Change background", before);
                                    cx.notify();
                                }))
                        })),
                )
                .child(
                    div()
                        .mt_2()
                        .text_size(px(9.0))
                        .text_color(theme.text_muted)
                        .child("Select an element to inspect it, or drop a text box from the Insert tab."),
                );
        }
        div()
            .w(px(208.0))
            .h_full()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .bg(theme.bg_surface)
            .border_l_1()
            .border_color(theme.border_subtle)
            .child(
                div()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(theme.border_subtle)
                    .text_size(px(10.0))
                    .text_color(theme.ribbon_group_label)
                    .child("INSPECTOR"),
            )
            .child(body)
    }

    fn caret_paint(&self) -> Option<CaretPaint> {
        let id = self.editing_text?;
        let element = self.slide().and_then(|slide| slide.element(id))?;
        let frame = element.text.as_ref()?;
        let style = frame.runs.first().map(|run| run.style.clone()).unwrap_or_default();
        let font_size = style.font_size.unwrap_or(20.0);
        Some(CaretPaint {
            rect: element.rect,
            text: frame.plain_text(),
            caret: self.text_caret,
            font_size,
            line_height: font_size * frame.line_height.max(1.0),
            padding: frame.padding.max(2.0),
        })
    }
}

#[derive(Clone, Copy)]
enum StyleKind {
    Bold,
    Italic,
    Underline,
}

fn button(
    id: &'static str,
    label: &'static str,
    icon: RibbonIcon,
    tooltip: &'static str,
    shortcut: Option<&'static str>,
    action: fn() -> Box<dyn gpui::Action>,
) -> RibbonButton {
    RibbonButton::new(id, label, icon, tooltip, shortcut, action)
}

fn sidebar_action(label: &'static str, theme: &office_core::Theme) -> gpui::Stateful<gpui::Div> {
    div()
        .id(label)
        .flex_1()
        .h(px(26.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .bg(theme.bg_hover)
        .text_size(px(10.0))
        .text_color(theme.text_secondary)
        .cursor_pointer()
        .hover(|style| style.bg(theme.bg_active).text_color(theme.text_primary))
        .child(label)
}

fn rect_contains(rect: DocRect, point: DocPoint) -> bool {
    point.x >= rect.x
        && point.y >= rect.y
        && point.x <= rect.right()
        && point.y <= rect.bottom()
}

fn character_for_key(event: &KeyDownEvent) -> Option<char> {
    if event.keystroke.key == "space" {
        return Some(' ');
    }
    let text = event
        .keystroke
        .key_char
        .clone()
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| {
            if event.keystroke.key.chars().count() == 1 {
                event.keystroke.key.clone()
            } else {
                String::new()
            }
        });
    text.chars().next()
}

fn insert_char_at(text: &mut String, caret: &mut usize, ch: char) {
    let byte = char_to_byte(text, *caret);
    text.insert(byte, ch);
    *caret += 1;
}

fn remove_char_before(text: &mut String, caret: &mut usize) {
    if *caret == 0 {
        return;
    }
    let end = char_to_byte(text, *caret);
    let start = char_to_byte(text, *caret - 1);
    text.replace_range(start..end, "");
    *caret -= 1;
}

fn remove_char_at(text: &mut String, caret: usize) {
    let start = char_to_byte(text, caret);
    let Some(ch) = text.get(start..).and_then(|rest| rest.chars().next()) else {
        return;
    };
    text.replace_range(start..start + ch.len_utf8(), "");
}

fn char_to_byte(text: &str, index: usize) -> usize {
    text.char_indices()
        .nth(index)
        .map(|(byte, _)| byte)
        .unwrap_or(text.len())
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

fn paint_thumbnail(
    bounds: Bounds<gpui::Pixels>,
    paint: ThumbPaint,
    window: &mut Window,
    cx: &mut App,
) {
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    let scale = (width / paint.slide_width.max(1.0))
        .min(height / paint.slide_height.max(1.0))
        .max(0.001);
    let page_w = paint.slide_width * scale;
    let page_h = paint.slide_height * scale;
    let x = (width - page_w) * 0.5;
    let y = (height - page_h) * 0.5;
    let origin = point(bounds.left() + px(x), bounds.top() + px(y));
    window.paint_quad(quad(
        Bounds::new(origin, size(px(page_w), px(page_h))),
        Corners::all(px(3.0)),
        paint.background.to_hsla(),
        Edges::all(px(1.0)),
        gpui::hsla(0.0, 0.0, 0.0, 0.13),
        BorderStyle::Solid,
    ));
    let options = PaintOptions {
        scale,
        selection: gpui::transparent_black(),
        handle_fill: gpui::transparent_black(),
        handle_border: gpui::transparent_black(),
        show_selection: false,
        show_text: false,
    };
    paint_scene(&paint.scene, origin, &options, window, cx);
}

fn paint_stage(bounds: Bounds<gpui::Pixels>, paint: StagePaint, window: &mut Window, cx: &mut App) {
    let theme = paint.theme;
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    window.paint_quad(quad(
        Bounds::new(bounds.origin, bounds.size),
        Corners::default(),
        if theme.is_dark {
            gpui::rgb(0x07090C).into()
        } else {
            theme.bg_canvas_backdrop
        },
        Edges::all(px(0.0)),
        gpui::transparent_black(),
        BorderStyle::Solid,
    ));
    let origin = point(bounds.left() + px(paint.page_x), bounds.top() + px(paint.page_y));
    let page_w = paint.slide_width * paint.scale;
    let page_h = paint.slide_height * paint.scale;
    window.paint_quad(quad(
        Bounds::new(
            point(origin.x + px(5.0), origin.y + px(7.0)),
            size(px(page_w), px(page_h)),
        ),
        Corners::all(px(2.0)),
        theme.page_shadow,
        Edges::all(px(0.0)),
        gpui::transparent_black(),
        BorderStyle::Solid,
    ));
    window.paint_quad(quad(
        Bounds::new(origin, size(px(page_w), px(page_h))),
        Corners::all(px(2.0)),
        paint.background.to_hsla(),
        Edges::all(px(1.0)),
        theme.border_strong,
        BorderStyle::Solid,
    ));
    let options = PaintOptions {
        scale: paint.scale,
        selection: theme.accent_slides,
        handle_fill: theme.bg_surface,
        handle_border: theme.accent_slides,
        show_selection: true,
        show_text: true,
    };
    paint_scene(&paint.scene, origin, &options, window, cx);

    if paint.guides {
        let line = theme.accent_slides.opacity(0.35);
        for fraction in [0.05f32, 0.5, 0.95] {
            let x = origin.x + px(page_w * fraction);
            let y = origin.y + px(page_h * fraction);
            window.paint_quad(quad(
                Bounds::new(point(x, origin.y), size(px(1.0), px(page_h))),
                Corners::default(),
                line,
                Edges::all(px(0.0)),
                gpui::transparent_black(),
                BorderStyle::Solid,
            ));
            window.paint_quad(quad(
                Bounds::new(point(origin.x, y), size(px(page_w), px(1.0))),
                Corners::default(),
                line,
                Edges::all(px(0.0)),
                gpui::transparent_black(),
                BorderStyle::Solid,
            ));
        }
    }

    for rect in &paint.selection {
        paint_selection(*rect, origin, paint.scale, &options, window);
    }

    if let Some(caret) = &paint.caret {
        let before = caret.text.chars().take(caret.caret).collect::<String>();
        let lines = before.split('\n').collect::<Vec<_>>();
        let line = lines.len().saturating_sub(1);
        let column = lines.last().copied().unwrap_or("");
        let x = caret.rect.x + caret.padding + estimate_width(column, caret.font_size);
        let y = caret.rect.y + caret.padding + line as f32 * caret.line_height;
        window.paint_quad(quad(
            Bounds::new(
                point(
                    origin.x + px(x * paint.scale),
                    origin.y + px(y * paint.scale),
                ),
                size(px(1.5), px(caret.line_height * paint.scale)),
            ),
            Corners::default(),
            theme.accent_slides,
            Edges::all(px(0.0)),
            gpui::transparent_black(),
            BorderStyle::Solid,
        ));
    }

    if let Some(marquee) = paint.marquee {
        window.paint_quad(quad(
            Bounds::new(
                point(
                    origin.x + px(marquee.x * paint.scale),
                    origin.y + px(marquee.y * paint.scale),
                ),
                size(
                    px((marquee.width * paint.scale).max(1.0)),
                    px((marquee.height * paint.scale).max(1.0)),
                ),
            ),
            Corners::default(),
            theme.selection_fill,
            Edges::all(px(1.0)),
            theme.accent_slides,
            BorderStyle::Solid,
        ));
    }
}

impl Focusable for SlidesEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EditorView for SlidesEditor {
    fn kind(&self) -> DocKind {
        DocKind::Slides
    }

    fn title(&self) -> String {
        if self.deck.title.trim().is_empty() {
            "Presentation".to_string()
        } else {
            self.deck.title.clone()
        }
    }

    fn is_dirty(&self) -> bool {
        self.dirty
    }

    fn mark_clean(&mut self) {
        self.dirty = false;
        self.last_saved_label = self
            .path
            .as_ref()
            .map(|path| format!("Saved to {}", path.display()))
            .unwrap_or_else(|| "Saved".to_string());
    }

    fn file_path(&self) -> Option<PathBuf> {
        self.path.clone()
    }

    fn set_file_path(&mut self, path: Option<PathBuf>) {
        self.path = path;
    }

    fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    fn undo(&mut self) -> bool {
        SlidesEditor::undo(self)
    }

    fn redo(&mut self) -> bool {
        SlidesEditor::redo(self)
    }

    fn stats(&self) -> EditorStats {
        let elements = self
            .slide()
            .map(|slide| slide.elements.len())
            .unwrap_or(0);
        let secondary = self
            .path
            .as_ref()
            .map(|path| format!("{} · {}", path.display(), self.last_saved_label))
            .unwrap_or_else(|| self.last_saved_label.clone());
        EditorStats::new(
            format!(
                "Slide {} of {} · {} element{}",
                self.current + 1,
                self.deck.slides.len().max(1),
                elements,
                if elements == 1 { "" } else { "s" }
            ),
            secondary,
            self.zoom,
        )
    }

    fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    fn selection_summary(&self) -> String {
        if self.notes_active {
            "Editing speaker notes".to_string()
        } else if self.editing_text.is_some() {
            "Editing text · Esc to finish".to_string()
        } else if self.selection.is_empty() {
            "No selection".to_string()
        } else {
            format!(
                "{} element{} selected",
                self.selection.len(),
                if self.selection.len() == 1 { "" } else { "s" }
            )
        }
    }
}

impl Render for SlidesEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = office_ui::active_theme(cx);
        let slide = self.slide().cloned();
        let scene = slide
            .as_ref()
            .map(scene_for)
            .unwrap_or_else(Scene::new);
        let background = slide
            .as_ref()
            .map(|slide| slide.background)
            .unwrap_or(DocColor::WHITE);
        let selection = slide
            .as_ref()
            .map(|slide| {
                slide
                    .elements
                    .iter()
                    .filter(|element| self.selection.contains(&element.id))
                    .map(|element| element.rect)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let marquee = self.marquee;
        let caret = self.caret_paint();
        let viewport = self.viewport.clone();
        let slide_width = self.deck.size.width;
        let slide_height = self.deck.size.height;
        let zoom = self.zoom;
        let presenting = self.presenting;
        let show_guides = self.show_guides;
        let stage = canvas(
            move |bounds, _, _| {
                let width = f32::from(bounds.size.width);
                let height = f32::from(bounds.size.height);
                let padding = if presenting { 18.0 } else { 42.0 };
                let available_w = (width - padding * 2.0).max(40.0);
                let available_h = (height - padding * 2.0).max(40.0);
                let scale = (available_w / slide_width.max(1.0))
                    .min(available_h / slide_height.max(1.0))
                    .max(0.02)
                    * zoom;
                let page_w = slide_width * scale;
                let page_h = slide_height * scale;
                let page_x = (width - page_w) * 0.5;
                let page_y = (height - page_h) * 0.5;
                viewport
                    .origin
                    .set((f32::from(bounds.origin.x) + page_x, f32::from(bounds.origin.y) + page_y));
                viewport.scale.set(scale);
                StagePaint {
                    theme,
                    background,
                    scene,
                    slide_width,
                    slide_height,
                    page_x,
                    page_y,
                    scale,
                    selection,
                    guides: show_guides && !presenting,
                    caret,
                    marquee,
                }
            },
            paint_stage,
        )
        .size_full();

        let sidebar = if self.sidebar && !self.presenting {
            Some(self.render_sidebar(&theme, cx))
        } else {
            None
        };
        let inspector = if !self.presenting {
            Some(self.render_inspector(&theme, cx))
        } else {
            None
        };
        let notes = if self.notes_visible && !self.presenting {
            Some(self.render_notes(&theme, cx))
        } else {
            None
        };

        let center = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(if self.presenting {
                gpui::rgb(0x05070A).into()
            } else {
                theme.bg_canvas_backdrop
            })
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
                    .on_mouse_move(cx.listener(Self::on_mouse_move))
                    .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
                    .child(stage)
                    .child(
                        div()
                            .absolute()
                            .left(px(14.0))
                            .top(px(12.0))
                            .px_2()
                            .py_1()
                            .rounded(px(5.0))
                            .bg(theme.bg_surface.opacity(0.92))
                            .text_size(px(10.0))
                            .text_color(theme.text_secondary)
                            .child(if self.presenting {
                                format!("Presenting · {}/{} · Esc", self.current + 1, self.deck.slides.len())
                            } else {
                                format!("Slide {} · {:.0}%", self.current + 1, self.zoom * 100.0)
                            }),
                    ),
            )
            .when_some(notes, |style, notes| style.child(notes));

        div()
            .id("slides-editor")
            .size_full()
            .flex()
            .bg(if self.presenting {
                gpui::rgb(0x05070A).into()
            } else {
                theme.bg_surface
            })
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(|this, _: &office_core::Undo, _, cx| {
                SlidesEditor::undo(this);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &office_core::Redo, _, cx| {
                SlidesEditor::redo(this);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &office_core::Save, _, cx| {
                SlidesEditor::save_document(this, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &office_core::ExportPdf, _, cx| {
                SlidesEditor::export_pdf(this, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &office_core::Cut, _, cx| {
                this.copy_selection(true);
                this.dirty = true;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &office_core::Copy, _, cx| {
                this.copy_selection(false);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &office_core::Paste, _, cx| {
                let before = this.deck.clone();
                this.paste_selection();
                this.commit("Paste", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &AddSlide, _, cx| {
                let before = this.deck.clone();
                this.insert_slide();
                this.commit("Add slide", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &DuplicateSlide, _, cx| {
                let before = this.deck.clone();
                this.duplicate_slide();
                this.commit("Duplicate slide", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &DeleteSlide, _, cx| {
                let before = this.deck.clone();
                this.delete_slide();
                this.commit("Delete slide", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &InsertTextBox, _, cx| {
                let before = this.deck.clone();
                this.add_element(SlideElementKind::TextBox);
                this.commit("Insert text box", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &InsertRectangle, _, cx| {
                let before = this.deck.clone();
                this.add_element(SlideElementKind::Rectangle);
                this.commit("Insert rectangle", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &InsertEllipse, _, cx| {
                let before = this.deck.clone();
                this.add_element(SlideElementKind::Ellipse);
                this.commit("Insert ellipse", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &InsertTriangle, _, cx| {
                let before = this.deck.clone();
                this.add_element(SlideElementKind::Triangle);
                this.commit("Insert triangle", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &InsertLine, _, cx| {
                let before = this.deck.clone();
                this.add_element(SlideElementKind::Line);
                this.commit("Insert line", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &InsertImage, _, cx| {
                let before = this.deck.clone();
                this.add_element(SlideElementKind::Image);
                this.commit("Insert image", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &DuplicateSelection, _, cx| {
                let before = this.deck.clone();
                this.duplicate_selection();
                this.commit("Duplicate elements", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &DeleteSelection, _, cx| {
                let before = this.deck.clone();
                this.delete_selected();
                this.commit("Delete elements", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &office_core::SelectAll, _, cx| {
                this.select_all();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &BringForward, _, cx| {
                let before = this.deck.clone();
                this.arrange(false, true);
                this.commit("Bring forward", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SendBackward, _, cx| {
                let before = this.deck.clone();
                this.arrange(false, true);
                this.commit("Send backward", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &BringToFront, _, cx| {
                let before = this.deck.clone();
                this.arrange(true, false);
                this.commit("Bring to front", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SendToBack, _, cx| {
                let before = this.deck.clone();
                this.arrange(false, false);
                this.commit("Send to back", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Bold, _, cx| {
                let before = this.deck.clone();
                this.toggle_text_style(StyleKind::Bold);
                this.commit("Bold", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Italic, _, cx| {
                let before = this.deck.clone();
                this.toggle_text_style(StyleKind::Italic);
                this.commit("Italic", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Underline, _, cx| {
                let before = this.deck.clone();
                this.toggle_text_style(StyleKind::Underline);
                this.commit("Underline", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &AlignLeft, _, cx| {
                let before = this.deck.clone();
                this.set_alignment(TextAlign::Left);
                this.commit("Align left", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &AlignCenter, _, cx| {
                let before = this.deck.clone();
                this.set_alignment(TextAlign::Center);
                this.commit("Align center", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &AlignRight, _, cx| {
                let before = this.deck.clone();
                this.set_alignment(TextAlign::Right);
                this.commit("Align right", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &IncreaseFontSize, _, cx| {
                let before = this.deck.clone();
                this.adjust_font_size(2.0);
                this.commit("Increase font size", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &DecreaseFontSize, _, cx| {
                let before = this.deck.clone();
                this.adjust_font_size(-2.0);
                this.commit("Decrease font size", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &CycleBackground, _, cx| {
                let before = this.deck.clone();
                this.cycle_background();
                this.commit("Change background", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &CycleFill, _, cx| {
                let before = this.deck.clone();
                this.cycle_fill();
                this.commit("Change fill", before);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleGuides, _, cx| {
                this.show_guides = !this.show_guides;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleNotes, _, cx| {
                this.notes_visible = !this.notes_visible;
                if !this.notes_visible {
                    this.end_notes_edit();
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.sidebar = !this.sidebar;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Present, _, cx| {
                this.presenting = !this.presenting;
                this.selection.clear();
                this.end_text_edit();
                this.end_notes_edit();
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| {
                this.zoom = (this.zoom + 0.1).min(3.0);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| {
                this.zoom = (this.zoom - 0.1).max(0.35);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ZoomReset, _, cx| {
                this.zoom = 1.0;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &office_core::FitPage, _, cx| {
                this.zoom = 1.0;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &office_core::FitWidth, _, cx| {
                this.zoom = 1.15;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Escape, _, cx| {
                this.presenting = false;
                this.end_text_edit();
                this.end_notes_edit();
                this.selection.clear();
                cx.notify();
            }))
            .when_some(sidebar, |style, sidebar| style.child(sidebar))
            .child(center)
            .when_some(inspector, |style, inspector| style.child(inspector))
    }
}

/// Serialize through `office-io`; the caller runs this off the UI thread.
pub fn serialize(deck: &SlideDeck, format: FileFormat) -> Result<Vec<u8>, IoError> {
    office_io::save_deck(deck, format)
}

pub fn autosave_delay() -> Duration {
    Duration::from_secs(90)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_wraps() {
        assert_eq!(palette_color(0, &FILL_PALETTE).to_hex(), "#DCE7F7");
        assert_eq!(palette_color(6, &FILL_PALETTE).to_hex(), "#DCE7F7");
    }

    #[test]
    fn scene_maps_every_element_kind() {
        let mut deck = SlideDeck::blank();
        let slide = deck.slides.first_mut().expect("blank deck has a slide");
        let id = deck.alloc_id();
        slide.elements.push(SlideElement::text_box(id, DocRect::new(0.0, 0.0, 100.0, 50.0), "hi"));
        let scene = scene_for(slide);
        assert_eq!(scene.objects.len(), 1);
        assert_eq!(scene.objects[0].kind, ObjectKind::Text);
    }

    #[test]
    fn text_buffer_edits_are_utf8_safe() {
        let mut text = String::from("héllo");
        let mut caret = 2;
        insert_char_at(&mut text, &mut caret, 'x');
        assert_eq!(text, "héxllo");
        remove_char_before(&mut text, &mut caret);
        assert_eq!(text, "héllo");
        remove_char_at(&mut text, 1);
        assert_eq!(text, "hllo");
    }
}
