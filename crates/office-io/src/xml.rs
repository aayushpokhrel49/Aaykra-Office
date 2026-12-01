//! Small XML helpers shared by the OOXML readers and writers.

use quick_xml::events::{BytesEnd, BytesStart, BytesText};

pub fn escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn escape_attr(text: &str) -> String {
    escape_text(text)
}

pub fn text_of(event: &BytesText<'_>) -> String {
    event
        .unescape()
        .map(|value| value.into_owned())
        .unwrap_or_else(|_| String::from_utf8_lossy(event.as_ref()).into_owned())
}

pub fn local_name(start: &BytesStart<'_>) -> String {
    String::from_utf8_lossy(start.local_name().as_ref()).into_owned()
}

pub fn local_name_end(end: &BytesEnd<'_>) -> String {
    String::from_utf8_lossy(end.local_name().as_ref()).into_owned()
}

pub fn attr(start: &BytesStart<'_>, name: &str) -> Option<String> {
    let mut attributes = start.attributes();
    attributes.with_checks(false);
    for attribute in attributes {
        let Ok(attribute) = attribute else {
            continue;
        };
        if attribute.key.local_name().as_ref() == name.as_bytes() {
            return attribute
                .unescape_value()
                .map(|value| value.into_owned())
                .ok();
        }
    }
    None
}

#[allow(dead_code)]
pub fn attr_raw(start: &BytesStart<'_>, name: &str) -> Option<String> {
    let mut attributes = start.attributes();
    attributes.with_checks(false);
    for attribute in attributes {
        let Ok(attribute) = attribute else {
            continue;
        };
        if attribute.key.local_name().as_ref() == name.as_bytes() {
            return Some(String::from_utf8_lossy(attribute.value.as_ref()).into_owned());
        }
    }
    None
}

/// Read an attribute by its fully qualified name, for example `r:id`.
pub fn attr_qname(start: &BytesStart<'_>, qname: &str) -> Option<String> {
    let mut attributes = start.attributes();
    attributes.with_checks(false);
    for attribute in attributes {
        let Ok(attribute) = attribute else {
            continue;
        };
        if attribute.key.as_ref() == qname.as_bytes() {
            return attribute
                .unescape_value()
                .map(|value| value.into_owned())
                .ok();
        }
    }
    None
}

pub fn bool_attr(start: &BytesStart<'_>, name: &str) -> bool {
    match attr(start, name) {
        Some(value) => !matches!(value.as_str(), "0" | "false" | "off"),
        None => true,
    }
}

pub fn twips_to_points(value: f32) -> f32 {
    value / 20.0
}

pub fn points_to_twips(value: f32) -> f32 {
    value * 20.0
}

pub fn emu_to_points(value: f32) -> f32 {
    value / 12_700.0
}

pub fn points_to_emu(value: f32) -> f32 {
    value * 12_700.0
}

pub fn half_points_to_points(value: f32) -> f32 {
    value / 2.0
}

#[allow(dead_code)]
pub fn points_to_half_points(value: f32) -> f32 {
    value * 2.0
}

#[allow(dead_code)]
pub fn px_to_points(value: f32) -> f32 {
    value * 0.75
}

#[allow(dead_code)]
pub fn points_to_px(value: f32) -> f32 {
    value / 0.75
}

/// Parse an `#RRGGBB` colour used by DrawingML and WordprocessingML.
pub fn parse_hex_color(value: &str) -> Option<office_core::DocColor> {
    office_core::DocColor::from_hex(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_markup() {
        assert_eq!(escape_text("a < b & c"), "a &lt; b &amp; c");
    }
}
