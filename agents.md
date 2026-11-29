# AGENTS.md — All-in-One Rust Office & PDF Suite (GPUI)

This repository contains a native, 120 FPS GPU-accelerated **All-in-One Office & PDF Suite** written in pure Rust using **GPUI** (Zed's hybrid retained/immediate GPU UI framework). It unifies a Word Processor (`Writer`), Spreadsheet Engine (`Calc`), Presentation Editor (`Slides`), and Full PDF Editor (`PDF Studio`) inside a single tabbed, dockable desktop workspace.

---

## 1. Workspace Architecture & Crate Map

Maintain strict separation between core engines, file I/O, reusable UI chrome, and individual editors:

```text
rust-office/
├── Cargo.toml                  # Workspace manifest & shared dependency versions
├── rust-toolchain.toml         # Pinned Rust toolchain compatible with GPUI
├── AGENTS.md                   # Repository context, UI architecture & conventions
├── CLAUDE.md                   # Strict coding, UI & performance enforcement rules
└── crates/
    ├── office-core/            # EditorView trait, DocKind, CommandHistory<T>, GPUI actions!, Theme
    ├── office-canvas/          # Shared 2D vector scene-graph rendered via GPUI canvas()
    ├── office-ui/              # Unified Shell Chrome: Title/TabBar, Ribbon, Home, Sidebars, StatusBar
    ├── office-io/              # .docx, .xlsx, .pptx, .pdf, .csv, .md import/export & converters
    ├── editor-writer/          # Rich-text word processor (document tree, rope buffer, paginated view)
    ├── editor-calc/            # Sparse spreadsheet grid, formula DAG evaluator, GPUI canvas grid
    ├── editor-slides/          # Presentation editor built on office-canvas + slide deck sidebar
    ├── editor-pdf/             # PDF viewer, page organizer (lopdf), canvas annotations & text editor
    └── office-app/             # Binary entry point: Application::new(), keybindings, dialogs, autosave
```

### Dependency Direction Rules
* `office-core` **must never** depend on `office-ui`, `office-io`, `office-canvas`, or any `editor-*` crate.
* `office-canvas` **must only** depend on `office-core` and graphics/geometry crates (`gpui`, `image`, `smallvec`, `serde`). Both `editor-slides` and `editor-pdf` depend on `office-canvas`.
* `editor-writer`, `editor-calc`, `editor-slides`, and `editor-pdf` **must never** import one another directly; cross-format conversions live in `office-io`.

---

## 2. Unified UI/UX & Visual Design System (`office-ui` + `office-core`)

Every editor must share one cohesive, high-craft visual shell so switching between Writer, Calc, Slides, and PDF Studio feels completely seamless:

### A. Window Anatomy & Spatial Hierarchy
1. **Custom Client-Side Title & Tab Bar (`38px` height):**
   - Left: App icon + `+` New Tab button + color-coded document tabs (`#2B579A` Blue badge for Writer, `#217346` Green for Calc, `#D24726` Orange for Slides, `#B30B00` Crimson for PDF Studio) showing filename, dirty dot (`●`), and close (`×`) button.
   - Right: Quick-Save button, Theme toggle (Light / Dark / System), and native window controls (Minimize, Maximize, Close).
2. **Contextual Ribbon Toolbar (`76px` total: `28px` category strip + `48px` tool strip):**
   - Compact, high-density single-row grouped controls separated by `1px` vertical dividers (`office_core::Theme::border_subtle`).
   - Core categories: **Home** (Clipboard, Font, Alignment, Core Format), **Insert** (Table, Image, TextBox, Shape, Page/Slide), **Layout** (Page Setup, Margins, Orientation, Grid/Guides), **Tools** (PDF Merge/Split/Redact, Formulas, Export PDF), **View** (Zoom, Split Pane, Sidebar Toggle).
3. **Workspace Split-Pane Host:**
   - Supports side-by-side split views (e.g., PDF reference on the left, Writer document or Calc sheet on the right) with draggable `4px` resize sashes.
4. **Collapsible Left Navigation Rail (`220px` default, resizable):**
   - **Writer:** Document Outline (Headings) & Page Thumbnails.
   - **Calc:** Sheet Tabs & Named Ranges.
   - **Slides:** Vertical `uniform_list` of Slide Thumbnails with drag-to-reorder.
   - **PDF Studio:** Virtualized Page Thumbnail Grid + Bookmarks/Annotations list.
5. **Document Viewport Canvas:**
   - Centered neutral backdrop (`Theme::canvas_backdrop`) framing crisp elevated document pages/slides (`1px` border + subtle drop shadow) or edge-to-edge virtualized spreadsheet grid.
6. **Unified Status Bar (`26px` height):**
   - Left: Document stats (`Page 2 of 14 • 1,420 words` | `Ready • Sum: 4,250.00` | `Slide 3 of 12`).
   - Right: View mode toggles + interactive Zoom slider (`25%` – `400%`) + `Fit Page` / `Fit Width` button.

### B. Home Launcher Tab (Zero-State Experience)
When launched with no open files or when clicking `+`, open the **Home Dashboard** featuring:
* **Create New Cards:** Blank Document, Blank Spreadsheet, Blank Presentation, Blank PDF.
* **Quick PDF & File Utilities:** Merge PDFs, Split PDF, PDF to Word, Images to PDF, Compress PDF.
* **Recent Files Table:** Filterable list showing file type badge, name, path, last modified timestamp, and pinned status.

### C. Design Tokens & Typography (`office_core::Theme`)
* **Spacing Scale:** Strictly use `4px` grid multiples (`2px`, `4px`, `8px`, `12px`, `16px`, `24px`).
* **Corner Radii:** `4px` for toolbar buttons and inputs, `6px` for dropdowns/popovers, `8px` for modal cards and Home tiles.
* **UI Typography:** System sans-serif (`13px` standard UI labels, `12px` ribbon sub-labels and status bar, `11px` keyboard shortcut badges, `16px` section headers). Tabular numerals (`font-variant-numeric: tabular-nums`) for zoom percentages, rulers, line numbers, and spreadsheet cells.
* **Color Tokens:** Never hardcode hex values in widgets. Always reference semantic tokens from `Theme`:
  - `bg_app`, `bg_ribbon`, `bg_surface`, `bg_elevated`, `bg_canvas_backdrop`
  - `text_primary`, `text_secondary`, `text_muted`, `text_on_accent`
  - `border_subtle`, `border_strong`, `focus_ring`
  - `accent_writer`, `accent_calc`, `accent_slides`, `accent_pdf`, `selection_fill`

---

## 3. Core GPUI Architecture & Optimization Patterns

* **Entity-Driven Views (`Entity<T>` + `Render`):**
  Every open document tab is a GPUI `Entity<T>` implementing `Render` and `office_core::EditorView`. Mutate state inside `entity.update(cx, |state, cx| { ... cx.notify(); })`.
* **Unified Action Dispatch (`gpui::actions!`):**
  All user commands (`Undo`, `Redo`, `Save`, `Open`, `ExportPdf`, `ToggleBold`, `InsertTextBox`, `MergePdf`, `SplitPdf`) must be declared with `gpui::actions!` in `office-core` and bound via `.on_action(cx.listener(...))` so Ribbon clicks and keyboard shortcuts execute identical logic.
* **Command-Pattern Undo/Redo:**
  Every state mutation in `Writer`, `Calc`, `Slides`, and `PDF Studio` must execute through a reversible `Command` struct recorded in `office_core::CommandHistory`.
* **Hybrid Non-Destructive PDF Pipeline:**
  Existing PDF pages are rasterized via `hayro` (or `pdfium-render`) into cached `Arc<gpui::RenderImage>` textures, while annotations, shapes, signatures, and edited text blocks live in an `office-canvas` overlay serialized via `krilla` / `lopdf` upon save.

---

## 4. Build, Check & Verification Commands

* **Fast Type & Borrow Check:** `cargo check --workspace`
* **Run the Application:** `cargo run -p office-app`
* **Lint & Code Quality:** `cargo clippy --workspace --all-targets -- -D warnings`
* **Run Tests:** `cargo test --workspace`
