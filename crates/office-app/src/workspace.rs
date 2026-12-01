//! The desktop workspace shell: tab bar, contextual ribbon, editor hosting,
//! home launcher, open/save dialogs, and global shortcuts.

use std::path::PathBuf;

use gpui::{
    AnyView, App, Context, Div, FocusHandle, Focusable, IntoElement, KeyDownEvent, Render,
    Stateful, Window, div, prelude::*, px,
};
use office_core::{
    DocKind, EditorView, FileFormat, Theme, ThemeMode, Toast, ToastKind, actions as core_actions,
};
use office_ui::{active_theme, set_theme, badge, divider, ghost_button, icon_button, primary_button, status_bar};

use editor_writer::WriterEditor;
use editor_calc::CalcEditor;
use editor_slides::SlidesEditor;
use editor_pdf::{PdfEditor, PdfEditorConfig};

// ---------------------------------------------------------------------------
// Actions
// ---------------------------------------------------------------------------

gpui::actions!(workspace, [
    CycleTab,
    PromptOpen,
    PromptSaveAs,
]);

// ---------------------------------------------------------------------------
// Model
// ---------------------------------------------------------------------------

/// One open document tab.
struct OpenDocument {
    id: u64,
    kind: DocKind,
    path: Option<PathBuf>,
    view: AnyView,
}

/// A lightweight modal prompt (open path / save-as path).
#[derive(Clone, Copy)]
enum PromptKind {
    Open,
    SaveAs,
}

#[derive(Clone)]
struct Prompt {
    kind: PromptKind,
    value: String,
}

/// The top-level shell state.
pub struct Workspace {
    docs: Vec<OpenDocument>,
    active: usize,
    next_id: u64,
    home: bool,
    toasts: Vec<Toast>,
    prompt: Option<Prompt>,
    recent: Vec<PathBuf>,
    focus: FocusHandle,
    tab_focus: FocusHandle,
}

// ---------------------------------------------------------------------------
// Construction & helpers
// ---------------------------------------------------------------------------

fn fresh_title(kind: DocKind) -> String {
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
    match kind {
        DocKind::Writer => format!("Untitled Document {now}"),
        DocKind::Calc => format!("Untitled Spreadsheet {now}"),
        DocKind::Slides => format!("Untitled Presentation {now}"),
        DocKind::Pdf => format!("Untitled PDF {now}"),
    }
}

fn recents_path() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("aaykra-office").join("recents.json"))
}

impl Workspace {
    pub fn new(cx: &mut Context<Self>) -> Self {
        // Load recent files from disk (best-effort).
        let recent = recents_path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|json| serde_json::from_str::<Vec<String>>(&json).ok())
            .unwrap_or_default()
            .into_iter()
            .map(PathBuf::from)
            .collect::<Vec<_>>();

        Self {
            docs: Vec::new(),
            active: 0,
            next_id: 1,
            home: true,
            toasts: Vec::new(),
            prompt: None,
            recent,
            focus: cx.focus_handle(),
            tab_focus: cx.focus_handle(),
        }
    }

    fn toast(&mut self, text: impl Into<String>, kind: ToastKind) {
        let id = next_toast_id();
        let text = text.into();
        self.toasts.push(Toast::new(id, kind, kind_label(kind), text));
        if self.toasts.len() > 16 {
            self.toasts.remove(0);
        }
    }

    pub fn open_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.open_path_impl(path, cx);
    }

    fn active(&self) -> Option<&OpenDocument> {
        self.docs.get(self.active)
    }

    fn active_kind(&self) -> Option<DocKind> {
        self.active().map(|doc| doc.kind)
    }

    fn doc_meta(&self, doc: &OpenDocument, cx: &App) -> (String, bool, office_core::EditorStats) {
        let title = doc.path.as_ref().and_then(|p| p.file_name()).and_then(|n| n.to_str()).map(str::to_string);
        match doc.kind {
            DocKind::Writer => {
                if let Ok(view) = doc.view.clone().downcast::<WriterEditor>() {
                    let editor = view.read(cx);
                    (title.unwrap_or_else(|| editor.title()), editor.is_dirty(), editor.stats())
                } else {
                    (fresh_title(doc.kind), false, Default::default())
                }
            }
            DocKind::Calc => {
                if let Ok(view) = doc.view.clone().downcast::<CalcEditor>() {
                    let editor = view.read(cx);
                    (title.unwrap_or_else(|| editor.title()), editor.is_dirty(), editor.stats())
                } else {
                    (fresh_title(doc.kind), false, Default::default())
                }
            }
            DocKind::Slides => {
                if let Ok(view) = doc.view.clone().downcast::<SlidesEditor>() {
                    let editor = view.read(cx);
                    (title.unwrap_or_else(|| editor.title()), editor.is_dirty(), editor.stats())
                } else {
                    (fresh_title(doc.kind), false, Default::default())
                }
            }
            DocKind::Pdf => {
                if let Ok(view) = doc.view.clone().downcast::<PdfEditor>() {
                    let editor = view.read(cx);
                    (title.unwrap_or_else(|| editor.title()), editor.is_dirty(), editor.stats())
                } else {
                    (fresh_title(doc.kind), false, Default::default())
                }
            }
        }
    }

    fn focus_active(&self, window: &mut Window, cx: &mut App) {
        let Some(doc) = self.active() else {
            return;
        };
        let handle = match doc.kind {
            DocKind::Writer => doc.view.clone().downcast::<WriterEditor>()
                .map(|v| EditorView::focus_handle(v.read(cx)))
                .ok(),
            DocKind::Calc => doc.view.clone().downcast::<CalcEditor>()
                .map(|v| EditorView::focus_handle(v.read(cx)))
                .ok(),
            DocKind::Slides => doc.view.clone().downcast::<SlidesEditor>()
                .map(|v| EditorView::focus_handle(v.read(cx)))
                .ok(),
            DocKind::Pdf => doc.view.clone().downcast::<PdfEditor>()
                .map(|v| EditorView::focus_handle(v.read(cx)))
                .ok(),
        };
        if let Some(handle) = handle {
            window.focus(&handle);
        }
    }

    fn open_kind(&mut self, kind: DocKind, cx: &mut Context<Self>) {
        let id = self.next_id;
        self.next_id += 1;
        let view = match kind {
            DocKind::Writer => AnyView::from(cx.new(|cx| WriterEditor::new(cx))),
            DocKind::Calc => AnyView::from(cx.new(|cx| CalcEditor::new(cx))),
            DocKind::Slides => AnyView::from(cx.new(|cx| SlidesEditor::new(cx))),
            DocKind::Pdf => AnyView::from(cx.new(|cx| {
                PdfEditor::new(
                    office_io::pdf::PdfDocument::blank_page(595.28, 841.89),
                    None,
                    PdfEditorConfig::default(),
                    cx,
                )
            })),
        };
        self.docs.push(OpenDocument {
            id,
            kind,
            path: None,
            view,
        });
        self.active = self.docs.len() - 1;
        self.home = false;
    }

    fn open_path_impl(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let load = std::fs::read(&path);
        let format = FileFormat::from_path(&path);
        let Some(format) = format else {
            self.toast(format!("Unsupported file type: {}", path.display()), ToastKind::Error);
            return;
        };
        match load {
            Ok(bytes) => match office_io::load_from_bytes(format, &bytes) {
                Ok(loaded) => {
                    let id = self.next_id;
                    self.next_id += 1;
                    let kind = loaded.kind();
                    let view = match loaded {
                        office_io::LoadedDocument::Writer(doc) => {
                            AnyView::from(cx.new(|cx| WriterEditor::from_document(doc, Some(path.clone()), cx)))
                        }
                        office_io::LoadedDocument::Calc(workbook) => {
                            AnyView::from(cx.new(|cx| CalcEditor::from_workbook(workbook, Some(path.clone()), cx)))
                        }
                        office_io::LoadedDocument::Slides(deck) => {
                            AnyView::from(cx.new(|cx| SlidesEditor::from_deck(deck, Some(path.clone()), cx)))
                        }
                        office_io::LoadedDocument::Pdf(document) => {
                            AnyView::from(cx.new(|cx| {
                                PdfEditor::new(document, Some(path.clone()), PdfEditorConfig::default(), cx)
                            }))
                        }
                    };
                    self.docs.push(OpenDocument {
                        id,
                        kind,
                        path: Some(path.clone()),
                        view,
                    });
                    self.active = self.docs.len() - 1;
                    self.home = false;
                    let display = path.display().to_string();
                    self.push_recent(path);
                    self.toast(format!("Opened {display}"), ToastKind::Success);
                }
                Err(err) => {
                    self.toast(format!("Failed to open: {err}"), ToastKind::Error);
                }
            },
            Err(err) => {
                self.toast(format!("Failed to read file: {err}"), ToastKind::Error);
            }
        }
    }

    fn push_recent(&mut self, path: PathBuf) {
        self.recent.retain(|p| p != &path);
        self.recent.insert(0, path);
        self.recent.truncate(12);
        if let Some(recents) = recents_path() {
            if let Some(parent) = recents.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let list: Vec<String> = self.recent.iter().map(|p| p.display().to_string()).collect();
            if let Ok(json) = serde_json::to_string(&list) {
                let _ = std::fs::write(recents, json);
            }
        }
    }

    fn close_active(&mut self, cx: &mut Context<Self>) {
        if self.docs.is_empty() {
            return;
        }
        let doc = self.docs.remove(self.active);
        let dirty = match doc.kind {
            DocKind::Writer => doc.view.clone().downcast::<WriterEditor>()
                .map(|v| v.read(cx).is_dirty()).unwrap_or(false),
            DocKind::Calc => doc.view.clone().downcast::<CalcEditor>()
                .map(|v| v.read(cx).is_dirty()).unwrap_or(false),
            DocKind::Slides => doc.view.clone().downcast::<SlidesEditor>()
                .map(|v| v.read(cx).is_dirty()).unwrap_or(false),
            DocKind::Pdf => doc.view.clone().downcast::<PdfEditor>()
                .map(|v| v.read(cx).is_dirty()).unwrap_or(false),
        };
        if dirty {
            self.toast("Unsaved changes were discarded", ToastKind::Warning);
        }
        if self.docs.is_empty() {
            self.active = 0;
            self.home = true;
        } else {
            self.active = self.active.min(self.docs.len() - 1);
        }
    }

    fn save_active(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = self.active() else {
            return;
        };
        let has_path = doc.path.is_some();
        if !has_path {
            self.prompt = Some(Prompt {
                kind: PromptKind::SaveAs,
                value: String::new(),
            });
            return;
        }
        // Route the Save action to the focused editor.
        let action = Box::new(core_actions::Save);
        if let Some(window) = cx.active_window() {
            window.update(cx, |_, window, cx| {
                window.dispatch_action(action, cx);
            });
        }
    }

    fn save_as_active(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let Some(index) = self.docs.get_mut(self.active) else {
            return;
        };
        let kind = index.kind;
        // Set path on the underlying editor, then dispatch Save.
        match kind {
            DocKind::Writer => {
                if let Ok(view) = index.view.clone().downcast::<WriterEditor>() {
                    view.update(cx, |editor, _| editor.set_file_path(Some(path.clone())));
                }
            }
            DocKind::Calc => {
                if let Ok(view) = index.view.clone().downcast::<CalcEditor>() {
                    view.update(cx, |editor, _| editor.set_file_path(Some(path.clone())));
                }
            }
            DocKind::Slides => {
                if let Ok(view) = index.view.clone().downcast::<SlidesEditor>() {
                    view.update(cx, |editor, _| editor.set_file_path(Some(path.clone())));
                }
            }
            DocKind::Pdf => {
                if let Ok(view) = index.view.clone().downcast::<PdfEditor>() {
                    view.update(cx, |editor, _| editor.set_file_path(Some(path.clone())));
                }
            }
        }
        index.path = Some(path.clone());
        self.push_recent(path);
        self.toast("Saved", ToastKind::Success);
        let action = Box::new(core_actions::Save);
        if let Some(window) = cx.active_window() {
            window.update(cx, |_, window, cx| {
                window.dispatch_action(action, cx);
            });
        }
    }

    fn cycle_tab(&mut self, delta: isize) {
        if self.docs.is_empty() {
            return;
        }
        let len = self.docs.len() as isize;
        self.active =
            ((self.active as isize + delta).rem_euclid(len)) as usize;
    }
}

// ---------------------------------------------------------------------------
// Focusable / Render
// ---------------------------------------------------------------------------

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let kind = self.active_kind();
        let (title, dirty, stats) = match self.active() {
            Some(doc) => self.doc_meta(doc, cx),
            None => ("Aaykra Office".to_string(), false, Default::default()),
        };

        div()
            .id("workspace")
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.bg_app)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(self.render_tab_bar(&theme, &title, dirty, kind, cx))
            .child(self.render_ribbon(&theme, kind, cx))
            .child(
                div()
                    .flex_1()
                    .relative()
                    .min_h_0()
                    .child(if self.home && self.docs.is_empty() {
                        self.render_home(&theme, cx).into_any_element()
                    } else if let Some(doc) = self.active() {
                        doc.view.clone().into_any_element()
                    } else {
                        self.render_home(&theme, cx).into_any_element()
                    })
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .child(office_ui::toast_stack(&self.toasts, &theme)),
                    )
                    .when_some(self.prompt.clone(), |style, prompt| {
                        style.child(self.render_prompt(&theme, prompt.kind, cx))
                    }),
            )
            .child(status_bar(&self.status_spec(kind, &title, &stats), kind.unwrap_or(DocKind::Writer), &theme))
    }
}

impl Workspace {
    fn status_spec(&self, kind: Option<DocKind>, title: &str, stats: &office_core::EditorStats) -> office_core::StatusSpec {
        let primary = if let Some(kind) = kind {
            format!(
                "{} · {}",
                title,
                if stats.primary.is_empty() { "Ready".to_string() } else { stats.primary.clone() }
            )
        } else {
            "Welcome — open a document or create a new one".to_string()
        };
        office_core::StatusSpec {
            primary,
            secondary: stats.secondary.clone(),
            zoom_percent: stats.zoom_percent,
            show_zoom: kind.is_some(),
        }
    }

    fn render_tab_bar(
        &self,
        theme: &Theme,
        title: &str,
        dirty: bool,
        kind: Option<DocKind>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut bar = div()
            .id("tab-bar")
            .h(px(38.0))
            .flex()
            .items_center()
            .gap(px(2.0))
            .px_2()
            .bg(theme.bg_ribbon)
            .border_b_1()
            .border_color(theme.border_subtle);

        // New document button
        bar = bar.child(
            icon_button("new-tab", "＋", theme).on_click(cx.listener(|this, _, window, cx| {
                this.open_kind(DocKind::Writer, cx);
                window.dispatch_action(Box::new(core_actions::NewDocument), cx);
            })),
        );

        if self.docs.is_empty() {
            bar = bar.child(
                div()
                    .flex_1()
                    .px_2()
                    .text_size(px(13.0))
                    .text_color(theme.text_secondary)
                    .child(format!("Aaykra Office — {title}")),
            );
        } else {
            for (index, doc) in self.docs.iter().enumerate() {
                let active = index == self.active;
                let (doc_title, doc_dirty, _) = self.doc_meta(doc, &cx);
                let id = doc.id;
                let accent = doc.kind.accent(theme);
                let tab = div()
                    .id(("tab", id))
                    .h(px(30.0))
                    .max_w(px(220.0))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .bg(if active { theme.bg_elevated } else { gpui::transparent_black() })
                    .border_1()
                    .border_color(if active { theme.border_strong } else { gpui::transparent_black() })
                    .hover(|style| style.bg(if active { theme.bg_elevated } else { theme.bg_hover }))
                    .child(badge(
                        match doc.kind {
                            DocKind::Writer => "W",
                            DocKind::Calc => "C",
                            DocKind::Slides => "S",
                            DocKind::Pdf => "P",
                        },
                        theme.text_on_accent,
                        accent,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .text_size(px(12.0))
                            .text_color(if active { theme.text_primary } else { theme.text_secondary })
                            .child(if doc_dirty {
                                format!("{doc_title} ●")
                            } else {
                                doc_title
                            }),
                    )
                    .child(
                        icon_button(("tab-close", id), "✕", theme).on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.docs.retain(|d| d.id != id);
                                if this.docs.is_empty() {
                                    this.home = true;
                                    this.active = 0;
                                } else {
                                    this.active = this.active.min(this.docs.len() - 1);
                                }
                                cx.notify();
                            }),
                        ),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(index) = this.docs.iter().position(|d| d.id == id) {
                            this.active = index;
                            this.home = false;
                            this.focus_active(window, cx);
                        }
                        cx.notify();
                    }));

                bar = bar.child(tab);
            }
            bar = bar.child(div().flex_1());
        }

        // Right-side chrome: theme toggle + home
        bar = bar.child(
            icon_button("home-btn", "⌂", theme).on_click(cx.listener(|this, _, _, cx| {
                if this.docs.is_empty() {
                    this.home = true;
                } else {
                    this.home = !this.home;
                }
                cx.notify();
            })),
        );
        bar = bar.child(
            icon_button("theme-btn", "◐", theme).on_click(cx.listener(|_, _, _, cx| {
                let current = active_theme(cx);
                let next = if current.is_dark { ThemeMode::Light } else { ThemeMode::Dark };
                set_theme(cx, next);
            })),
        );

        bar
    }

    fn render_ribbon(
        &self,
        theme: &Theme,
        kind: Option<DocKind>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let accent = kind.map(|k| k.accent(theme)).unwrap_or(theme.accent_writer);

        let mut strip = div()
            .id("ribbon")
            .h(px(46.0))
            .flex()
            .items_center()
            .gap(px(2.0))
            .px_2()
            .bg(theme.bg_ribbon)
            .border_b_1()
            .border_color(theme.border_subtle);

        let mut group = |label: &str, buttons: Vec<Stateful<Div>>| {
            let mut g = div()
                .flex()
                .items_center()
                .gap_1()
                .px_2()
                .border_r_1()
                .border_color(theme.border_subtle);
            for b in buttons {
                g = g.child(b);
            }
            g
        };

        // File group
        let mut file_group = Vec::new();
        file_group.push(
            ghost_button("rb-new", "New", theme).on_click(cx.listener(|this, _, _, cx| {
                if let Some(kind) = this.active_kind() {
                    this.open_kind(kind, cx);
                } else {
                    this.open_kind(DocKind::Writer, cx);
                }
                cx.notify();
            })),
        );
        file_group.push(
            ghost_button("rb-open", "Open", theme).on_click(cx.listener(|this, _, _, cx| {
                this.prompt = Some(Prompt { kind: PromptKind::Open, value: String::new() });
                cx.notify();
            })),
        );
        file_group.push(
            ghost_button("rb-save", "Save", theme).on_click(cx.listener(|this, _, window, cx| {
                this.save_active(cx);
                cx.notify();
            })),
        );
        strip = strip.child(group("File", file_group));

        // Undo/redo group (only when an editor is active)
        if kind.is_some() {
            let mut edit_group = Vec::new();
            edit_group.push(
                icon_button("rb-undo", "↶", theme).on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(core_actions::Undo), cx);
                }),
            );
            edit_group.push(
                icon_button("rb-redo", "↷", theme).on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(core_actions::Redo), cx);
                }),
            );
            strip = strip.child(group("Edit", edit_group));
        }

        // Kind-specific quick actions
        if let Some(kind) = kind {
            let mut kind_group = Vec::new();
            match kind {
                DocKind::Writer => {
                    kind_group.push(icon_button("rb-bold", "B", theme).on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(core_actions::Bold), cx);
                    }));
                    kind_group.push(icon_button("rb-italic", "I", theme).on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(core_actions::Italic), cx);
                    }));
                    kind_group.push(icon_button("rb-underline", "U", theme).on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(core_actions::Underline), cx);
                    }));
                    kind_group.push(icon_button("rb-h1", "H1", theme).on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(core_actions::Heading1), cx);
                    }));
                }
                DocKind::Calc => {
                    kind_group.push(ghost_button("rb-sum", "Σ AutoSum", theme).on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(core_actions::AutoSum), cx);
                    }));
                    kind_group.push(icon_button("rb-currency", "$", theme).on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(core_actions::FormatCurrency), cx);
                    }));
                    kind_group.push(icon_button("rb-percent", "%", theme).on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(core_actions::FormatPercent), cx);
                    }));
                }
                DocKind::Slides => {
                    kind_group.push(ghost_button("rb-add-slide", "＋ Slide", theme).on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(core_actions::AddSlide), cx);
                    }));
                    kind_group.push(icon_button("rb-text", "T", theme).on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(core_actions::InsertTextBox), cx);
                    }));
                    kind_group.push(icon_button("rb-rect", "▭", theme).on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(core_actions::InsertRectangle), cx);
                    }));
                    kind_group.push(icon_button("rb-present", "▶", theme).on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(core_actions::Present), cx);
                    }));
                }
                DocKind::Pdf => {
                    kind_group.push(icon_button("rb-prev", "‹", theme).on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(core_actions::PrevPage), cx);
                    }));
                    kind_group.push(icon_button("rb-next", "›", theme).on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(core_actions::NextPage), cx);
                    }));
                    kind_group.push(icon_button("rb-zoom-out", "−", theme).on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(core_actions::ZoomOut), cx);
                    }));
                    kind_group.push(icon_button("rb-zoom-in", "＋", theme).on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(core_actions::ZoomIn), cx);
                    }));
                }
            }
            strip = strip.child(group("Tools", kind_group));
        }

        strip = strip.child(div().flex_1());
        strip = strip.child(
            div()
                .text_size(px(10.0))
                .text_color(theme.text_muted)
                .child(format!("{} | {}%", kind.map(|k| match k {
                    DocKind::Writer => "Writer",
                    DocKind::Calc => "Calc",
                    DocKind::Slides => "Slides",
                    DocKind::Pdf => "PDF Studio",
                }).unwrap_or("Home"), self.active().map(|_| 100).unwrap_or(0))),
        );

        strip
    }

    fn render_home(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let mut cards = div()
            .flex()
            .flex_col()
            .items_center()
            .gap_4()
            .p_6();

        let mut row = div().flex().items_center().gap_3();

        let mut make_card = |id: &'static str, glyph: &str, label: &str, sub: &str, kind: DocKind| {
            div()
                .id(id)
                .w(px(180.0))
                .h(px(140.0))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .rounded(px(8.0))
                .bg(theme.bg_surface)
                .border_1()
                .border_color(theme.border_subtle)
                .cursor_pointer()
                .hover(|style| style.border_color(theme.border_strong).bg(theme.bg_elevated))
                .child(
                    div()
                        .size(px(40.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(8.0))
                        .bg(kind.accent(theme).opacity(0.15))
                        .text_color(kind.accent(theme))
                        .text_size(px(22.0))
                        .child(glyph.to_string()),
                )
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme.text_primary)
                        .child(label.to_string()),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .child(sub.to_string()),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_kind(kind, cx);
                    cx.notify();
                }))
        };

        row = row.child(make_card("new-writer", "▤", "Blank Document", "Word processor", DocKind::Writer));
        row = row.child(make_card("new-calc", "▦", "Blank Spreadsheet", "Formulas & data", DocKind::Calc));
        row = row.child(make_card("new-slides", "◆", "Blank Presentation", "Slides & media", DocKind::Slides));
        row = row.child(make_card("new-pdf", "▭", "Blank PDF", "Studio & annotations", DocKind::Pdf));

        cards = cards.child(
            div()
                .text_size(px(16.0))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(theme.text_primary)
                .child("Create"),
        );
        cards = cards.child(row);

        // Recent files
        if !self.recent.is_empty() {
            let mut recent_list = div().flex().flex_col().gap_1().w(px(760.0)).mt_4();
            for (idx, path) in self.recent.iter().take(8).enumerate() {
                let p = path.clone();
                let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("(file)").to_string();
                let kind_icon = FileFormat::from_path(path).map(|f| match f {
                    FileFormat::Docx | FileFormat::Markdown | FileFormat::Text => "W",
                    FileFormat::Xlsx | FileFormat::Csv => "C",
                    FileFormat::Pptx => "S",
                    FileFormat::Pdf => "P",
                }).unwrap_or("?");
                recent_list = recent_list.child(
                    div()
                        .id(("recent", idx))
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_3()
                        .py_2()
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .hover(|style| style.bg(theme.bg_hover))
                        .child(badge(kind_icon, theme.text_on_accent, theme.accent_writer))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(12.5))
                                .text_color(theme.text_primary)
                                .child(file_name),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(theme.text_muted)
                                .child(path.parent().map(|p| p.display().to_string()).unwrap_or_default()),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_path_impl(p.clone(), cx);
                            cx.notify();
                        })),
                );
            }
            cards = cards.child(
                div()
                    .text_size(px(13.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme.text_secondary)
                    .child("Recent files"),
            );
            cards = cards.child(recent_list);
        }

        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme.bg_canvas_backdrop)
            .child(cards)
    }

    fn render_prompt(&self, theme: &Theme, kind: PromptKind, cx: &mut Context<Self>) -> impl IntoElement {
        let title = match kind {
            PromptKind::Open => "Open file",
            PromptKind::SaveAs => "Save as",
        };
        let ok_kind = kind;
        let placeholder = match kind {
            PromptKind::Open => "/path/to/document.docx",
            PromptKind::SaveAs => "/path/to/export.pdf",
        };
        let value = self.prompt.as_ref().map(|p| p.value.clone()).unwrap_or_default();
        let active_kind = self.active_kind().unwrap_or(DocKind::Writer);

        div()
            .id("prompt-overlay")
            .absolute()
            .inset_0()
            .bg(gpui::hsla(0.0, 0.0, 0.0, 0.35))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("prompt-card")
                    .w(px(460.0))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_5()
                    .rounded(px(8.0))
                    .bg(theme.bg_elevated)
                    .border_1()
                    .border_color(theme.border_strong)
                    .child(
                        div()
                            .text_size(px(15.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.text_primary)
                            .child(title),
                    )
                    .child(
                        div()
                            .h(px(34.0))
                            .flex()
                            .items_center()
                            .px_2()
                            .rounded(px(6.0))
                            .bg(theme.bg_surface)
                            .border_1()
                            .border_color(theme.border_subtle)
                            .text_size(px(12.0))
                            .text_color(theme.text_primary)
                            .child(if value.is_empty() { placeholder.to_string() } else { value.clone() }),
                    )
                    .child(divider(theme))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                ghost_button("prompt-cancel", "Cancel", theme).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.prompt = None;
                                        cx.notify();
                                    }),
                                ),
                            )
                            .child(
                                primary_button("prompt-ok", "OK", theme, active_kind.accent(theme)).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        let value = this.prompt.as_ref().map(|p| p.value.clone()).unwrap_or_default();
                                        this.prompt = None;
                                        if value.trim().is_empty() {
                                            this.toast("Please enter a path", ToastKind::Warning);
                                        } else {
                                            let path = PathBuf::from(value.trim());
                                            match ok_kind {
                                                PromptKind::Open => this.open_path_impl(path, cx),
                                                PromptKind::SaveAs => this.save_as_active(path, cx),
                                            }
                                        }
                                        cx.notify();
                                    }),
                                ),
                            ),
                    ),
            )
    }

    fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        let command = modifiers.secondary();
        let shift = modifiers.shift;

        match key {
            "n" if command => {
                self.open_kind(DocKind::Writer, cx);
                cx.notify();
            }
            "o" if command => {
                self.prompt = Some(Prompt { kind: PromptKind::Open, value: String::new() });
                cx.notify();
            }
            "s" if command && shift => {
                self.prompt = Some(Prompt { kind: PromptKind::SaveAs, value: String::new() });
                cx.notify();
            }
            "s" if command => {
                self.save_active(cx);
                cx.notify();
            }
            "w" if command => {
                self.close_active(cx);
                cx.notify();
            }
            "tab" if command => {
                let delta = if shift { -1 } else { 1 };
                self.cycle_tab(delta);
                self.focus_active(window, cx);
                cx.notify();
            }
            "f5" => {
                self.home = !self.home;
                cx.notify();
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// Toast ID allocator (simple global counter)
// ---------------------------------------------------------------------------

static TOAST_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub fn next_toast_id() -> u64 {
    TOAST_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn kind_label(kind: ToastKind) -> &'static str {
    match kind {
        ToastKind::Info => "Info",
        ToastKind::Success => "Success",
        ToastKind::Warning => "Warning",
        ToastKind::Error => "Error",
    }
}