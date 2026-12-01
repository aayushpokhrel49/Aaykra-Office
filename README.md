# Aaykra Office

A native, GPU-accelerated office and PDF suite built in pure Rust. Desktop
shell uses GPUI on X11; Android apps use the same portable document engine
through a small JNI bridge.

## Workspace

| Crate | Purpose |
| --- | --- |
| `office-core` | UI-independent document models, colour, history, actions, theme tokens |
| `office-io` | DOCX/XLSX/PPTX/CSV/Markdown/Text IO and a pure-Rust PDF reader/writer |
| `office-canvas` | Shared vector scene, hit testing, and GPUI painting helpers |
| `office-ui` | Shared chrome: ribbon, tabs, buttons, status bar, toasts |
| `editor-writer` | Rich text editor |
| `editor-calc` | Spreadsheet editor with sparse cells and formula evaluation |
| `editor-slides` | Slide editor with an editable canvas scene |
| `editor-pdf` | PDF viewer with annotations and non-destructive save |
| `office-app` | Desktop workspace shell and home launcher |
| `office-android` | JNI/cdylib bridge for Android |

`office-core` has a `gpui` feature (enabled by default for desktop crates).
Disable it for mobile or headless builds:

```bash
cargo check -p office-core --no-default-features
```

## Desktop

```bash
cargo run -p office-app
cargo build --release -p office-app
```

The release profile uses thin LTO, a single codegen unit, symbol stripping,
and size-optimised dependencies.

## Android

See [`docs/ANDROID.md`](docs/ANDROID.md). In short:

```bash
cargo ndk -t arm64-v8a -p office-android build --release
```

Then copy `liboffice_android.so` to `app/src/main/jniLibs/<abi>/` and use
`android/OfficeBridge.kt` from Kotlin.

## File support

- Writer: DOCX, Markdown, TXT, PDF export
- Calc: XLSX, CSV, PDF export
- Slides: PPTX, PDF export
- PDF: display-list parsing, vector rendering, annotations, flattening,
  merge/split, and image-to-PDF

All mutations go through reversible `CommandHistory`; actions are shared by
the ribbon and keyboard. IO and recalculation run on background executors.
