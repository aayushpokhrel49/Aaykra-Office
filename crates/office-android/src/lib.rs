//! Android JNI bridge for Aaykra Office.
//!
//! This crate is deliberately UI-free. It links the portable document models
//! and the pure-Rust IO/PDF layer, and exposes them to Kotlin through the JNI
//! functions below. The desktop GPUI shell is not part of this library, so an
//! Android build never pulls in the X11 windowing stack.
//!
//! All byte-array parameters are UTF-8 encoded strings (or encoded image
//! bytes). Returning byte arrays instead of `jstring` keeps the ABI simple and
//! avoids locale-dependent encoding on the Java side.

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use jni::JNIEnv;
use jni::objects::{JByteArray, JClass};
use jni::sys::{jbyteArray, jint, jlong};
use office_core::{DocKind, FileFormat};
use office_io::{LoadedDocument, write_atomic};

const ERR_INVALID_HANDLE: jint = -1;
const ERR_INVALID_ARGUMENT: jint = -2;
const ERR_IO: jint = -3;
const ERR_UNSUPPORTED: jint = -4;

struct OpenDocument {
    title: String,
    kind: DocKind,
    document: LoadedDocument,
}

struct Registry {
    documents: HashMap<u64, OpenDocument>,
    next_handle: u64,
    last_error: String,
}

impl Registry {
    fn new() -> Self {
        Self {
            documents: HashMap::new(),
            next_handle: 1,
            last_error: String::new(),
        }
    }
}

fn registry() -> &'static Mutex<Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(Registry::new()))
}

fn set_error(message: impl Into<String>) {
    if let Ok(mut registry) = registry().lock() {
        registry.last_error = message.into();
    }
}

fn from_utf8(bytes: &[u8]) -> Result<String, jint> {
    std::str::from_utf8(bytes)
        .map(str::to_owned)
        .map_err(|_| ERR_INVALID_ARGUMENT)
}

fn read_byte_array<'local>(env: &mut JNIEnv<'local>, value: &JByteArray<'local>) -> Result<Vec<u8>, ()> {
    env.convert_byte_array(value).map_err(|_| ())
}

fn write_byte_array<'local>(env: &mut JNIEnv<'local>, bytes: &[u8]) -> jbyteArray {
    match env.byte_array_from_slice(bytes) {
        Ok(array) => array.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

fn write_string<'local>(env: &mut JNIEnv<'local>, text: &str) -> jbyteArray {
    write_byte_array(env, text.as_bytes())
}

fn with_document<T>(
    handle: jlong,
    f: impl FnOnce(&OpenDocument) -> Result<T, jint>,
) -> Result<T, jint> {
    let registry = registry().lock().map_err(|_| ERR_IO)?;
    let entry = registry.documents.get(&(handle as u64)).ok_or(ERR_INVALID_HANDLE)?;
    f(entry)
}

/// Library version string.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_aaykra_office_OfficeBridge_version<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> jbyteArray {
    write_string(&mut env, concat!(env!("CARGO_PKG_NAME"), " ", env!("CARGO_PKG_VERSION")))
}

/// Open a document from an absolute filesystem path.
///
/// Returns a positive handle, or a negative error code. Call `lastError` for
/// the human-readable message.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_aaykra_office_OfficeBridge_open<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    path: JByteArray<'local>,
) -> jlong {
    let bytes = match read_byte_array(&mut env, &path) {
        Ok(bytes) => bytes,
        Err(()) => {
            set_error("path is not a valid byte array");
            return ERR_INVALID_ARGUMENT as jlong;
        }
    };
    let path = match from_utf8(&bytes) {
        Ok(path) => path,
        Err(code) => {
            set_error("path is not valid UTF-8");
            return code as jlong;
        }
    };
    let document = match office_io::load_from_path(Path::new(&path)) {
        Ok(document) => document,
        Err(error) => {
            set_error(error.to_string());
            return ERR_IO as jlong;
        }
    };
    let title = match &document {
        LoadedDocument::Writer(doc) => doc.title.clone(),
        LoadedDocument::Calc(book) => book.title.clone(),
        LoadedDocument::Slides(deck) => deck.title.clone(),
        LoadedDocument::Pdf(doc) => doc.title.clone(),
    };
    let kind = document.kind();
    let mut registry = match registry().lock() {
        Ok(registry) => registry,
        Err(_) => return ERR_IO as jlong,
    };
    let handle = registry.next_handle;
    registry.next_handle = registry.next_handle.saturating_add(1);
    registry.documents.insert(
        handle,
        OpenDocument {
            title,
            kind,
            document,
        },
    );
    registry.last_error.clear();
    handle as jlong
}

/// Document kind: 0 = Writer, 1 = Calc, 2 = Slides, 3 = PDF.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_aaykra_office_OfficeBridge_kind<'local>(
    _env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
) -> jint {
    match with_document(handle, |entry| Ok(entry.kind as jint)) {
        Ok(kind) => kind,
        Err(code) => code,
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_aaykra_office_OfficeBridge_title<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
) -> jbyteArray {
    let title = with_document(handle, |entry| Ok(entry.title.clone())).unwrap_or_default();
    write_string(&mut env, &title)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_aaykra_office_OfficeBridge_pageCount<'local>(
    _env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
) -> jint {
    let count = with_document(handle, |entry| {
        Ok(match &entry.document {
            LoadedDocument::Writer(doc) => doc.blocks.len() as jint,
            LoadedDocument::Calc(book) => book.sheets.len() as jint,
            LoadedDocument::Slides(deck) => deck.slides.len() as jint,
            LoadedDocument::Pdf(doc) => doc.page_count() as jint,
        })
    });
    count.unwrap_or(0)
}

/// Extract plain text for one page/sheet/slide. Writer ignores the page index
/// and returns the whole document.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_aaykra_office_OfficeBridge_pageText<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
    index: jint,
) -> jbyteArray {
    let text = with_document(handle, |entry| {
        let index = index.max(0) as usize;
        Ok(match &entry.document {
            LoadedDocument::Writer(doc) => doc
                .blocks
                .iter()
                .map(|block| block.plain_text())
                .collect::<Vec<_>>()
                .join("\n"),
            LoadedDocument::Calc(book) => {
                let Some(sheet) = book.sheets.get(index) else {
                    return Ok(String::new());
                };
                let Some((min_col, min_row, max_col, max_row)) = sheet.used_bounds() else {
                    return Ok(String::new());
                };
                let mut lines = Vec::new();
                for row in min_row..=max_row.min(min_row.saturating_add(2000)) {
                    let mut cells = Vec::new();
                    for col in min_col..=max_col.min(min_col.saturating_add(128)) {
                        let value = sheet
                            .cell((col, row))
                            .map(|cell| cell.value.display(cell.style.number_format))
                            .unwrap_or_default();
                        cells.push(value);
                    }
                    lines.push(cells.join("\t"));
                }
                lines.join("\n")
            }
            LoadedDocument::Slides(deck) => {
                let Some(slide) = deck.slides.get(index) else {
                    return Ok(String::new());
                };
                slide
                    .elements
                    .iter()
                    .filter_map(|element| element.text.as_ref())
                    .flat_map(|frame| frame.runs.iter().map(|run| run.text.clone()))
                    .collect::<Vec<_>>()
                    .join(" ")
            }
            LoadedDocument::Pdf(doc) => doc
                .page(index)
                .map(|page| page.plain_text())
                .unwrap_or_default(),
        })
    })
    .unwrap_or_default();
    write_string(&mut env, &text)
}

/// Convert an open document to PDF and write it to `out_path`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_aaykra_office_OfficeBridge_exportPdf<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
    out_path: JByteArray<'local>,
) -> jint {
    let path_bytes = match read_byte_array(&mut env, &out_path) {
        Ok(bytes) => bytes,
        Err(()) => {
            set_error("output path is not a valid byte array");
            return ERR_INVALID_ARGUMENT;
        }
    };
    let path = match from_utf8(&path_bytes) {
        Ok(path) => path,
        Err(code) => return code,
    };
    let result = with_document(handle, |entry| {
        let bytes = match &entry.document {
            LoadedDocument::Writer(doc) => office_io::export_writer_pdf(doc),
            LoadedDocument::Calc(book) => office_io::export_workbook_pdf(book),
            LoadedDocument::Slides(deck) => office_io::export_deck_pdf(deck),
            LoadedDocument::Pdf(doc) => doc.export_flattened(&[]),
        }
        .map_err(|error| {
            set_error(error.to_string());
            ERR_IO
        })?;
        write_atomic(Path::new(&path), &bytes).map_err(|error| {
            set_error(error.to_string());
            ERR_IO
        })
    });
    match result {
        Ok(()) => 0,
        Err(code) => code,
    }
}

/// Save an open document in its native format (or another supported format).
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_aaykra_office_OfficeBridge_saveAs<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
    out_path: JByteArray<'local>,
    format: JByteArray<'local>,
) -> jint {
    let path_bytes = match read_byte_array(&mut env, &out_path) {
        Ok(bytes) => bytes,
        Err(()) => return ERR_INVALID_ARGUMENT,
    };
    let format_bytes = match read_byte_array(&mut env, &format) {
        Ok(bytes) => bytes,
        Err(()) => return ERR_INVALID_ARGUMENT,
    };
    let path = match from_utf8(&path_bytes) {
        Ok(path) => path,
        Err(code) => return code,
    };
    let format_name = match from_utf8(&format_bytes) {
        Ok(format) => format,
        Err(code) => return code,
    };
    let format = match FileFormat::from_path(Path::new(&format!("document.{format_name}"))) {
        Some(format) => format,
        None => return ERR_UNSUPPORTED,
    };
    let result = with_document(handle, |entry| {
        let bytes = match (&entry.document, format) {
            (LoadedDocument::Writer(doc), FileFormat::Docx | FileFormat::Markdown | FileFormat::Text) => office_io::save_writer(doc, format),
            (LoadedDocument::Calc(book), FileFormat::Xlsx | FileFormat::Csv) => office_io::save_workbook(book, format),
            (LoadedDocument::Slides(deck), FileFormat::Pptx) => office_io::save_deck(deck, format),
            (LoadedDocument::Pdf(doc), FileFormat::Pdf) => doc.export_flattened(&[]),
            _ => return Err(ERR_UNSUPPORTED),
        }
        .map_err(|error| {
            set_error(error.to_string());
            ERR_IO
        })?;
        write_atomic(Path::new(&path), &bytes).map_err(|error| {
            set_error(error.to_string());
            ERR_IO
        })
    });
    match result {
        Ok(()) => 0,
        Err(code) => code,
    }
}

/// The most recent error message, or an empty byte array.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_aaykra_office_OfficeBridge_lastError<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> jbyteArray {
    let message = registry()
        .lock()
        .map(|registry| registry.last_error.clone())
        .unwrap_or_else(|_| "registry lock poisoned".to_string());
    write_string(&mut env, &message)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_aaykra_office_OfficeBridge_close<'local>(
    _env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
) {
    if let Ok(mut registry) = registry().lock() {
        registry.documents.remove(&(handle as u64));
    }
}

/// Convert one or more JPEG/PNG images into an A4 PDF. `images` is a JSON
/// array of base64 strings: `["<base64>", ...]`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_aaykra_office_OfficeBridge_imagesToPdf<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    images_json: JByteArray<'local>,
) -> jbyteArray {
    let bytes = match read_byte_array(&mut env, &images_json) {
        Ok(bytes) => bytes,
        Err(()) => return std::ptr::null_mut(),
    };
    let text = match from_utf8(&bytes) {
        Ok(text) => text,
        Err(_) => return std::ptr::null_mut(),
    };
    let encoded: Vec<String> = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(error) => {
            set_error(format!("invalid images JSON: {error}"));
            return std::ptr::null_mut();
        }
    };
    let mut pages = Vec::new();
    for item in encoded {
        use base64::Engine;
        let data = match base64::engine::general_purpose::STANDARD.decode(item) {
            Ok(data) => data,
            Err(error) => {
                set_error(format!("invalid base64 image: {error}"));
                return std::ptr::null_mut();
            }
        };
        let (width, height) = image_dimensions(&data).unwrap_or((595.0, 842.0));
        pages.push((data, width, height));
    }
    match office_io::pdf::images_to_pdf(&pages) {
        Ok(pdf) => write_byte_array(&mut env, &pdf),
        Err(error) => {
            set_error(error.to_string());
            std::ptr::null_mut()
        }
    }
}

fn image_dimensions(data: &[u8]) -> Option<(f32, f32)> {
    let image = image::load_from_memory(data).ok()?;
    Some((image.width() as f32, image.height() as f32))
}

// Keep the raw JNI environment type referenced so the linker does not strip
// the bridge functions when built as a static library.
#[allow(dead_code)]
fn _assert_jni_env_is_pointer_sized(_: *mut c_void) {
    let _ = std::mem::size_of::<JNIEnv<'static>>();
}
