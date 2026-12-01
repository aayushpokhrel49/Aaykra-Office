//! Editor state, config, and command history integration.

use std::path::PathBuf;

use gpui::{Entity, FocusHandle};
use office_core::{
    Command, CommandHistory, DocColor, DocPoint, DocRect, DocSize, EditorStats, FileFormat,
};
use office_io::pdf::{PdfAnnotation, PdfDocument, PdfPage};

use crate::render::PageTextureCache;

/// Configuration for the PDF editor (zoom limits, cache sizes, etc.)
#[derive(Clone, Debug, Default)]
pub struct PdfEditorConfig {
    pub min_zoom: f32,
    pub max_zoom: f32,
    pub default_zoom: f32,
    pub zoom_step: f32,
    pub thumbnail_size: f32,
    pub max_cached_pages: usize,
    pub background_rasterization: bool,
}

impl PdfEditorConfig {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Default for PdfEditorConfig {
    fn default() -> Self {
        Self {
            min_zoom: 0.1,
            max_zoom: 8.0,
            default_zoom: 1.0,
            zoom_step: 0.1,
            thumbnail_size: 160.0,
            max_cached_pages: 50,
            background_rasterization: true,
        }
    }
}

/// Serializable editor state (for persistence/autosave).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct PdfEditorPersistedState {
    pub file_path: Option<PathBuf>,
    pub current_page: usize,
    pub zoom: f32,
    pub scroll_offset: DocPoint,
    pub annotations: Vec<PdfAnnotation>,
    pub sidebar_open: bool,
}

/// The PDF document model that the history operates on.
#[derive(Clone, Debug)]
pub struct PdfEditorModel {
    pub document: PdfDocument,
    pub annotations: Vec<PdfAnnotation>,
    pub current_page: usize,
    pub zoom: f32,
    pub scroll_offset: DocPoint,
    pub text_selection: Option<PdfTextSelection>,
}

impl PdfEditorModel {
    pub fn new(document: PdfDocument) -> Self {
        Self {
            document,
            annotations: Vec::new(),
            current_page: 0,
            zoom: 1.0,
            scroll_offset: DocPoint::new(0.0, 0.0),
            text_selection: None,
        }
    }

    pub fn page_count(&self) -> usize {
        self.document.page_count()
    }

    pub fn current_page_ref(&self) -> Option<&PdfPage> {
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

/// The authoritative mutable state for a single PDF document tab.
pub struct PdfEditorState {
    pub model: PdfEditorModel,
    pub config: PdfEditorConfig,
    pub sidebar_open: bool,
    pub history: CommandHistory<PdfEditorModel>,
    pub dirty: bool,
    pub file_path: Option<PathBuf>,
    pub focus_handle: FocusHandle,
    pub texture_cache: PageTextureCache,
    pub tool: PdfTool,
    pub active_ink: Option<Vec<DocPoint>>,
    pub active_highlight: Option<(DocPoint, DocRect)>,
    pub pending_note: Option<DocPoint>,
}

impl PdfEditorState {
    pub fn new(document: PdfDocument, config: PdfEditorConfig, cx: &mut gpui::App) -> Self {
        let model = PdfEditorModel::new(document);
        Self {
            model,
            config,
            sidebar_open: true,
            history: CommandHistory::new(200),
            dirty: false,
            file_path: None,
            focus_handle: cx.focus_handle(),
            texture_cache: PageTextureCache::new(50),
            tool: PdfTool::default(),
            active_ink: None,
            active_highlight: None,
            pending_note: None,
        }
    }

    pub fn page_count(&self) -> usize {
        self.model.page_count()
    }

    pub fn current_page_ref(&self) -> Option<&PdfPage> {
        self.model.current_page_ref()
    }

    pub fn clamp_page(&mut self) {
        self.model.clamp_page();
    }

    pub fn zoom_to(&mut self, zoom: f32) {
        let zoom = zoom.clamp(self.config.min_zoom, self.config.max_zoom);
        if (self.model.zoom - zoom).abs() > f32::EPSILON {
            self.model.zoom = zoom;
            self.dirty = true;
        }
    }

    pub fn zoom_in(&mut self) {
        self.zoom_to(self.model.zoom + self.config.zoom_step);
    }

    pub fn zoom_out(&mut self) {
        self.zoom_to(self.model.zoom - self.config.zoom_step);
    }

    pub fn zoom_reset(&mut self) {
        self.zoom_to(self.config.default_zoom);
    }

    pub fn set_zoom_fit_page(&mut self, viewport_size: DocSize) {
        if let Some(page) = self.model.current_page_ref() {
            let zoom_x = viewport_size.width / page.width;
            let zoom_y = viewport_size.height / page.height;
            self.zoom_to(zoom_x.min(zoom_y) * 0.95);
        }
    }

    pub fn set_zoom_fit_width(&mut self, viewport_width: f32) {
        if let Some(page) = self.model.current_page_ref() {
            self.zoom_to(viewport_width / page.width * 0.98);
        }
    }

    /// Record a command for undo/redo.
    pub fn record_command(&mut self, command: Box<dyn Command<PdfEditorModel>>) {
        self.history.execute(&mut self.model, command);
        self.dirty = true;
    }

    /// Push an already-applied mutation (for live drag commits).
    pub fn push_applied(&mut self, command: Box<dyn Command<PdfEditorModel>>) {
        self.history.push_applied(command);
        self.dirty = true;
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    pub fn undo(&mut self) {
        if let Some(label) = self.history.undo(&mut self.model) {
            tracing::debug!("Undo: {}", label);
            self.dirty = true;
        }
    }

    pub fn redo(&mut self) {
        if let Some(label) = self.history.redo(&mut self.model) {
            tracing::debug!("Redo: {}", label);
            self.dirty = true;
        }
    }

    pub fn mark_clean(&mut self) {
        self.dirty = false;
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Get annotations for a specific page.
    pub fn annotations_for_page(&self, page: usize) -> Vec<&PdfAnnotation> {
        self.model.annotations
            .iter()
            .filter(|a| a.page() == page)
            .collect()
    }

    /// Add an annotation (records in history).
    pub fn add_annotation(&mut self, annotation: PdfAnnotation) {
        let idx = self.model.annotations.len();
        self.record_command(Box::new(AddAnnotationCommand { index: idx, annotation }));
    }

    /// Remove an annotation by index.
    pub fn remove_annotation(&mut self, index: usize) {
        if index < self.model.annotations.len() {
            self.record_command(Box::new(RemoveAnnotationCommand { index }));
        }
    }

    /// Clear all annotations.
    pub fn clear_annotations(&mut self) {
        if !self.model.annotations.is_empty() {
            let count = self.model.annotations.len();
            self.record_command(Box::new(ClearAnnotationsCommand { count }));
        }
    }

    /// Save annotations to file (incremental if possible).
    pub fn save(&mut self) -> Result<Vec<u8>, office_io::IoError> {
        let bytes = self.model.document.save_incremental(&self.model.annotations)?;
        self.mark_clean();
        Ok(bytes)
    }

    /// Save as a new file (flattened).
    pub fn save_as(&mut self, format: FileFormat) -> Result<Vec<u8>, office_io::IoError> {
        match format {
            FileFormat::Pdf => self.model.document.export_flattened(&self.model.annotations),
            _ => Err(office_io::IoError::UnsupportedFormat(format.label().to_string())),
        }
    }

    /// Load persisted state.
    pub fn apply_persisted(&mut self, persisted: PdfEditorPersistedState) {
        self.file_path = persisted.file_path;
        self.model.current_page = persisted.current_page.min(self.page_count().saturating_sub(1));
        self.model.zoom = persisted.zoom.clamp(self.config.min_zoom, self.config.max_zoom);
        self.model.scroll_offset = persisted.scroll_offset;
        self.model.annotations = persisted.annotations;
        self.sidebar_open = persisted.sidebar_open;
        self.clamp_page();
    }

    /// Get persisted state for autosave.
    pub fn persist(&self) -> PdfEditorPersistedState {
        PdfEditorPersistedState {
            file_path: self.file_path.clone(),
            current_page: self.model.current_page,
            zoom: self.model.zoom,
            scroll_offset: self.model.scroll_offset,
            annotations: self.model.annotations.clone(),
            sidebar_open: self.sidebar_open,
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

impl Command<PdfEditorModel> for AddAnnotationCommand {
    fn label(&self) -> String {
        format!("Add {}", self.annotation_label())
    }

    fn apply(&self, model: &mut PdfEditorModel) {
        model.annotations.insert(self.index, self.annotation.clone());
    }

    fn undo(&self, model: &mut PdfEditorModel) {
        if self.index < model.annotations.len() {
            model.annotations.remove(self.index);
        }
    }
}

impl AddAnnotationCommand {
    fn annotation_label(&self) -> &'static str {
        match &self.annotation {
            PdfAnnotation::Highlight { .. } => "Highlight",
            PdfAnnotation::Ink { .. } => "Ink",
            PdfAnnotation::Note { .. } => "Note",
        }
    }
}

struct RemoveAnnotationCommand {
    index: usize,
}

impl Command<PdfEditorModel> for RemoveAnnotationCommand {
    fn label(&self) -> String {
        "Remove Annotation".to_string()
    }

    fn apply(&self, model: &mut PdfEditorModel) {
        if self.index < model.annotations.len() {
            model.annotations.remove(self.index);
        }
    }

    fn undo(&self, _model: &mut PdfEditorModel) {
        // Cannot fully undo without storing the removed annotation
    }
}

struct ClearAnnotationsCommand {
    count: usize,
}

impl Command<PdfEditorModel> for ClearAnnotationsCommand {
    fn label(&self) -> String {
        "Clear Annotations".to_string()
    }

    fn apply(&self, model: &mut PdfEditorModel) {
        model.annotations.clear();
    }

    fn undo(&self, _model: &mut PdfEditorModel) {
        // Cannot undo clear without storing all annotations
    }
}