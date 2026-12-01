//! Standard-14 PDF font metrics and encodings.

use office_core::DocColor;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PdfFontFace {
    #[default]
    Helvetica,
    HelveticaBold,
    HelveticaOblique,
    HelveticaBoldOblique,
    TimesRoman,
    TimesBold,
    TimesItalic,
    TimesBoldItalic,
    Courier,
    CourierBold,
    CourierOblique,
    CourierBoldOblique,
}

impl PdfFontFace {
    pub fn from_style(bold: bool, italic: bool, family: Option<&str>) -> Self {
        let family = family.unwrap_or_default().to_ascii_lowercase();
        let mono = family.contains("mono") || family.contains("courier") || family.contains("code");
        let serif = family.contains("serif") || family.contains("times") || family.contains("georgia");
        if mono {
            match (bold, italic) {
                (true, true) => Self::CourierBoldOblique,
                (true, false) => Self::CourierBold,
                (false, true) => Self::CourierOblique,
                (false, false) => Self::Courier,
            }
        } else if serif {
            match (bold, italic) {
                (true, true) => Self::TimesBoldItalic,
                (true, false) => Self::TimesBold,
                (false, true) => Self::TimesItalic,
                (false, false) => Self::TimesRoman,
            }
        } else {
            match (bold, italic) {
                (true, true) => Self::HelveticaBoldOblique,
                (true, false) => Self::HelveticaBold,
                (false, true) => Self::HelveticaOblique,
                (false, false) => Self::Helvetica,
            }
        }
    }

    pub fn base_name(self) -> &'static str {
        match self {
            Self::Helvetica => "Helvetica",
            Self::HelveticaBold => "Helvetica-Bold",
            Self::HelveticaOblique => "Helvetica-Oblique",
            Self::HelveticaBoldOblique => "Helvetica-BoldOblique",
            Self::TimesRoman => "Times-Roman",
            Self::TimesBold => "Times-Bold",
            Self::TimesItalic => "Times-Italic",
            Self::TimesBoldItalic => "Times-BoldItalic",
            Self::Courier => "Courier",
            Self::CourierBold => "Courier-Bold",
            Self::CourierOblique => "Courier-Oblique",
            Self::CourierBoldOblique => "Courier-BoldOblique",
        }
    }

    pub fn resource_name(self) -> &'static str {
        match self {
            Self::Helvetica => "F1",
            Self::HelveticaBold => "F2",
            Self::HelveticaOblique => "F3",
            Self::HelveticaBoldOblique => "F4",
            Self::TimesRoman => "F5",
            Self::TimesBold => "F6",
            Self::TimesItalic => "F7",
            Self::TimesBoldItalic => "F8",
            Self::Courier => "F9",
            Self::CourierBold => "F10",
            Self::CourierOblique => "F11",
            Self::CourierBoldOblique => "F12",
        }
    }

    pub fn all() -> [Self; 12] {
        [
            Self::Helvetica,
            Self::HelveticaBold,
            Self::HelveticaOblique,
            Self::HelveticaBoldOblique,
            Self::TimesRoman,
            Self::TimesBold,
            Self::TimesItalic,
            Self::TimesBoldItalic,
            Self::Courier,
            Self::CourierBold,
            Self::CourierOblique,
            Self::CourierBoldOblique,
        ]
    }

    pub fn measure(self, text: &str, size: f32) -> f32 {
        text.chars()
            .map(|ch| self.char_width(ch) * size / 1000.0)
            .sum()
    }

    fn char_width(self, ch: char) -> f32 {
        if matches!(
            self,
            Self::Courier
                | Self::CourierBold
                | Self::CourierOblique
                | Self::CourierBoldOblique
        ) {
            return 600.0;
        }
        let base = helvetica_width(ch);
        match self {
            Self::TimesRoman | Self::TimesBold | Self::TimesItalic | Self::TimesBoldItalic => {
                base * 0.92
            }
            _ => base,
        }
    }
}

fn helvetica_width(ch: char) -> f32 {
    match ch {
        ' ' => 278.0,
        '!' => 278.0,
        '"' => 355.0,
        '#' => 556.0,
        '$' => 556.0,
        '%' => 889.0,
        '&' => 667.0,
        '\'' => 191.0,
        '(' | ')' => 333.0,
        '*' => 389.0,
        '+' => 584.0,
        ',' => 278.0,
        '-' => 333.0,
        '.' => 278.0,
        '/' => 278.0,
        '0'..='9' => 556.0,
        ':' | ';' => 278.0,
        '<' | '=' | '>' => 584.0,
        '?' => 556.0,
        '@' => 1015.0,
        'A' => 667.0,
        'B' => 667.0,
        'C' => 722.0,
        'D' => 722.0,
        'E' => 667.0,
        'F' => 611.0,
        'G' => 778.0,
        'H' => 722.0,
        'I' => 278.0,
        'J' => 500.0,
        'K' => 667.0,
        'L' => 556.0,
        'M' => 833.0,
        'N' => 722.0,
        'O' => 778.0,
        'P' => 667.0,
        'Q' => 778.0,
        'R' => 722.0,
        'S' => 667.0,
        'T' => 611.0,
        'U' => 722.0,
        'V' => 667.0,
        'W' => 944.0,
        'X' => 667.0,
        'Y' => 667.0,
        'Z' => 611.0,
        '[' | ']' => 278.0,
        '\\' => 278.0,
        '^' => 469.0,
        '_' => 556.0,
        '`' => 333.0,
        'a' => 556.0,
        'b' => 556.0,
        'c' => 500.0,
        'd' => 556.0,
        'e' => 556.0,
        'f' => 278.0,
        'g' => 556.0,
        'h' => 556.0,
        'i' | 'j' => 222.0,
        'k' => 500.0,
        'l' => 222.0,
        'm' => 833.0,
        'n' => 556.0,
        'o' => 556.0,
        'p' => 556.0,
        'q' => 556.0,
        'r' => 333.0,
        's' => 500.0,
        't' => 278.0,
        'u' => 556.0,
        'v' => 500.0,
        'w' => 722.0,
        'x' => 500.0,
        'y' => 500.0,
        'z' => 500.0,
        '{' | '}' => 334.0,
        '|' => 260.0,
        '~' => 584.0,
        '•' => 350.0,
        '–' | '—' => 1000.0,
        '“' | '”' | '‘' | '’' => 333.0,
        '…' => 1000.0,
        _ => 556.0,
    }
}

pub fn measure_text(text: &str, size: f32, bold: bool, family: Option<&str>) -> f32 {
    PdfFontFace::from_style(bold, false, family).measure(text, size)
}

pub fn to_winansi(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for ch in text.chars() {
        let byte = match ch {
            '\n' | '\r' => b' ',
            '\t' => b' ',
            '€' => 0x80,
            '‚' => 0x82,
            'ƒ' => 0x83,
            '„' => 0x84,
            '…' => 0x85,
            '†' => 0x86,
            '‡' => 0x87,
            'ˆ' => 0x88,
            '‰' => 0x89,
            'Š' => 0x8A,
            '‹' => 0x8B,
            'Œ' => 0x8C,
            'Ž' => 0x8E,
            '‘' => 0x91,
            '’' => 0x92,
            '“' => 0x93,
            '”' => 0x94,
            '•' => 0x95,
            '–' => 0x96,
            '—' => 0x97,
            '˜' => 0x98,
            '™' => 0x99,
            'š' => 0x9A,
            '›' => 0x9B,
            'œ' => 0x9C,
            'ž' => 0x9E,
            'Ÿ' => 0x9F,
            ch if (ch as u32) <= 0xFF => ch as u32 as u8,
            _ => b'?',
        };
        out.push(byte);
    }
    out
}

pub fn winansi_char(byte: u8) -> char {
    match byte {
        0x80 => '€',
        0x82 => '‚',
        0x83 => 'ƒ',
        0x84 => '„',
        0x85 => '…',
        0x86 => '†',
        0x87 => '‡',
        0x88 => 'ˆ',
        0x89 => '‰',
        0x8A => 'Š',
        0x8B => '‹',
        0x8C => 'Œ',
        0x8E => 'Ž',
        0x91 => '‘',
        0x92 => '’',
        0x93 => '“',
        0x94 => '”',
        0x95 => '•',
        0x96 => '–',
        0x97 => '—',
        0x98 => '˜',
        0x99 => '™',
        0x9A => 'š',
        0x9B => '›',
        0x9C => 'œ',
        0x9E => 'ž',
        0x9F => 'Ÿ',
        0x00..=0x1F => ' ',
        _ => char::from_u32(byte as u32).unwrap_or('\u{FFFD}'),
    }
}

pub fn glyph_to_char(name: &str) -> Option<char> {
    let name = name.trim_start_matches('/');
    let mut chars = name.chars();
    if name.len() == 1 {
        return chars.next();
    }
    Some(match name {
        "space" => ' ',
        "exclam" => '!',
        "quotedbl" => '"',
        "numbersign" => '#',
        "dollar" => '$',
        "percent" => '%',
        "ampersand" => '&',
        "quotesingle" => '\'',
        "parenleft" => '(',
        "parenright" => ')',
        "asterisk" => '*',
        "plus" => '+',
        "comma" => ',',
        "hyphen" | "minus" => '-',
        "period" => '.',
        "slash" => '/',
        "zero" => '0',
        "one" => '1',
        "two" => '2',
        "three" => '3',
        "four" => '4',
        "five" => '5',
        "six" => '6',
        "seven" => '7',
        "eight" => '8',
        "nine" => '9',
        "colon" => ':',
        "semicolon" => ';',
        "less" => '<',
        "equal" => '=',
        "greater" => '>',
        "question" => '?',
        "at" => '@',
        "bracketleft" => '[',
        "backslash" => '\\',
        "bracketright" => ']',
        "asciicircum" => '^',
        "underscore" => '_',
        "grave" => '`',
        "braceleft" => '{',
        "bar" => '|',
        "braceright" => '}',
        "asciitilde" => '~',
        "bullet" => '•',
        "endash" => '–',
        "emdash" => '—',
        "quoteleft" => '‘',
        "quoteright" => '’',
        "quotedblleft" => '“',
        "quotedblright" => '”',
        "ellipsis" => '…',
        "fi" => 'ﬁ',
        "fl" => 'ﬂ',
        "germandbls" => 'ß',
        "AE" => 'Æ',
        "ae" => 'æ',
        "OE" => 'Œ',
        "oe" => 'œ',
        "Oslash" => 'Ø',
        "oslash" => 'ø',
        _ => return None,
    })
}

pub fn color_from_pdf(values: &[f32]) -> DocColor {
    let component = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    match values {
        [gray] => DocColor::rgb(component(*gray), component(*gray), component(*gray)),
        [c, m, y, k, ..] => {
            let r = (1.0 - c) * (1.0 - k);
            let g = (1.0 - m) * (1.0 - k);
            let b = (1.0 - y) * (1.0 - k);
            DocColor::rgb(component(r), component(g), component(b))
        }
        [r, g, b, ..] => DocColor::rgb(component(*r), component(*g), component(*b)),
        _ => DocColor::BLACK,
    }
}
