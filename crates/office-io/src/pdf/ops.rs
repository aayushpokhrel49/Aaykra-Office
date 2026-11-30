//! Low-level page tree operations. Every operation loads the source bytes
//! into a fresh `lopdf::Document`, leaving the caller's original untouched.

use std::collections::BTreeMap;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};

use crate::IoError;
use crate::IoResult;

fn load(bytes: &[u8]) -> IoResult<Document> {
    Document::load_mem(bytes)
        .map_err(|error| IoError::Pdf(format!("could not parse PDF: {error}")))
}

fn save(mut doc: Document) -> IoResult<Vec<u8>> {
    doc.compress();
    let mut out = Vec::new();
    doc.save_to(&mut out)
        .map_err(|error| IoError::Pdf(format!("could not save PDF: {error}")))?;
    Ok(out)
}

fn page_ids(doc: &Document) -> Vec<ObjectId> {
    doc.get_pages().into_values().collect()
}

/// Rebuild the page tree from an explicit list of source page ids. The old
/// nested page tree is left unreferenced and pruned when the document is saved.
fn rebuild_page_tree(doc: &mut Document, order: &[ObjectId]) -> IoResult<()> {
    if order.is_empty() {
        return Err(IoError::Pdf("a PDF must keep at least one page".into()));
    }
    let parent_id = doc.new_object_id();
    for page_id in order {
        let page = doc
            .get_dictionary_mut(*page_id)
            .map_err(|error| IoError::Pdf(format!("invalid page object: {error}")))?;
        page.set("Parent", parent_id);
    }
    let kids: Vec<Object> = order.iter().map(|id| Object::Reference(*id)).collect();
    doc.objects.insert(
        parent_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => order.len() as i64,
        }),
    );
    let catalog_id = catalog_id(doc)?;
    let catalog = doc
        .get_dictionary_mut(catalog_id)
        .map_err(|error| IoError::Pdf(format!("invalid catalog: {error}")))?;
    catalog.set("Pages", parent_id);
    Ok(())
}

fn catalog_id(doc: &Document) -> IoResult<ObjectId> {
    let root = doc
        .trailer
        .get(b"Root")
        .and_then(Object::as_reference)
        .map_err(|error| IoError::Pdf(format!("missing document catalog: {error}")))?;
    Ok(root)
}

/// Extract or reorder pages. `order` contains zero-based source page indices.
pub fn reorder_pages(bytes: &[u8], order: &[usize]) -> IoResult<Vec<u8>> {
    let mut doc = load(bytes)?;
    let source = page_ids(&doc);
    if order.is_empty() {
        return Err(IoError::Pdf("no pages selected".into()));
    }
    let mut selected = Vec::with_capacity(order.len());
    for &index in order {
        let page_id = source
            .get(index)
            .copied()
            .ok_or_else(|| IoError::Pdf(format!("page {} does not exist", index + 1)))?;
        selected.push(page_id);
    }
    rebuild_page_tree(&mut doc, &selected)?;
    save(doc)
}

/// Extract a subset of pages in the given order.
pub fn extract_pages(bytes: &[u8], order: &[usize]) -> IoResult<Vec<u8>> {
    reorder_pages(bytes, order)
}

/// Delete zero-based pages. A PDF cannot be left with no pages.
pub fn delete_pages(bytes: &[u8], pages: &[usize]) -> IoResult<Vec<u8>> {
    let doc = load(bytes)?;
    let source = page_ids(&doc);
    if source.is_empty() {
        return Err(IoError::Pdf("PDF contains no pages".into()));
    }
    let remove: std::collections::HashSet<usize> = pages.iter().copied().collect();
    let order: Vec<usize> = (0..source.len()).filter(|index| !remove.contains(index)).collect();
    if order.is_empty() {
        return Err(IoError::Pdf("at least one page must remain".into()));
    }
    reorder_pages(bytes, &order)
}

/// Rotate one zero-based page by `degrees` (clockwise). Rotation is stored in
/// the page dictionary, so the original glyph data remains untouched.
pub fn rotate_page(bytes: &[u8], page: usize, degrees: i32) -> IoResult<Vec<u8>> {
    let mut doc = load(bytes)?;
    let ids = page_ids(&doc);
    let page_id = ids
        .get(page)
        .copied()
        .ok_or_else(|| IoError::Pdf(format!("page {} does not exist", page + 1)))?;
    let current = doc
        .get_dictionary(page_id)
        .ok()
        .and_then(|dict| dict.get(b"Rotate").ok())
        .and_then(|value| value.as_i64().ok())
        .unwrap_or(0);
    let next = crate::pdf::normalize_rotation(current as i32 + degrees);
    let dict = doc
        .get_dictionary_mut(page_id)
        .map_err(|error| IoError::Pdf(format!("invalid page: {error}")))?;
    dict.set("Rotate", next as i64);
    save(doc)
}

/// Merge several PDFs into a single document. Object graphs from each source
/// are copied with renumbered ids and all indirect references are remapped.
pub fn merge_pdfs(documents: &[Vec<u8>]) -> IoResult<Vec<u8>> {
    if documents.is_empty() {
        return Err(IoError::Pdf("no PDFs selected for merging".into()));
    }
    if documents.len() == 1 {
        return Ok(documents[0].clone());
    }

    let mut output = Document::with_version("1.7");
    let pages_id = output.new_object_id();
    let mut merged_pages: Vec<ObjectId> = Vec::new();

    for source_bytes in documents {
        let source = load(source_bytes)?;
        let source_pages = page_ids(&source);
        let offset = output.max_id;
        let next_max = source.max_id;
        for (id, object) in &source.objects {
            let mut object = object.clone();
            remap_references(&mut object, offset);
            output
                .objects
                .insert((id.0.saturating_add(offset), id.1), object);
        }
        output.max_id = output
            .max_id
            .max(next_max.saturating_add(offset));

        for page_id in source_pages {
            let mapped = (page_id.0.saturating_add(offset), page_id.1);
            if let Ok(page) = output.get_dictionary_mut(mapped) {
                page.set("Parent", pages_id);
            }
            merged_pages.push(mapped);
        }
    }

    if merged_pages.is_empty() {
        return Err(IoError::Pdf("the selected PDFs contain no pages".into()));
    }

    let kids: Vec<Object> = merged_pages.iter().map(|id| Object::Reference(*id)).collect();
    output.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => merged_pages.len() as i64,
        }),
    );
    let catalog_id = output.new_object_id();
    output.objects.insert(
        catalog_id,
        Object::Dictionary(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        }),
    );
    output.trailer.set("Root", catalog_id);
    output.trailer.set("Size", output.max_id as i64);
    save(output)
}

fn remap_references(object: &mut Object, offset: u32) {
    match object {
        Object::Reference((number, generation)) => {
            *number = number.saturating_add(offset);
            *generation = 0;
        }
        Object::Array(array) => {
            for item in array {
                remap_references(item, offset);
            }
        }
        Object::Dictionary(dictionary) => {
            for (_, value) in dictionary.iter_mut() {
                remap_references(value, offset);
            }
        }
        Object::Stream(stream) => {
            for (_, value) in stream.dict.iter_mut() {
                remap_references(value, offset);
            }
        }
        _ => {}
    }
}

/// Append a raw PDF content stream to a page (used by the annotation overlay).
pub fn append_content(bytes: &[u8], page: usize, content: Vec<u8>) -> IoResult<Vec<u8>> {
    let mut doc = load(bytes)?;
    let pages: BTreeMap<u32, ObjectId> = doc.get_pages();
    let page_id = pages
        .get(&((page + 1) as u32))
        .copied()
        .ok_or_else(|| IoError::Pdf(format!("page {} does not exist", page + 1)))?;
    doc.add_page_contents(page_id, content)
        .map_err(|error| IoError::Pdf(format!("could not append page content: {error}")))?;
    save(doc)
}

/// Append a text annotation to a page.
pub fn add_text_annotation(
    bytes: &[u8],
    page: usize,
    x: f32,
    y: f32,
    size: f32,
    color: [f32; 3],
    text: &str,
) -> IoResult<Vec<u8>> {
    let mut content = String::from("q\n");
    content.push_str(&format!("{:.3} {:.3} {:.3} rg\n", color[0], color[1], color[2]));
    content.push_str(&format!("BT /F1 {:.2} Tf 1 0 0 1 {:.2} {:.2} Tm ", size, x, y));
    content.push_str(&format!("({}) Tj ET\nQ\n", escape_pdf_text(text)));
    append_content(bytes, page, content.into_bytes())
}

pub fn escape_pdf_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_ascii() => out.push(c),
            c => {
                let mut buffer = [0u8; 4];
                for byte in c.encode_utf8(&mut buffer).as_bytes() {
                    out.push_str(&format!("\\{:03o}", byte));
                }
            }
        }
    }
    out
}

/// A small helper for building content streams without a full PDF library.
#[derive(Default)]
pub struct ContentStream {
    pub commands: String,
    path_open: bool,
}

impl ContentStream {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn save_state(&mut self) {
        self.commands.push_str("q\n");
    }

    pub fn restore_state(&mut self) {
        if self.path_open {
            self.close_path();
        }
        self.commands.push_str("Q\n");
    }

    pub fn set_fill_rgb(&mut self, [r, g, b]: [f32; 3]) {
        self.commands
            .push_str(&format!("{:.4} {:.4} {:.4} rg\n", r, g, b));
    }

    pub fn set_stroke_rgb(&mut self, [r, g, b]: [f32; 3]) {
        self.commands
            .push_str(&format!("{:.4} {:.4} {:.4} RG\n", r, g, b));
    }

    pub fn set_line_width(&mut self, width: f32) {
        self.commands.push_str(&format!("{width:.3} w\n"));
    }

    pub fn rect(&mut self, x: f32, y: f32, width: f32, height: f32) {
        self.commands
            .push_str(&format!("{x:.3} {y:.3} {width:.3} {height:.3} re\n"));
    }

    pub fn fill_rect(&mut self, x: f32, y: f32, width: f32, height: f32) {
        self.rect(x, y, width, height);
        self.commands.push_str("f\n");
    }

    pub fn stroke_rect(&mut self, x: f32, y: f32, width: f32, height: f32) {
        self.rect(x, y, width, height);
        self.commands.push_str("S\n");
    }

    pub fn circle(&mut self, cx: f32, cy: f32, radius: f32, fill: bool) {
        let k = 0.552_284_8 * radius;
        self.commands.push_str(&format!(
            "{:.3} {:.3} m\n",
            cx - radius,
            cy
        ));
        self.commands.push_str(&format!(
            "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c\n",
            cx - radius,
            cy + k,
            cx - k,
            cy + radius,
            cx,
            cy + radius
        ));
        self.commands.push_str(&format!(
            "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c\n",
            cx + k,
            cy + radius,
            cx + radius,
            cy + k,
            cx + radius,
            cy
        ));
        self.commands.push_str(&format!(
            "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c\n",
            cx + radius,
            cy - k,
            cx + k,
            cy - radius,
            cx,
            cy - radius
        ));
        self.commands.push_str(&format!(
            "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c\n",
            cx - k,
            cy - radius,
            cx - radius,
            cy - k,
            cx - radius,
            cy
        ));
        self.commands.push_str(if fill { "f\n" } else { "S\n" });
    }

    pub fn begin_path(&mut self, x: f32, y: f32) {
        self.commands.push_str(&format!("{x:.3} {y:.3} m\n"));
        self.path_open = true;
    }

    pub fn line_to(&mut self, x: f32, y: f32) {
        self.commands.push_str(&format!("{x:.3} {y:.3} l\n"));
    }

    pub fn close_path(&mut self) {
        if self.path_open {
            self.commands.push_str("h\n");
            self.path_open = false;
        }
    }

    pub fn stroke_path(&mut self) {
        self.close_path();
        self.commands.push_str("S\n");
    }

    pub fn fill_path(&mut self) {
        self.close_path();
        self.commands.push_str("f\n");
    }

    pub fn text(&mut self, x: f32, y: f32, size: f32, font: &str, text: &str) {
        self.commands
            .push_str(&format!("BT /{font} {size:.2} Tf 1 0 0 1 {x:.2} {y:.2} Tm "));
        self.commands
            .push_str(&format!("({}) Tj ET\n", escape_pdf_text(text)));
    }

    pub fn into_stream(self, width: f32, height: f32) -> Stream {
        let mut dict = Dictionary::new();
        dict.set("Type", Object::Name(b"XObject".to_vec()));
        dict.set("Subtype", Object::Name(b"Form".to_vec()));
        dict.set(
            "BBox",
            Object::Array(vec![
                0.into(),
                0.into(),
                Object::Real(width),
                Object::Real(height),
            ]),
        );
        Stream::new(dict, self.commands.into_bytes())
    }
}
