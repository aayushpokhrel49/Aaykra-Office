//! Lenient PDF object, page-tree, font, and content-stream parser.

use std::collections::HashMap;
use std::io::Read;
use std::sync::Arc;

use flate2::read::ZlibDecoder;
use office_core::{DocColor, DocPoint, DocRect};

use super::fonts::{PdfFontFace, color_from_pdf, glyph_to_char, winansi_char};
use super::{
    PageSource, PdfAnnotation, PdfDocument, PdfImage, PdfImageFormat, PdfImageRect, PdfItem,
    PdfPage, PdfPath, PdfText, writer,
};
use crate::{IoError, IoResult};

#[derive(Clone, Debug)]
pub(crate) enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Real(f32),
    Name(String),
    String(Vec<u8>),
    Array(Vec<Value>),
    Dict(HashMap<String, Value>),
    Ref(u32, u16),
}

impl Value {
    fn as_dict(&self) -> Option<&HashMap<String, Value>> {
        match self {
            Self::Dict(dict) => Some(dict),
            _ => None,
        }
    }

    fn get(&self, key: &str) -> Option<&Value> {
        self.as_dict().and_then(|dict| dict.get(key))
    }

    fn as_name(&self) -> Option<&str> {
        match self {
            Self::Name(name) => Some(name),
            _ => None,
        }
    }

    fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(value) => Some(*value),
            Self::Real(value) => Some(*value as i64),
            _ => None,
        }
    }

    fn as_f32(&self) -> Option<f32> {
        match self {
            Self::Int(value) => Some(*value as f32),
            Self::Real(value) => Some(*value),
            _ => None,
        }
    }

    fn as_array(&self) -> Option<&[Value]> {
        match self {
            Self::Array(values) => Some(values),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
struct PdfObject {
    value: Value,
    stream: Option<Vec<u8>>,
}

impl Default for PdfObject {
    fn default() -> Self {
        Self {
            value: Value::Null,
            stream: None,
        }
    }
}

struct Document {
    objects: HashMap<(u32, u16), PdfObject>,
    trailer: HashMap<String, Value>,
    max_object: u32,
    startxref: usize,
    encrypted: bool,
}

struct Parser<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn skip_whitespace(&mut self) {
        while let Some(&byte) = self.data.get(self.pos) {
            match byte {
                b' ' | b'\t' | b'\r' | b'\n' | b'\x0c' | b'\0' => self.pos += 1,
                b'%' => {
                    while let Some(&byte) = self.data.get(self.pos) {
                        self.pos += 1;
                        if byte == b'\n' || byte == b'\r' {
                            break;
                        }
                    }
                }
                _ => break,
            }
        }
    }

    fn starts_with(&self, text: &[u8]) -> bool {
        self.data
            .get(self.pos..self.pos + text.len())
            .map(|slice| slice == text)
            .unwrap_or(false)
    }

    fn parse_value(&mut self) -> Option<Value> {
        self.skip_whitespace();
        let byte = *self.data.get(self.pos)?;
        match byte {
            b'<' if self.starts_with(b"<<") => {
                self.pos += 2;
                let mut dict = HashMap::new();
                loop {
                    self.skip_whitespace();
                    if self.starts_with(b">>") {
                        self.pos += 2;
                        break;
                    }
                    if *self.data.get(self.pos)? != b'/' {
                        break;
                    }
                    let key = self.parse_name()?;
                    let value = self.parse_value()?;
                    dict.insert(key, value);
                }
                Some(Value::Dict(dict))
            }
            b'[' => {
                self.pos += 1;
                let mut values = Vec::new();
                loop {
                    self.skip_whitespace();
                    if *self.data.get(self.pos)? == b']' {
                        self.pos += 1;
                        break;
                    }
                    values.push(self.parse_value()?);
                }
                Some(Value::Array(values))
            }
            b'/' => Some(Value::Name(self.parse_name()?)),
            b'(' => Some(Value::String(self.parse_string()?)),
            b'<' => Some(Value::String(self.parse_hex_string()?)),
            b't' if self.starts_with(b"true") => {
                self.pos += 4;
                Some(Value::Bool(true))
            }
            b'f' if self.starts_with(b"false") => {
                self.pos += 5;
                Some(Value::Bool(false))
            }
            b'n' if self.starts_with(b"null") => {
                self.pos += 4;
                Some(Value::Null)
            }
            b'+' | b'-' | b'.' | b'0'..=b'9' => {
                let start = self.pos;
                let number = self.parse_number()?;
                if let Some(int_value) = number.int {
                    let saved = self.pos;
                    self.skip_whitespace();
                    if let Some(generation) = self.parse_unsigned() {
                        self.skip_whitespace();
                        if self.data.get(self.pos) == Some(&b'R')
                            && self
                                .data
                                .get(self.pos + 1)
                                .map(|byte| byte.is_ascii_whitespace())
                                .unwrap_or(true)
                        {
                            self.pos += 1;
                            return Some(Value::Ref(int_value as u32, generation as u16));
                        }
                    }
                    self.pos = saved;
                    return Some(Value::Int(int_value));
                }
                let _ = start;
                Some(Value::Real(number.real.unwrap_or(0.0)))
            }
            _ => {
                let word = self.read_word()?;
                Some(Value::Name(word))
            }
        }
    }

    fn parse_name(&mut self) -> Option<String> {
        if *self.data.get(self.pos)? != b'/' {
            return None;
        }
        self.pos += 1;
        let mut out = String::new();
        while let Some(&byte) = self.data.get(self.pos) {
            if byte.is_ascii_whitespace()
                || matches!(byte, b'/' | b'[' | b']' | b'<' | b'>' | b'(' | b')')
            {
                break;
            }
            if byte == b'#' {
                let hex = self.data.get(self.pos + 1..self.pos + 3)?;
                let value = u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
                out.push(value as char);
                self.pos += 3;
            } else {
                out.push(byte as char);
                self.pos += 1;
            }
        }
        Some(out)
    }

    fn parse_string(&mut self) -> Option<Vec<u8>> {
        if *self.data.get(self.pos)? != b'(' {
            return None;
        }
        self.pos += 1;
        let mut out = Vec::new();
        let mut depth = 1usize;
        while let Some(&byte) = self.data.get(self.pos) {
            self.pos += 1;
            match byte {
                b'(' => {
                    depth += 1;
                    out.push(byte);
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    out.push(byte);
                }
                b'\\' => {
                    let escaped = *self.data.get(self.pos)?;
                    self.pos += 1;
                    match escaped {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0C),
                        b'(' | b')' | b'\\' => out.push(escaped),
                        b'\n' => {}
                        b'\r' => {
                            if self.data.get(self.pos) == Some(&b'\n') {
                                self.pos += 1;
                            }
                        }
                        b'0'..=b'7' => {
                            let mut value = (escaped - b'0') as u16;
                            for _ in 0..2 {
                                match self.data.get(self.pos) {
                                    Some(b'0'..=b'7') => {
                                        let digit = (self.data[self.pos] - b'0') as u16;
                                        value = value * 8 + digit;
                                        self.pos += 1;
                                    }
                                    _ => break,
                                }
                            }
                            out.push(value as u8);
                        }
                        _ => out.push(escaped),
                    }
                }
                _ => out.push(byte),
            }
        }
        Some(out)
    }

    fn parse_hex_string(&mut self) -> Option<Vec<u8>> {
        if *self.data.get(self.pos)? != b'<' {
            return None;
        }
        self.pos += 1;
        let mut digits = Vec::new();
        while let Some(&byte) = self.data.get(self.pos) {
            self.pos += 1;
            if byte == b'>' {
                break;
            }
            if byte.is_ascii_hexdigit() {
                digits.push(byte);
            }
        }
        if digits.len() % 2 == 1 {
            digits.push(b'0');
        }
        let mut out = Vec::with_capacity(digits.len() / 2);
        for chunk in digits.chunks(2) {
            let text = std::str::from_utf8(chunk).ok()?;
            out.push(u8::from_str_radix(text, 16).ok()?);
        }
        Some(out)
    }

    fn parse_number(&mut self) -> Option<Number> {
        let start = self.pos;
        if matches!(self.data.get(self.pos), Some(b'+' | b'-')) {
            self.pos += 1;
        }
        let mut seen_dot = false;
        while let Some(&byte) = self.data.get(self.pos) {
            match byte {
                b'0'..=b'9' => self.pos += 1,
                b'.' if !seen_dot => {
                    seen_dot = true;
                    self.pos += 1;
                }
                _ => break,
            }
        }
        let text = std::str::from_utf8(self.data.get(start..self.pos)?).ok()?;
        if seen_dot {
            Some(Number {
                int: None,
                real: text.parse().ok(),
            })
        } else {
            let int = text.parse::<i64>().ok();
            Some(Number {
                int,
                real: int.map(|value| value as f32),
            })
        }
    }

    fn parse_unsigned(&mut self) -> Option<u64> {
        let start = self.pos;
        while let Some(&byte) = self.data.get(self.pos) {
            if byte.is_ascii_digit() {
                self.pos += 1;
            } else {
                break;
            }
        }
        std::str::from_utf8(self.data.get(start..self.pos)?)
            .ok()?
            .parse()
            .ok()
    }

    fn read_word(&mut self) -> Option<String> {
        let start = self.pos;
        while let Some(&byte) = self.data.get(self.pos) {
            if byte.is_ascii_whitespace() || matches!(byte, b'/' | b'[' | b']' | b'<' | b'>' | b'(' | b')') {
                break;
            }
            self.pos += 1;
        }
        if start == self.pos {
            return None;
        }
        Some(String::from_utf8_lossy(self.data.get(start..self.pos)?).into_owned())
    }
}

struct Number {
    int: Option<i64>,
    real: Option<f32>,
}

pub(crate) fn parse(bytes: &[u8]) -> IoResult<PdfDocument> {
    let mut document = scan_objects(bytes)?;
    let startxref = find_startxref(bytes);
    document.startxref = startxref;
    let root_value = document
        .trailer
        .get("Root")
        .cloned()
        .or_else(|| {
            document.objects.values().find_map(|object| {
                if object.value.get("Type").and_then(Value::as_name) == Some("Catalog") {
                    Some(object.value.clone())
                } else {
                    None
                }
            })
        });
    let root = root_value.as_ref().and_then(|value| match value {
        Value::Ref(number, generation) => Some((*number, *generation)),
        _ => None,
    });
    let root_dict = root_value
        .as_ref()
        .and_then(|value| document.resolve(value))
        .or_else(|| {
            document.objects.values().find_map(|object| {
                if object.value.get("Type").and_then(Value::as_name) == Some("Catalog") {
                    Some(object.value.clone())
                } else {
                    None
                }
            })
        })
        .ok_or_else(|| IoError::Pdf("document has no catalog".to_string()))?;
    if document.encrypted {
        return Err(IoError::Pdf(
            "encrypted PDFs are not supported; remove the password first".to_string(),
        ));
    }
    let pages_value = root_dict
        .get("Pages")
        .cloned()
        .or_else(|| document.find_type("Pages"))
        .ok_or_else(|| IoError::Pdf("document has no page tree".to_string()))?;
    let mut pages = Vec::new();
    let inherited = Inherited::default();
    collect_pages(&document, &pages_value, &inherited, 0, &mut pages)?;
    if pages.is_empty() {
        return Err(IoError::Pdf("document has no pages".to_string()));
    }
    let title = document
        .trailer
        .get("Info")
        .and_then(|value| document.resolve(value))
        .and_then(|info| info.get("Title").cloned())
        .and_then(|value| match value {
            Value::String(bytes) => Some(String::from_utf8_lossy(&bytes).into_owned()),
            Value::Name(name) => Some(name),
            _ => None,
        })
        .unwrap_or_else(|| "Untitled PDF".to_string());
    let version = String::from_utf8_lossy(bytes.get(0..8).unwrap_or_default())
        .trim_start_matches("%PDF-")
        .trim()
        .to_string();
    Ok(PdfDocument {
        title,
        version,
        pages,
        original: Some(Arc::new(bytes.to_vec())),
        startxref,
        root,
        max_object: document.max_object,
        encrypted: false,
    })
}

#[derive(Default)]
struct Inherited {
    media_box: Option<[f32; 4]>,
    resources: Option<Value>,
    rotate: i32,
}

fn collect_pages(
    document: &Document,
    node: &Value,
    inherited: &Inherited,
    depth: usize,
    pages: &mut Vec<PdfPage>,
) -> IoResult<()> {
    if depth > 64 || pages.len() > 20_000 {
        return Ok(());
    }
    let Some(dict) = document.resolve(node) else {
        return Ok(());
    };
    let kind = dict.get("Type").and_then(Value::as_name).unwrap_or_default();
    let mut inherited_next = Inherited {
        media_box: inherited.media_box,
        resources: inherited.resources.clone(),
        rotate: inherited.rotate,
    };
    if let Some(media_box) = dict.get("MediaBox").and_then(|value| document.resolve(value)) {
        if let Some(array) = media_box.as_array() {
            let mut values = [0.0f32; 4];
            for (index, value) in array.iter().take(4).enumerate() {
                values[index] = document.resolve(value).and_then(|v| v.as_f32()).unwrap_or(0.0);
            }
            inherited_next.media_box = Some(values);
        }
    }
    if let Some(resources) = dict.get("Resources").cloned() {
        inherited_next.resources = Some(resources);
    }
    if let Some(rotate) = dict.get("Rotate").and_then(|value| document.resolve(value)).and_then(|v| v.as_int()) {
        inherited_next.rotate = rotate as i32;
    }

    if kind == "Pages" || dict.as_dict().is_some_and(|entries| entries.contains_key("Kids")) {
        if let Some(kids) = dict.get("Kids").and_then(|value| document.resolve(value)) {
            if let Some(kids) = kids.as_array() {
                for kid in kids {
                    collect_pages(document, kid, &inherited_next, depth + 1, pages)?;
                }
            }
        }
        return Ok(());
    }

    let media_box = inherited_next
        .media_box
        .unwrap_or([0.0, 0.0, 612.0, 792.0]);
    let mut width = (media_box[2] - media_box[0]).abs();
    let mut height = (media_box[3] - media_box[1]).abs();
    if width < 1.0 || height < 1.0 {
        width = 612.0;
        height = 792.0;
    }
    let resources = inherited_next.resources.clone().unwrap_or(Value::Dict(HashMap::new()));
    let contents = content_bytes(document, dict.get("Contents"));
    let object_id = match node {
        Value::Ref(number, generation) => Some((*number, *generation)),
        _ => None,
    };
    let source = object_id.map(|object| PageSource {
        object,
        dict: dict.clone(),
    });
    let mut items = Vec::new();
    if let Ok(resources) = ResourceMap::build(document, &resources) {
        let mut interpreter = Interpreter::new(
            document,
            resources,
            media_box[0],
            media_box[1],
            height,
        );
        interpreter.run(&contents, 0);
        items = interpreter.items;
    }
    let rotation = inherited_next.rotate.rem_euclid(360);
    if rotation != 0 {
        rotate_page(&mut items, rotation, width, height);
        if rotation == 90 || rotation == 270 {
            std::mem::swap(&mut width, &mut height);
        }
    }
    pages.push(PdfPage {
        width,
        height,
        rotation,
        items,
        source,
    });
    Ok(())
}

fn content_bytes(document: &Document, contents: Option<&Value>) -> Vec<u8> {
    let Some(contents) = contents else {
        return Vec::new();
    };
    let Some(contents) = document.resolve(contents) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut append = |value: &Value| {
        if let Value::Ref(number, generation) = value {
            if let Some(object) = document.objects.get(&(*number, *generation)) {
                if let Ok(data) = document.decode_stream(object) {
                    out.extend_from_slice(&data);
                    out.push(b'\n');
                }
            }
        }
    };
    match &contents {
        Value::Array(values) => {
            for value in values {
                append(value);
            }
        }
        value => append(value),
    }
    out
}

fn rotate_page(items: &mut [PdfItem], rotation: i32, width: f32, height: f32) {
    let rotate_point = |point: DocPoint| -> DocPoint {
        match rotation {
            90 => DocPoint::new(height - point.y, point.x),
            180 => DocPoint::new(width - point.x, height - point.y),
            270 => DocPoint::new(point.y, width - point.x),
            _ => point,
        }
    };
    for item in items {
        match item {
            PdfItem::Text(text) => {
                let point = rotate_point(DocPoint::new(text.x, text.y));
                text.x = point.x;
                text.y = point.y;
                text.rotation += rotation as f32;
            }
            PdfItem::Path(path) => {
                for point in &mut path.points {
                    *point = rotate_point(*point);
                }
            }
            PdfItem::Image(image) => {
                let mut min = DocPoint::new(f32::MAX, f32::MAX);
                let mut max = DocPoint::new(f32::MIN, f32::MIN);
                for corner in [
                    DocPoint::new(image.rect.x, image.rect.y),
                    DocPoint::new(image.rect.right(), image.rect.y),
                    DocPoint::new(image.rect.x, image.rect.bottom()),
                    DocPoint::new(image.rect.right(), image.rect.bottom()),
                ] {
                    let point = rotate_point(corner);
                    min.x = min.x.min(point.x);
                    min.y = min.y.min(point.y);
                    max.x = max.x.max(point.x);
                    max.y = max.y.max(point.y);
                }
                image.rect = DocRect::new(min.x, min.y, max.x - min.x, max.y - min.y);
            }
        }
    }
}

impl Document {
    fn resolve(&self, value: &Value) -> Option<Value> {
        let mut current = value.clone();
        for _ in 0..32 {
            match current {
                Value::Ref(number, generation) => {
                    current = self.objects.get(&(number, generation))?.value.clone();
                }
                _ => return Some(current),
            }
        }
        None
    }

    fn resolve_ref(&self, value: &Value) -> Option<&PdfObject> {
        match value {
            Value::Ref(number, generation) => self.objects.get(&(*number, *generation)),
            _ => None,
        }
    }

    fn find_type(&self, kind: &str) -> Option<Value> {
        self.objects.values().find_map(|object| {
            if object.value.get("Type").and_then(Value::as_name) == Some(kind) {
                Some(object.value.clone())
            } else {
                None
            }
        })
    }

    fn decode_stream(&self, object: &PdfObject) -> IoResult<Vec<u8>> {
        let raw = object.stream.clone().unwrap_or_default();
        let filters = object
            .value
            .get("Filter")
            .map(|filter| self.resolve(filter).unwrap_or_else(|| filter.clone()));
        let filter_names: Vec<String> = match filters {
            Some(Value::Name(name)) => vec![name],
            Some(Value::Array(values)) => values
                .iter()
                .filter_map(|value| match self.resolve(value) {
                    Some(Value::Name(name)) => Some(name),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        let mut data = raw;
        for filter in filter_names {
            data = match filter.as_str() {
                "FlateDecode" | "Fl" => decode_flate(&data)?,
                "ASCIIHexDecode" | "AHx" => decode_ascii_hex(&data),
                "ASCII85Decode" | "A85" => decode_ascii85(&data),
                "RunLengthDecode" | "RL" => decode_run_length(&data),
                _ => data,
            };
        }
        Ok(data)
    }
}

fn scan_objects(bytes: &[u8]) -> IoResult<Document> {
    let mut document = Document {
        objects: HashMap::new(),
        trailer: HashMap::new(),
        max_object: 0,
        startxref: 0,
        encrypted: false,
    };
    let mut index = 0usize;
    while index + 2 < bytes.len() {
        if bytes.get(index..index + 3) != Some(b"obj") {
            index += 1;
            continue;
        }
        let mut cursor = index;
        while cursor > 0 && bytes[cursor - 1].is_ascii_whitespace() {
            cursor -= 1;
        }
        let gen_end = cursor;
        while cursor > 0 && bytes[cursor - 1].is_ascii_digit() {
            cursor -= 1;
        }
        if cursor == gen_end {
            index += 3;
            continue;
        }
        let generation = parse_u32(&bytes[cursor..gen_end]).unwrap_or(0);
        while cursor > 0 && bytes[cursor - 1].is_ascii_whitespace() {
            cursor -= 1;
        }
        let number_end = cursor;
        while cursor > 0 && bytes[cursor - 1].is_ascii_digit() {
            cursor -= 1;
        }
        if cursor == number_end {
            index += 3;
            continue;
        }
        let object_number = parse_u32(&bytes[cursor..number_end]).unwrap_or(0);
        let mut parser = Parser::new(bytes);
        parser.pos = index + 3;
        parser.skip_whitespace();
        let value = match parser.parse_value() {
            Some(value) => value,
            None => {
                index += 3;
                continue;
            }
        };
        let mut stream = None;
        parser.skip_whitespace();
        if parser.starts_with(b"stream") {
            parser.pos += 6;
            if bytes.get(parser.pos) == Some(&b'\r') {
                parser.pos += 1;
            }
            if bytes.get(parser.pos) == Some(&b'\n') {
                parser.pos += 1;
            }
            let data_start = parser.pos;
            let length = value
                .get("Length")
                .and_then(|length| match length {
                    Value::Int(value) => Some(*value as usize),
                    Value::Ref(_, _) => None,
                    _ => None,
                });
            let data_end = length
                .and_then(|length| {
                    let end = data_start.checked_add(length)?;
                    if end <= bytes.len() {
                        Some(end)
                    } else {
                        None
                    }
                })
                .or_else(|| find_subsequence(bytes, data_start, b"endstream"))
                .unwrap_or(data_start);
            stream = Some(bytes.get(data_start..data_end).unwrap_or_default().to_vec());
            index = data_end.saturating_add(9);
        } else {
            index = parser.pos.saturating_add(3);
        }
        document.max_object = document.max_object.max(object_number);
        document.objects.insert(
            (object_number, generation as u16),
            PdfObject { value, stream },
        );
    }

    // Parse compressed object streams once direct objects are known.
    let object_streams: Vec<PdfObject> = document
        .objects
        .values()
        .filter(|object| object.value.get("Type").and_then(Value::as_name) == Some("ObjStm"))
        .cloned()
        .collect();
    for object in object_streams {
        let Ok(data) = document.decode_stream(&object) else {
            continue;
        };
        let count = object
            .value
            .get("N")
            .and_then(Value::as_int)
            .unwrap_or(0)
            .max(0) as usize;
        let first = object
            .value
            .get("First")
            .and_then(Value::as_int)
            .unwrap_or(0)
            .max(0) as usize;
        let mut header = Parser::new(&data);
        let mut entries = Vec::new();
        for _ in 0..count {
            let number = header.parse_unsigned().unwrap_or(0) as u32;
            let offset = header.parse_unsigned().unwrap_or(0) as usize;
            entries.push((number, offset));
        }
        for (number, offset) in entries {
            if document.objects.contains_key(&(number, 0)) {
                continue;
            }
            let start = first.saturating_add(offset);
            if start >= data.len() {
                continue;
            }
            let mut parser = Parser::new(&data);
            parser.pos = start;
            if let Some(value) = parser.parse_value() {
                document.max_object = document.max_object.max(number);
                document
                    .objects
                    .insert((number, 0), PdfObject { value, stream: None });
            }
        }
    }

    // Trailer dictionaries (last one wins).
    let mut search = 0usize;
    while let Some(position) = find_subsequence(bytes, search, b"trailer") {
        let mut parser = Parser::new(bytes);
        parser.pos = position + 7;
        if let Some(Value::Dict(dict)) = parser.parse_value() {
            for (key, value) in dict {
                document.trailer.insert(key, value);
            }
        }
        search = position + 7;
    }
    if document.trailer.get("Encrypt").is_some() {
        document.encrypted = true;
    }
    if document.trailer.get("Root").is_none()
        && let Some(catalog) = document.objects.values().find(|object| {
            object.value.get("Type").and_then(Value::as_name) == Some("Catalog")
        })
    {
        if let Some(pages) = catalog.value.get("Pages") {
            document.trailer.insert("Root".to_string(), Value::Dict(HashMap::from([(
                "Pages".to_string(),
                pages.clone(),
            )])));
        }
    }
    Ok(document)
}

fn parse_u32(bytes: &[u8]) -> Option<u32> {
    std::str::from_utf8(bytes).ok()?.parse().ok()
}

fn find_startxref(bytes: &[u8]) -> usize {
    let mut search = 0usize;
    let mut last = 0usize;
    while let Some(found) = find_subsequence(bytes, search, b"startxref") {
        let mut parser = Parser::new(bytes);
        parser.pos = found + 9;
        parser.skip_whitespace();
        if let Some(value) = parser.parse_unsigned() {
            last = value as usize;
        }
        search = found + 9;
    }
    last
}

fn find_subsequence(data: &[u8], start: usize, needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || start >= data.len() {
        return None;
    }
    data.get(start..)?
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|offset| start + offset)
}

fn decode_flate(data: &[u8]) -> IoResult<Vec<u8>> {
    let mut decoder = ZlibDecoder::new(data);
    let mut out = Vec::new();
    decoder
        .read_to_end(&mut out)
        .map_err(|error| IoError::Pdf(format!("FlateDecode failed: {error}")))?;
    Ok(out)
}

fn decode_ascii_hex(data: &[u8]) -> Vec<u8> {
    let mut digits = Vec::new();
    for &byte in data {
        if byte == b'>' {
            break;
        }
        if byte.is_ascii_hexdigit() {
            digits.push(byte);
        }
    }
    if digits.len() % 2 == 1 {
        digits.push(b'0');
    }
    digits
        .chunks(2)
        .filter_map(|chunk| {
            let text = std::str::from_utf8(chunk).ok()?;
            u8::from_str_radix(text, 16).ok()
        })
        .collect()
}

fn decode_ascii85(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut group = Vec::new();
    for &byte in data {
        match byte {
            b'~' => break,
            b'z' if group.is_empty() => out.extend_from_slice(&[0, 0, 0, 0]),
            b'!'..=b'u' => {
                group.push(byte - b'!');
                if group.len() == 5 {
                    let mut value = 0u32;
                    for digit in &group {
                        value = value.wrapping_mul(85).wrapping_add(*digit as u32);
                    }
                    out.extend_from_slice(&value.to_be_bytes());
                    group.clear();
                }
            }
            _ => {}
        }
    }
    if group.len() > 1 {
        let mut value = 0u32;
        for digit in &group {
            value = value.wrapping_mul(85).wrapping_add(*digit as u32);
        }
        for _ in group.len()..5 {
            value = value.wrapping_mul(85).wrapping_add(84);
        }
        let bytes = value.to_be_bytes();
        out.extend_from_slice(&bytes[..group.len().saturating_sub(1)]);
    }
    out
}

fn decode_run_length(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut index = 0usize;
    while index < data.len() {
        let length = data[index];
        index += 1;
        match length {
            128 => break,
            0..=127 => {
                let count = length as usize + 1;
                let end = (index + count).min(data.len());
                out.extend_from_slice(&data[index..end]);
                index = end;
            }
            _ => {
                if let Some(&byte) = data.get(index) {
                    out.extend(std::iter::repeat(byte).take(257 - length as usize));
                }
                index += 1;
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Resources and fonts
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct ResourceMap {
    fonts: HashMap<String, FontInfo>,
    xobjects: HashMap<String, Value>,
}

impl ResourceMap {
    fn build(document: &Document, resources: &Value) -> IoResult<Self> {
        let Some(resources) = document.resolve(resources) else {
            return Ok(Self {
                fonts: HashMap::new(),
                xobjects: HashMap::new(),
            });
        };
        let mut fonts = HashMap::new();
        if let Some(font_dict) = resources
            .get("Font")
            .and_then(|value| document.resolve(value))
        {
            if let Some(dict) = font_dict.as_dict() {
                for (name, value) in dict {
                    if let Some(info) = document.parse_font(value) {
                        fonts.insert(name.clone(), info);
                    }
                }
            }
        }
        let mut xobjects = HashMap::new();
        if let Some(xobject_dict) = resources
            .get("XObject")
            .and_then(|value| document.resolve(value))
        {
            if let Some(dict) = xobject_dict.as_dict() {
                for (name, value) in dict {
                    xobjects.insert(name.clone(), value.clone());
                }
            }
        }
        Ok(Self { fonts, xobjects })
    }
}

#[derive(Clone)]
struct FontInfo {
    face: PdfFontFace,
    two_byte: bool,
    to_unicode: HashMap<u32, String>,
    differences: HashMap<u8, char>,
    widths: HashMap<u32, f32>,
    default_width: f32,
}

impl FontInfo {
    fn width(&self, code: u32) -> f32 {
        self.widths.get(&code).copied().unwrap_or(self.default_width)
    }

    fn decode(&self, bytes: &[u8]) -> Vec<(u32, char)> {
        let mut out = Vec::new();
        if self.two_byte {
            for chunk in bytes.chunks(2) {
                let code = if chunk.len() == 2 {
                    ((chunk[0] as u32) << 8) | chunk[1] as u32
                } else {
                    chunk[0] as u32
                };
                let text = self
                    .to_unicode
                    .get(&code)
                    .cloned()
                    .unwrap_or_else(|| char::from_u32(code).map(|ch| ch.to_string()).unwrap_or_default());
                for ch in text.chars() {
                    out.push((code, ch));
                }
            }
        } else {
            for &byte in bytes {
                if byte == 0 {
                    continue;
                }
                let text = self
                    .to_unicode
                    .get(&(byte as u32))
                    .cloned()
                    .or_else(|| self.differences.get(&byte).map(|ch| ch.to_string()))
                    .unwrap_or_else(|| winansi_char(byte).to_string());
                for ch in text.chars() {
                    out.push((byte as u32, ch));
                }
            }
        }
        out
    }
}

impl Document {
    fn parse_font(&self, value: &Value) -> Option<FontInfo> {
        let font = self.resolve(value)?;
        let subtype = font.get("Subtype").and_then(Value::as_name).unwrap_or_default();
        let base = font
            .get("BaseFont")
            .and_then(|value| self.resolve(value))
            .and_then(|value| value.as_name().map(str::to_string))
            .unwrap_or_else(|| "Helvetica".to_string());
        let lower = base.to_ascii_lowercase();
        let bold = lower.contains("bold") || lower.contains("black") || lower.contains("heavy");
        let italic = lower.contains("italic") || lower.contains("oblique");
        let serif = lower.contains("times") || lower.contains("serif") || lower.contains("georgia");
        let family = if serif { Some("Times") } else if lower.contains("courier") { Some("Courier") } else { None };
        let face = PdfFontFace::from_style(bold, italic, family);
        let two_byte = subtype == "Type0";
        let mut to_unicode = HashMap::new();
        if let Some(cmap) = font.get("ToUnicode").and_then(|value| self.resolve_ref(value)) {
            if let Ok(data) = self.decode_stream(cmap) {
                to_unicode = parse_cmap(&data);
            }
        }
        let mut differences = HashMap::new();
        if let Some(encoding) = font.get("Encoding").and_then(|value| self.resolve(value)) {
            if let Some(array) = encoding.get("Differences").and_then(|value| self.resolve(value)).and_then(|value| value.as_array().map(|values| values.to_vec())) {
                let mut code = 0u32;
                for item in array {
                    match item {
                        Value::Int(value) => code = value.max(0) as u32,
                        Value::Name(name) => {
                            if let Some(ch) = glyph_to_char(&name) {
                                if code <= 255 {
                                    differences.insert(code as u8, ch);
                                }
                            }
                            code = code.saturating_add(1);
                        }
                        _ => {}
                    }
                }
            }
        }
        let mut widths = HashMap::new();
        let mut default_width = if two_byte { 1000.0 } else { 500.0 };
        if two_byte {
            if let Some(descendants) = font.get("DescendantFonts").and_then(|value| self.resolve(value)).and_then(|value| value.as_array().map(|values| values.to_vec())) {
                if let Some(descendant) = descendants.first().and_then(|value| self.resolve(value)) {
                    if let Some(width_array) = descendant.get("W").and_then(|value| self.resolve(value)).and_then(|value| value.as_array().map(|values| values.to_vec())) {
                        parse_type0_widths(self, &width_array, &mut widths);
                    }
                    if let Some(dw) = descendant.get("DW").and_then(|value| self.resolve(value)).and_then(|v| v.as_f32()) {
                        default_width = dw;
                    }
                }
            }
        } else {
            let first = font.get("FirstChar").and_then(|value| self.resolve(value)).and_then(|v| v.as_int()).unwrap_or(0);
            if let Some(array) = font.get("Widths").and_then(|value| self.resolve(value)).and_then(|value| value.as_array().map(|values| values.to_vec())) {
                for (index, width) in array.iter().enumerate() {
                    if let Some(width) = self.resolve(width).and_then(|v| v.as_f32()) {
                        widths.insert(first as u32 + index as u32, width);
                    }
                }
            }
        }
        Some(FontInfo {
            face,
            two_byte,
            to_unicode,
            differences,
            widths,
            default_width,
        })
    }
}

fn parse_type0_widths(document: &Document, array: &[Value], widths: &mut HashMap<u32, f32>) {
    let mut index = 0usize;
    while index < array.len() {
        let Some(start) = document.resolve(&array[index]).and_then(|v| v.as_int()) else {
            index += 1;
            continue;
        };
        index += 1;
        let Some(next) = array.get(index) else {
            break;
        };
        if let Some(end) = document.resolve(next).and_then(|v| v.as_int()) {
            index += 1;
            if let Some(width) = array.get(index).and_then(|value| document.resolve(value)).and_then(|v| v.as_f32()) {
                let start = start.max(0) as u32;
                let end = end.max(start as i64) as u32;
                for code in start..=end.min(start.saturating_add(65_535)) {
                    widths.insert(code, width);
                }
            }
            index += 1;
        } else if let Some(width_array) = document.resolve(next).and_then(|value| value.as_array().map(|values| values.to_vec())) {
            index += 1;
            for (offset, width) in width_array.iter().enumerate() {
                if let Some(width) = document.resolve(width).and_then(|v| v.as_f32()) {
                    widths.insert(start.max(0) as u32 + offset as u32, width);
                }
            }
        } else {
            index += 1;
        }
    }
}

fn parse_cmap(data: &[u8]) -> HashMap<u32, String> {
    let mut map = HashMap::new();
    let text = String::from_utf8_lossy(data);
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let mut index = 0usize;
    while index < tokens.len() {
        match tokens[index] {
            "beginbfchar" => {
                index += 1;
                while index + 1 < tokens.len() && tokens[index] != "endbfchar" {
                    if let (Some(code), Some(value)) = (parse_cmap_code(tokens[index]), parse_cmap_string(tokens[index + 1])) {
                        map.insert(code, value);
                    }
                    index += 2;
                }
            }
            "beginbfrange" => {
                index += 1;
                while index + 2 < tokens.len() && tokens[index] != "endbfrange" {
                    if let (Some(start), Some(end)) = (parse_cmap_code(tokens[index]), parse_cmap_code(tokens[index + 1])) {
                        let destination = tokens[index + 2];
                        if destination.starts_with('[') {
                            index += 3;
                        } else if let Some(value) = parse_cmap_string(destination.trim_end_matches('>').trim_start_matches('<')) {
                            let mut chars = value.chars();
                            let first = chars.next().unwrap_or('?');
                            for code in start..=end.min(start.saturating_add(65_535)) {
                                let offset = code - start;
                                let ch = char::from_u32(first as u32 + offset as u32).unwrap_or('?');
                                map.insert(code, ch.to_string());
                            }
                            index += 3;
                        } else {
                            index += 1;
                        }
                    } else {
                        index += 1;
                    }
                }
            }
            _ => index += 1,
        }
    }
    map
}

fn parse_cmap_code(token: &str) -> Option<u32> {
    let token = token.trim();
    if token.starts_with('<') {
        let token = token.trim_start_matches('<').trim_end_matches('>');
        u32::from_str_radix(token, 16).ok()
    } else {
        token.parse().ok()
    }
}

fn parse_cmap_string(token: &str) -> Option<String> {
    let token = token.trim_start_matches('<').trim_end_matches('>');
    if token.is_empty() {
        return None;
    }
    let mut bytes = Vec::new();
    let mut chars = token.chars();
    while let (Some(a), Some(b)) = (chars.next(), chars.next()) {
        let value = u8::from_str_radix(&format!("{a}{b}"), 16).ok()?;
        bytes.push(value);
    }
    Some(String::from_utf16_lossy(
        &bytes
            .chunks(2)
            .map(|chunk| {
                if chunk.len() == 2 {
                    ((chunk[0] as u16) << 8) | chunk[1] as u16
                } else {
                    chunk[0] as u16
                }
            })
            .collect::<Vec<_>>(),
    ))
}

// ---------------------------------------------------------------------------
// Content streams
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct Matrix {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    f: f32,
}

impl Matrix {
    const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    fn translate(x: f32, y: f32) -> Self {
        Self {
            e: x,
            f: y,
            ..Self::IDENTITY
        }
    }

    fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }

    fn then(&self, next: Self) -> Self {
        Self {
            a: self.a * next.a + self.b * next.c,
            b: self.a * next.b + self.b * next.d,
            c: self.c * next.a + self.d * next.c,
            d: self.c * next.b + self.d * next.d,
            e: self.e * next.a + self.f * next.c + next.e,
            f: self.e * next.b + self.f * next.d + next.f,
        }
    }

    fn scale(&self) -> f32 {
        (self.a * self.a + self.b * self.b).sqrt().max(0.0001)
    }

    fn rotation(&self) -> f32 {
        self.b.atan2(self.a).to_degrees()
    }
}

#[derive(Clone)]
struct GraphicsState {
    ctm: Matrix,
    fill: DocColor,
    stroke: DocColor,
    line_width: f32,
    text: TextState,
}

#[derive(Clone)]
struct TextState {
    font_name: String,
    font_size: f32,
    char_spacing: f32,
    word_spacing: f32,
    hscale: f32,
    leading: f32,
    rise: f32,
    render_mode: i32,
    text_matrix: Matrix,
    line_matrix: Matrix,
}

impl Default for TextState {
    fn default() -> Self {
        Self {
            font_name: String::new(),
            font_size: 12.0,
            char_spacing: 0.0,
            word_spacing: 0.0,
            hscale: 1.0,
            leading: 0.0,
            rise: 0.0,
            render_mode: 0,
            text_matrix: Matrix::IDENTITY,
            line_matrix: Matrix::IDENTITY,
        }
    }
}

impl GraphicsState {
    fn new(origin_x: f32, origin_y: f32) -> Self {
        Self {
            ctm: Matrix::translate(-origin_x, -origin_y),
            fill: DocColor::BLACK,
            stroke: DocColor::BLACK,
            line_width: 1.0,
            text: TextState::default(),
        }
    }
}

struct Interpreter<'a> {
    document: &'a Document,
    resources: ResourceMap,
    height: f32,
    state: GraphicsState,
    stack: Vec<GraphicsState>,
    items: Vec<PdfItem>,
    subpaths: Vec<Subpath>,
    path_closed: bool,
    current_point: (f32, f32),
}

struct Subpath {
    points: Vec<(f32, f32)>,
    closed: bool,
}

impl<'a> Interpreter<'a> {
    fn new(
        document: &'a Document,
        resources: ResourceMap,
        origin_x: f32,
        origin_y: f32,
        height: f32,
    ) -> Self {
        Self {
            document,
            resources,
            height,
            state: GraphicsState::new(origin_x, origin_y),
            stack: Vec::new(),
            items: Vec::new(),
            subpaths: Vec::new(),
            path_closed: false,
            current_point: (0.0, 0.0),
        }
    }

    fn run(&mut self, data: &[u8], depth: usize) {
        if depth > 12 || self.items.len() > 200_000 {
            return;
        }
        let mut pos = 0usize;
        let mut operands: Vec<Operand> = Vec::new();
        while pos < data.len() {
            match parse_operand(data, &mut pos) {
                Some(Operand::Operator(op)) => {
                    if op == "BI" {
                        // Inline image: jump to the EI marker. The image data is
                        // binary and must not be interpreted as operators.
                        if let Some(end) = find_subsequence(data, pos, b"EI") {
                            pos = end + 2;
                        } else {
                            break;
                        }
                        operands.clear();
                        continue;
                    }
                    self.execute(&op, &mut operands, depth);
                    operands.clear();
                }
                Some(operand) => {
                    if operands.len() < 64 {
                        operands.push(operand);
                    }
                }
                None => break,
            }
        }
    }

    fn execute(&mut self, operator: &str, operands: &mut Vec<Operand>, depth: usize) {
        match operator {
            "q" => self.stack.push(self.state.clone()),
            "Q" => {
                if let Some(state) = self.stack.pop() {
                    self.state = state;
                }
            }
            "cm" => {
                if let Some([a, b, c, d, e, f]) = numbers::<6>(operands) {
                    let matrix = Matrix {
                        a,
                        b,
                        c,
                        d,
                        e,
                        f,
                    };
                    self.state.ctm = matrix.then(self.state.ctm);
                }
            }
            "g" => {
                if let Some([gray]) = numbers::<1>(operands) {
                    self.state.fill = color_from_pdf(&[gray]);
                }
            }
            "G" => {
                if let Some([gray]) = numbers::<1>(operands) {
                    self.state.stroke = color_from_pdf(&[gray]);
                }
            }
            "rg" => {
                if let Some([r, g, b]) = numbers::<3>(operands) {
                    self.state.fill = color_from_pdf(&[r, g, b]);
                }
            }
            "RG" => {
                if let Some([r, g, b]) = numbers::<3>(operands) {
                    self.state.stroke = color_from_pdf(&[r, g, b]);
                }
            }
            "k" => {
                if let Some([c, m, y, k]) = numbers::<4>(operands) {
                    self.state.fill = color_from_pdf(&[c, m, y, k]);
                }
            }
            "K" => {
                if let Some([c, m, y, k]) = numbers::<4>(operands) {
                    self.state.stroke = color_from_pdf(&[c, m, y, k]);
                }
            }
            "w" => {
                if let Some(value) = first_number(operands) {
                    self.state.line_width = value.max(0.1);
                }
            }
            "m" => {
                if let Some([x, y]) = numbers::<2>(operands) {
                    self.subpaths.push(Subpath {
                        points: vec![(x, y)],
                        closed: false,
                    });
                    self.current_point = (x, y);
                    self.path_closed = false;
                }
            }
            "l" => {
                if let Some([x, y]) = numbers::<2>(operands) {
                    if let Some(path) = self.subpaths.last_mut() {
                        path.points.push((x, y));
                    }
                    self.current_point = (x, y);
                }
            }
            "c" => {
                if let Some([x1, y1, x2, y2, x3, y3]) = numbers::<6>(operands) {
                    let start = self.current_point;
                    let mut path = self.subpaths.last_mut();
                    for step in 1..=10 {
                        let t = step as f32 / 10.0;
                        let point = cubic(start, (x1, y1), (x2, y2), (x3, y3), t);
                        if let Some(path) = path.as_mut() {
                            path.points.push(point);
                        }
                    }
                    self.current_point = (x3, y3);
                }
            }
            "v" => {
                if let Some([x2, y2, x3, y3]) = numbers::<4>(operands) {
                    let start = self.current_point;
                    for step in 1..=8 {
                        let t = step as f32 / 8.0;
                        let point = cubic(start, start, (x2, y2), (x3, y3), t);
                        if let Some(path) = self.subpaths.last_mut() {
                            path.points.push(point);
                        }
                    }
                    self.current_point = (x3, y3);
                }
            }
            "y" => {
                if let Some([x1, y1, x3, y3]) = numbers::<4>(operands) {
                    let start = self.current_point;
                    for step in 1..=8 {
                        let t = step as f32 / 8.0;
                        let point = cubic(start, (x1, y1), (x3, y3), (x3, y3), t);
                        if let Some(path) = self.subpaths.last_mut() {
                            path.points.push(point);
                        }
                    }
                    self.current_point = (x3, y3);
                }
            }
            "re" => {
                if let Some([x, y, w, h]) = numbers::<4>(operands) {
                    self.subpaths.push(Subpath {
                        points: vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)],
                        closed: true,
                    });
                    self.current_point = (x, y);
                }
            }
            "h" => {
                if let Some(path) = self.subpaths.last_mut() {
                    path.closed = true;
                }
            }
            "S" => self.paint_path(PathPaint::Stroke),
            "s" => {
                if let Some(path) = self.subpaths.last_mut() {
                    path.closed = true;
                }
                self.paint_path(PathPaint::Stroke);
            }
            "f" | "F" | "f*" => self.paint_path(PathPaint::Fill),
            "B" | "B*" => self.paint_path(PathPaint::Both),
            "b" | "b*" => {
                if let Some(path) = self.subpaths.last_mut() {
                    path.closed = true;
                }
                self.paint_path(PathPaint::Both);
            }
            "n" => self.clear_path(),
            "BT" => {
                self.state.text.text_matrix = Matrix::IDENTITY;
                self.state.text.line_matrix = Matrix::IDENTITY;
            }
            "ET" => {}
            "Tf" => {
                if operands.len() >= 2 {
                    if let Some(name) = as_name(&operands[operands.len() - 2]) {
                        self.state.text.font_name = name;
                    }
                    if let Some(size) = as_number(&operands[operands.len() - 1]) {
                        self.state.text.font_size = size;
                    }
                }
            }
            "Tc" => {
                if let Some(value) = first_number(operands) {
                    self.state.text.char_spacing = value;
                }
            }
            "Tw" => {
                if let Some(value) = first_number(operands) {
                    self.state.text.word_spacing = value;
                }
            }
            "Tz" => {
                if let Some(value) = first_number(operands) {
                    self.state.text.hscale = value / 100.0;
                }
            }
            "TL" => {
                if let Some(value) = first_number(operands) {
                    self.state.text.leading = value;
                }
            }
            "Ts" => {
                if let Some(value) = first_number(operands) {
                    self.state.text.rise = value;
                }
            }
            "Tr" => {
                if let Some(value) = first_number(operands) {
                    self.state.text.render_mode = value as i32;
                }
            }
            "Td" => {
                if let Some([tx, ty]) = numbers::<2>(operands) {
                    self.state.text.line_matrix = Matrix::translate(tx, ty).then(self.state.text.line_matrix);
                    self.state.text.text_matrix = self.state.text.line_matrix;
                }
            }
            "TD" => {
                if let Some([tx, ty]) = numbers::<2>(operands) {
                    self.state.text.leading = -ty;
                    self.state.text.line_matrix = Matrix::translate(tx, ty).then(self.state.text.line_matrix);
                    self.state.text.text_matrix = self.state.text.line_matrix;
                }
            }
            "Tm" => {
                if let Some([a, b, c, d, e, f]) = numbers::<6>(operands) {
                    let matrix = Matrix { a, b, c, d, e, f };
                    self.state.text.line_matrix = matrix;
                    self.state.text.text_matrix = matrix;
                }
            }
            "T*" => {
                self.state.text.line_matrix = Matrix::translate(0.0, -self.state.text.leading)
                    .then(self.state.text.line_matrix);
                self.state.text.text_matrix = self.state.text.line_matrix;
            }
            "Tj" => {
                if let Some(Operand::String(bytes)) = operands.last() {
                    self.show_text(bytes);
                }
            }
            "'" => {
                self.state.text.line_matrix = Matrix::translate(0.0, -self.state.text.leading)
                    .then(self.state.text.line_matrix);
                self.state.text.text_matrix = self.state.text.line_matrix;
                if let Some(Operand::String(bytes)) = operands.last() {
                    self.show_text(bytes);
                }
            }
            "\"" => {
                if operands.len() >= 3 {
                    if let Some(word) = as_number(&operands[operands.len() - 3]) {
                        self.state.text.word_spacing = word;
                    }
                    if let Some(chars) = as_number(&operands[operands.len() - 2]) {
                        self.state.text.char_spacing = chars;
                    }
                }
                self.state.text.line_matrix = Matrix::translate(0.0, -self.state.text.leading)
                    .then(self.state.text.line_matrix);
                self.state.text.text_matrix = self.state.text.line_matrix;
                if let Some(Operand::String(bytes)) = operands.last() {
                    self.show_text(bytes);
                }
            }
            "TJ" => {
                if let Some(Operand::Array(values)) = operands.last() {
                    for value in values {
                        match value {
                            Operand::String(bytes) => self.show_text(bytes),
                            Operand::Number(adjustment) => {
                                let tx = -adjustment / 1000.0
                                    * self.state.text.font_size
                                    * self.state.text.hscale;
                                self.translate_text(tx, 0.0);
                            }
                            _ => {}
                        }
                    }
                }
            }
            "Do" => {
                if let Some(Operand::Name(name)) = operands.last() {
                    self.draw_xobject(name, depth);
                }
            }
            _ => {}
        }
    }

    fn translate_text(&mut self, tx: f32, ty: f32) {
        let matrix = &mut self.state.text.text_matrix;
        matrix.e += tx * matrix.a + ty * matrix.c;
        matrix.f += tx * matrix.b + ty * matrix.d;
    }

    fn show_text(&mut self, bytes: &[u8]) {
        if self.state.text.render_mode == 3 || self.state.text.render_mode == 7 {
            return;
        }
        let Some(font) = self.resources.fonts.get(&self.state.text.font_name) else {
            return;
        };
        let decoded = font.decode(bytes);
        if decoded.is_empty() {
            return;
        }
        let effective = self.state.text.text_matrix.then(self.state.ctm);
        let size = self.state.text.font_size * effective.scale();
        let color = self.state.fill;
        let text: String = decoded.iter().map(|(_, ch)| *ch).collect();
        let trimmed = text.trim_end();
        if !trimmed.is_empty() {
            let (x, y) = effective.apply(0.0, self.state.text.rise);
            self.items.push(PdfItem::Text(PdfText {
                x,
                y: self.height - y,
                size: size.abs(),
                color,
                font: font.face,
                text: trimmed.to_string(),
                rotation: effective.rotation(),
            }));
        }
        let mut advance = 0.0f32;
        for (code, _) in &decoded {
            let glyph = font.width(*code) / 1000.0 * self.state.text.font_size;
            advance += (glyph + self.state.text.char_spacing) * self.state.text.hscale;
            if *code == 32 {
                advance += self.state.text.word_spacing * self.state.text.hscale;
            }
        }
        self.translate_text(advance, 0.0);
    }

    fn clear_path(&mut self) {
        self.subpaths.clear();
        self.path_closed = false;
    }

    fn paint_path(&mut self, mode: PathPaint) {
        let fill = matches!(mode, PathPaint::Fill | PathPaint::Both).then_some(self.state.fill);
        let stroke = matches!(mode, PathPaint::Stroke | PathPaint::Both)
            .then_some(self.state.stroke);
        let line_width = self.state.line_width * self.state.ctm.scale();
        for subpath in self.subpaths.drain(..) {
            if subpath.points.len() < 2 {
                continue;
            }
            let points: Vec<DocPoint> = subpath
                .points
                .iter()
                .map(|(x, y)| {
                    let (x, y) = self.state.ctm.apply(*x, *y);
                    DocPoint::new(x, self.height - y)
                })
                .collect();
            self.items.push(PdfItem::Path(PdfPath {
                points,
                closed: subpath.closed || fill.is_some(),
                fill,
                stroke,
                stroke_width: line_width.max(0.3),
            }));
        }
        self.current_point = (0.0, 0.0);
        self.path_closed = false;
    }

    fn draw_xobject(&mut self, name: &str, depth: usize) {
        let Some(value) = self.resources.xobjects.get(name) else {
            return;
        };
        let Some(object) = self.document.resolve(value) else {
            return;
        };
        let subtype = object.get("Subtype").and_then(Value::as_name).unwrap_or_default();
        match subtype {
            "Image" => {
                let Some(reference) = self.document.resolve_ref(value) else {
                    return;
                };
                let Ok(data) = self.document.decode_stream(reference) else {
                    return;
                };
                let filter = object.get("Filter").and_then(|value| self.document.resolve(value));
                let is_jpeg = match filter {
                    Some(Value::Name(name)) => name == "DCTDecode",
                    Some(Value::Array(values)) => values.iter().any(|value| {
                        matches!(value, Value::Name(name) if name == "DCTDecode")
                    }),
                    _ => false,
                };
                let (data, format) = if is_jpeg {
                    (data, PdfImageFormat::Jpeg)
                } else {
                    let Some(image) = decode_raster_image(&object, &data) else {
                        return;
                    };
                    (image, PdfImageFormat::Png)
                };
                let mut min = DocPoint::new(f32::MAX, f32::MAX);
                let mut max = DocPoint::new(f32::MIN, f32::MIN);
                for (x, y) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
                    let (x, y) = self.state.ctm.apply(x, y);
                    let point = DocPoint::new(x, self.height - y);
                    min.x = min.x.min(point.x);
                    min.y = min.y.min(point.y);
                    max.x = max.x.max(point.x);
                    max.y = max.y.max(point.y);
                }
                let rect = DocRect::new(min.x, min.y, (max.x - min.x).max(0.5), (max.y - min.y).max(0.5));
                self.items.push(PdfItem::Image(PdfImageRect {
                    rect,
                    image: PdfImage {
                        data: Arc::new(data),
                        format,
                    },
                }));
            }
            "Form" => {
                let Some(reference) = self.document.resolve_ref(value) else {
                    return;
                };
                let Ok(data) = self.document.decode_stream(reference) else {
                    return;
                };
                let resources_value = object
                    .get("Resources")
                    .cloned()
                    .unwrap_or(Value::Dict(HashMap::new()));
                if let Ok(resources) = ResourceMap::build(self.document, &resources_value) {
                    let mut matrix = self.state.ctm;
                    if let Some(Value::Array(values)) = object.get("Matrix").and_then(|value| self.document.resolve(value)) {
                        if values.len() >= 6 {
                            let nums: Vec<f32> = values.iter().filter_map(|value| self.document.resolve(value)).filter_map(|value| value.as_f32()).collect();
                            if nums.len() >= 6 {
                                let m = Matrix { a: nums[0], b: nums[1], c: nums[2], d: nums[3], e: nums[4], f: nums[5] };
                                matrix = m.then(matrix);
                            }
                        }
                    }
                    let saved_state = self.state.clone();
                    let saved_resources = std::mem::replace(&mut self.resources, resources);
                    self.state.ctm = matrix;
                    self.run(&data, depth + 1);
                    self.resources = saved_resources;
                    self.state = saved_state;
                }
            }
            _ => {}
        }
    }
}

enum PathPaint {
    Fill,
    Stroke,
    Both,
}

enum Operand {
    Number(f32),
    String(Vec<u8>),
    Name(String),
    Array(Vec<Operand>),
    Dict,
    Operator(String),
}

fn numbers<const N: usize>(operands: &[Operand]) -> Option<[f32; N]> {
    let values: Vec<f32> = operands
        .iter()
        .filter_map(|operand| match operand {
            Operand::Number(value) => Some(*value),
            _ => None,
        })
        .collect();
    if values.len() < N {
        return None;
    }
    let mut result = [0.0f32; N];
    for (index, value) in values.iter().rev().take(N).rev().enumerate() {
        result[index] = *value;
    }
    Some(result)
}

fn first_number(operands: &[Operand]) -> Option<f32> {
    operands.iter().rev().find_map(|operand| match operand {
        Operand::Number(value) => Some(*value),
        _ => None,
    })
}

fn as_number(operand: &Operand) -> Option<f32> {
    match operand {
        Operand::Number(value) => Some(*value),
        _ => None,
    }
}

fn as_name(operand: &Operand) -> Option<String> {
    match operand {
        Operand::Name(name) => Some(name.clone()),
        _ => None,
    }
}

fn parse_operand(data: &[u8], pos: &mut usize) -> Option<Operand> {
    skip_content_ws(data, pos);
    let byte = *data.get(*pos)?;
    match byte {
        b'[' => {
            *pos += 1;
            let mut values = Vec::new();
            loop {
                skip_content_ws(data, pos);
                if *data.get(*pos)? == b']' {
                    *pos += 1;
                    break;
                }
                values.push(parse_operand(data, pos)?);
            }
            Some(Operand::Array(values))
        }
        b'<' if data.get(*pos + 1) == Some(&b'<') => {
            *pos += 2;
            let mut depth = 1usize;
            while depth > 0 {
                if data.get(*pos..*pos + 2) == Some(b"<<") {
                    depth += 1;
                    *pos += 2;
                } else if data.get(*pos..*pos + 2) == Some(b">>") {
                    depth -= 1;
                    *pos += 2;
                } else if *pos < data.len() {
                    *pos += 1;
                } else {
                    break;
                }
            }
            Some(Operand::Dict)
        }
        b'/' => {
            *pos += 1;
            let start = *pos;
            while let Some(&byte) = data.get(*pos) {
                if byte.is_ascii_whitespace() || matches!(byte, b'/' | b'[' | b']' | b'<' | b'>' | b'(' | b')') {
                    break;
                }
                *pos += 1;
            }
            Some(Operand::Name(String::from_utf8_lossy(data.get(start..*pos)?).into_owned()))
        }
        b'(' => {
            let mut parser = Parser { data, pos: *pos };
            let value = parser.parse_string()?;
            *pos = parser.pos;
            Some(Operand::String(value))
        }
        b'<' => {
            let mut parser = Parser { data, pos: *pos };
            let value = parser.parse_hex_string()?;
            *pos = parser.pos;
            Some(Operand::String(value))
        }
        b'+' | b'-' | b'.' | b'0'..=b'9' => {
            let mut parser = Parser { data, pos: *pos };
            let number = parser.parse_number()?;
            *pos = parser.pos;
            Some(Operand::Number(number.real.unwrap_or(0.0)))
        }
        _ => {
            let start = *pos;
            while let Some(&byte) = data.get(*pos) {
                if byte.is_ascii_whitespace() || matches!(byte, b'/' | b'[' | b']' | b'<' | b'>' | b'(' | b')') {
                    break;
                }
                *pos += 1;
            }
            if start == *pos {
                *pos += 1;
                return None;
            }
            Some(Operand::Operator(
                String::from_utf8_lossy(data.get(start..*pos)?).into_owned(),
            ))
        }
    }
}

fn skip_content_ws(data: &[u8], pos: &mut usize) {
    while let Some(&byte) = data.get(*pos) {
        match byte {
            b' ' | b'\t' | b'\r' | b'\n' | b'\x0c' | b'\0' => *pos += 1,
            b'%' => {
                while let Some(&byte) = data.get(*pos) {
                    *pos += 1;
                    if byte == b'\n' || byte == b'\r' {
                        break;
                    }
                }
            }
            _ => break,
        }
    }
}

fn cubic(start: (f32, f32), c1: (f32, f32), c2: (f32, f32), end: (f32, f32), t: f32) -> (f32, f32) {
    let mt = 1.0 - t;
    let x = mt * mt * mt * start.0
        + 3.0 * mt * mt * t * c1.0
        + 3.0 * mt * t * t * c2.0
        + t * t * t * end.0;
    let y = mt * mt * mt * start.1
        + 3.0 * mt * mt * t * c1.1
        + 3.0 * mt * t * t * c2.1
        + t * t * t * end.1;
    (x, y)
}

fn decode_raster_image(object: &Value, data: &[u8]) -> Option<Vec<u8>> {
    use image::ImageEncoder;
    let width = object.get("Width").and_then(Value::as_int).unwrap_or(0).max(0) as u32;
    let height = object.get("Height").and_then(Value::as_int).unwrap_or(0).max(0) as u32;
    if width == 0 || height == 0 || width.saturating_mul(height) > 40_000_000 {
        return None;
    }
    let colors = object
        .get("ColorSpace")
        .and_then(|value| match value {
            Value::Name(name) => Some(name.as_str()),
            _ => None,
        })
        .unwrap_or("DeviceRGB");
    let channels = if colors == "DeviceGray" { 1 } else { 3 };
    let expected = width as usize * height as usize * channels;
    if data.len() < expected {
        return None;
    }
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    for pixel in data.chunks(channels) {
        if channels == 1 {
            rgba.extend_from_slice(&[pixel[0], pixel[0], pixel[0], 255]);
        } else {
            rgba.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
        }
    }
    let mut png = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut png);
    encoder
        .write_image(&rgba, width, height, image::ExtendedColorType::Rgba8)
        .ok()?;
    Some(png)
}

// ---------------------------------------------------------------------------
// Incremental annotation save
// ---------------------------------------------------------------------------

pub(crate) fn append_annotations(
    original: &[u8],
    document: &PdfDocument,
    annotations: &[PdfAnnotation],
) -> IoResult<Vec<u8>> {
    if annotations.is_empty() {
        return Ok(original.to_vec());
    }
    if document.startxref == 0 || document.root.is_none() {
        return Err(IoError::Pdf("missing cross-reference data".to_string()));
    }
    let mut out = original.to_vec();
    if !out.ends_with(b"\n") {
        out.push(b'\n');
    }
    let mut next_object = document.max_object.saturating_add(1);
    let mut entries: HashMap<u32, usize> = HashMap::new();
    let mut page_updates: HashMap<usize, Vec<Value>> = HashMap::new();
    for annotation in annotations {
        let page_index = annotation.page();
        let Some(page) = document.pages.get(page_index) else {
            continue;
        };
        let Some(source) = page.source.as_ref() else {
            return Err(IoError::Pdf("page has no source object".to_string()));
        };
        let (rect, subtype, contents, color) = match annotation {
            PdfAnnotation::Highlight { rects, color, .. } => {
                let mut min = DocPoint::new(f32::MAX, f32::MAX);
                let mut max = DocPoint::new(f32::MIN, f32::MIN);
                for rect in rects {
                    min.x = min.x.min(rect.x);
                    min.y = min.y.min(rect.y);
                    max.x = max.x.max(rect.right());
                    max.y = max.y.max(rect.bottom());
                }
                (DocRect::new(min.x, min.y, (max.x - min.x).max(1.0), (max.y - min.y).max(1.0)), "Highlight", String::new(), *color)
            }
            PdfAnnotation::Ink { points, color, width, .. } => {
                let mut min = DocPoint::new(f32::MAX, f32::MAX);
                let mut max = DocPoint::new(f32::MIN, f32::MIN);
                for point in points {
                    min.x = min.x.min(point.x);
                    min.y = min.y.min(point.y);
                    max.x = max.x.max(point.x);
                    max.y = max.y.max(point.y);
                }
                let _ = width;
                (DocRect::new(min.x, min.y, (max.x - min.x).max(2.0), (max.y - min.y).max(2.0)), "Ink", String::new(), *color)
            }
            PdfAnnotation::Note { position, text, color, .. } => (
                DocRect::new(position.x, position.y, 22.0, 22.0),
                "Text",
                text.clone(),
                *color,
            ),
        };
        let appearance = build_annotation_appearance(annotation, rect, page.height);
        let appearance_id = next_object;
        next_object = next_object.saturating_add(1);
        entries.insert(appearance_id, out.len());
        let appearance_body = appearance_stream_object(&appearance, rect, page.height);
        out.extend_from_slice(format!("{appearance_id} 0 obj\n").as_bytes());
        out.extend_from_slice(&appearance_body);
        out.extend_from_slice(b"\nendobj\n");

        let annot_id = next_object;
        next_object = next_object.saturating_add(1);
        entries.insert(annot_id, out.len());
        let pdf_rect = [
            rect.x,
            page.height - rect.bottom(),
            rect.right(),
            page.height - rect.y,
        ];
        let mut body = format!(
            "<< /Type /Annot /Subtype /{subtype} /Rect [{:.3} {:.3} {:.3} {:.3}] /P {} {} R /C [{:.4} {:.4} {:.4}]",
            pdf_rect[0], pdf_rect[1], pdf_rect[2], pdf_rect[3],
            source.object.0, source.object.1,
            color.r as f32 / 255.0,
            color.g as f32 / 255.0,
            color.b as f32 / 255.0
        );
        if subtype == "Highlight" {
            if let PdfAnnotation::Highlight { rects, .. } = annotation {
                body.push_str(" /QuadPoints [");
                for rect in rects {
                    let top = page.height - rect.y;
                    let bottom = page.height - rect.bottom();
                    body.push_str(&format!(
                        "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} ",
                        rect.x, top, rect.right(), top, rect.x, bottom, rect.right(), bottom
                    ));
                }
                body.push(']');
                body.push_str(" /CA 0.35");
            }
        }
        if subtype == "Ink" {
            if let PdfAnnotation::Ink { points, .. } = annotation {
                body.push_str(" /InkList [");
                for point in points {
                    body.push_str(&format!("{:.3} {:.3} ", point.x, page.height - point.y));
                }
                body.push(']');
            }
        }
        if !contents.is_empty() {
            body.push_str(" /Contents (");
            body.push_str(&escape_pdf_string(&contents));
            body.push(')');
        }
        body.push_str(&format!(" /AP << /N {appearance_id} 0 R >> /F 4 >>"));
        out.extend_from_slice(format!("{annot_id} 0 obj\n{body}\nendobj\n").as_bytes());
        page_updates.entry(page_index).or_default().push(Value::Ref(annot_id, 0));
    }

    for (page_index, annots) in page_updates {
        let Some(page) = document.pages.get(page_index) else {
            continue;
        };
        let Some(source) = page.source.as_ref() else {
            continue;
        };
        let mut dict = source.dict.clone();
        if let Value::Dict(ref mut map) = dict {
            let mut combined = match map.get("Annots") {
                Some(Value::Array(existing)) => existing.clone(),
                _ => Vec::new(),
            };
            combined.extend(annots);
            map.insert("Annots".to_string(), Value::Array(combined));
        }
        let offset = out.len();
        entries.insert(source.object.0, offset);
        out.extend_from_slice(format!("{} {} obj\n", source.object.0, source.object.1).as_bytes());
        out.extend_from_slice(serialize_value(&dict).as_bytes());
        out.extend_from_slice(b"\nendobj\n");
    }

    let xref_offset = out.len();
    out.extend_from_slice(b"xref\n");
    let mut ids: Vec<u32> = entries.keys().copied().collect();
    ids.sort_unstable();
    let mut index = 0usize;
    while index < ids.len() {
        let start = ids[index];
        let mut end = start;
        while index + 1 < ids.len() && ids[index + 1] == end + 1 {
            index += 1;
            end = ids[index];
        }
        out.extend_from_slice(format!("{} {}\n", start, end - start + 1).as_bytes());
        for id in start..=end {
            let offset = entries.get(&id).copied().unwrap_or(0);
            out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        index += 1;
    }
    let (root_number, root_generation) = document.root.unwrap_or((1, 0));
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root {root_number} {root_generation} R /Prev {} >>\nstartxref\n{xref_offset}\n%%EOF\n",
            next_object.max(document.max_object + 1),
            document.startxref
        )
        .as_bytes(),
    );
    Ok(out)
}

struct Appearance {
    width: f32,
    height: f32,
    ops: Vec<writer::PdfOp>,
}

fn build_annotation_appearance(
    annotation: &PdfAnnotation,
    rect: DocRect,
    _page_height: f32,
) -> Appearance {
    use writer::PdfOp;
    let width = rect.width.max(1.0);
    let height = rect.height.max(1.0);
    let mut ops = Vec::new();
    match annotation {
        PdfAnnotation::Highlight { rects, color, .. } => {
            let light = DocColor::rgb(
                (color.r as f32 * 0.35 + 255.0 * 0.65) as u8,
                (color.g as f32 * 0.35 + 255.0 * 0.65) as u8,
                (color.b as f32 * 0.35 + 255.0 * 0.65) as u8,
            );
            for highlight in rects {
                ops.push(PdfOp::Rect {
                    rect: DocRect::new(highlight.x - rect.x, highlight.y - rect.y, highlight.width, highlight.height),
                    fill: Some(light),
                    stroke: None,
                    stroke_width: 0.0,
                });
            }
        }
        PdfAnnotation::Ink { points, color, width: ink_width, .. } => {
            for pair in points.windows(2) {
                if let [a, b] = pair {
                    ops.push(PdfOp::Line {
                        from: DocPoint::new(a.x - rect.x, a.y - rect.y),
                        to: DocPoint::new(b.x - rect.x, b.y - rect.y),
                        color: *color,
                        width: *ink_width,
                    });
                }
            }
        }
        PdfAnnotation::Note { color, .. } => {
            ops.push(PdfOp::Rect {
                rect: DocRect::new(0.0, 0.0, width, height),
                fill: Some(*color),
                stroke: Some(DocColor::BLACK),
                stroke_width: 1.0,
            });
        }
    }
    Appearance { width, height, ops }
}

fn appearance_stream_object(appearance: &Appearance, rect: DocRect, _page_height: f32) -> Vec<u8> {
    let content = render_appearance_ops(&writer::PdfPageContent {
        width: appearance.width,
        height: appearance.height,
        ops: appearance.ops.clone(),
    });
    let mut body = Vec::new();
    body.extend_from_slice(
        format!(
            "<< /Type /XObject /Subtype /Form /BBox [0 0 {:.3} {:.3}] /Length {} /Resources << >> >>\nstream\n",
            rect.width.max(1.0),
            rect.height.max(1.0),
            content.len()
        )
        .as_bytes(),
    );
    body.extend_from_slice(&content);
    body.extend_from_slice(b"\nendstream");
    body
}

fn render_appearance_ops(page: &writer::PdfPageContent) -> Vec<u8> {
    use std::io::Write;
    let mut out = Vec::new();
    for op in &page.ops {
        match op {
            writer::PdfOp::Rect { rect, fill, stroke, stroke_width } => {
                let _ = write!(
                    out,
                    "q {:.4} {:.4} {:.4} rg {:.3} {:.3} {:.3} {:.3} re f",
                    fill.unwrap_or(DocColor::WHITE).r as f32 / 255.0,
                    fill.unwrap_or(DocColor::WHITE).g as f32 / 255.0,
                    fill.unwrap_or(DocColor::WHITE).b as f32 / 255.0,
                    rect.x,
                    page.height - rect.bottom(),
                    rect.width,
                    rect.height
                );
                if let Some(stroke) = stroke {
                    let _ = write!(
                        out,
                        " {:.4} {:.4} {:.4} RG {:.2} w S",
                        stroke.r as f32 / 255.0,
                        stroke.g as f32 / 255.0,
                        stroke.b as f32 / 255.0,
                        stroke_width.max(0.1)
                    );
                }
                out.extend_from_slice(b" Q\n");
            }
            writer::PdfOp::Line { from, to, color, width } => {
                let _ = write!(
                    out,
                    "{:.4} {:.4} {:.4} RG {:.2} w {:.3} {:.3} m {:.3} {:.3} l S\n",
                    color.r as f32 / 255.0,
                    color.g as f32 / 255.0,
                    color.b as f32 / 255.0,
                    width.max(0.1),
                    from.x,
                    page.height - from.y,
                    to.x,
                    page.height - to.y
                );
            }
            _ => {}
        }
    }
    out
}

fn escape_pdf_string(text: &str) -> String {
    text.chars()
        .flat_map(|ch| match ch {
            '(' => "\\(".chars().collect::<Vec<_>>(),
            ')' => "\\)".chars().collect(),
            '\\' => "\\\\".chars().collect(),
            '\n' => "\\n".chars().collect(),
            '\r' => "\\r".chars().collect(),
            _ => vec![ch],
        })
        .collect()
}

pub(crate) fn serialize_value(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(value) => value.to_string(),
        Value::Int(value) => value.to_string(),
        Value::Real(value) => format!("{value:.4}"),
        Value::Name(name) => format!("/{}", name.replace(' ', "#20")),
        Value::String(bytes) => {
            let mut out = String::from("(");
            for &byte in bytes {
                match byte {
                    b'(' => out.push_str("\\("),
                    b')' => out.push_str("\\)"),
                    b'\\' => out.push_str("\\\\"),
                    b'\n' => out.push_str("\\n"),
                    b'\r' => out.push_str("\\r"),
                    0x20..=0x7E => out.push(byte as char),
                    _ => out.push_str(&format!("\\{:03o}", byte)),
                }
            }
            out.push(')');
            out
        }
        Value::Array(values) => {
            let inner = values.iter().map(serialize_value).collect::<Vec<_>>().join(" ");
            format!("[{inner}]")
        }
        Value::Dict(dict) => {
            let inner = dict
                .iter()
                .map(|(key, value)| format!("/{} {}", key.replace(' ', "#20"), serialize_value(value)))
                .collect::<Vec<_>>()
                .join(" ");
            format!("<< {inner} >>")
        }
        Value::Ref(number, generation) => format!("{number} {generation} R"),
    }
}
