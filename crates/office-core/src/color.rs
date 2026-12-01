//! A UI-independent RGBA colour used by document models.
//!
//! Document data must be serializable without pulling GPUI into the file
//! formats, so this small value type is the canonical document colour and is
//! converted to GPUI's `Hsla` only at paint time.

#[cfg(feature = "gpui")]
use gpui::{Hsla, Rgba};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DocColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl DocColor {
    pub const TRANSPARENT: Self = Self {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    };
    pub const BLACK: Self = Self {
        r: 0,
        g: 0,
        b: 0,
        a: 255,
    };
    pub const WHITE: Self = Self {
        r: 255,
        g: 255,
        b: 255,
        a: 255,
    };

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// Parse `#RRGGBB`, `#RRGGBBAA`, or the same without the leading `#`.
    pub fn from_hex(hex: &str) -> Option<Self> {
        let hex = hex.trim().trim_start_matches('#');
        let parse = |range: std::ops::Range<usize>| -> Option<u8> {
            hex.get(range).and_then(|s| u8::from_str_radix(s, 16).ok())
        };
        match hex.len() {
            6 => Some(Self::rgb(parse(0..2)?, parse(2..4)?, parse(4..6)?)),
            8 => Some(Self::rgba(
                parse(0..2)?,
                parse(2..4)?,
                parse(4..6)?,
                parse(6..8)?,
            )),
            3 => {
                let r = u8::from_str_radix(hex.get(0..1)?, 16).ok()? * 17;
                let g = u8::from_str_radix(hex.get(1..2)?, 16).ok()? * 17;
                let b = u8::from_str_radix(hex.get(2..3)?, 16).ok()? * 17;
                Some(Self::rgb(r, g, b))
            }
            _ => None,
        }
    }

    pub fn to_hex(self) -> String {
        if self.a == 255 {
            format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
        } else {
            format!("#{:02X}{:02X}{:02X}{:02X}", self.r, self.g, self.b, self.a)
        }
    }

    pub fn with_alpha(self, alpha: u8) -> Self {
        Self { a: alpha, ..self }
    }

    #[cfg(feature = "gpui")]
    pub fn to_hsla(self) -> Hsla {
        Hsla::from(Rgba {
            r: self.r as f32 / 255.0,
            g: self.g as f32 / 255.0,
            b: self.b as f32 / 255.0,
            a: self.a as f32 / 255.0,
        })
    }

    /// Relative luminance, useful for choosing readable foreground colours.
    pub fn luminance(self) -> f32 {
        let channel = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.039_28 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(self.r) + 0.7152 * channel(self.g) + 0.0722 * channel(self.b)
    }

    pub fn readable_text(self) -> Self {
        if self.luminance() > 0.5 {
            Self::BLACK
        } else {
            Self::WHITE
        }
    }
}

#[cfg(feature = "gpui")]
impl From<Hsla> for DocColor {
    fn from(value: Hsla) -> Self {
        let rgba = Rgba::from(value);
        Self {
            r: (rgba.r.clamp(0.0, 1.0) * 255.0).round() as u8,
            g: (rgba.g.clamp(0.0, 1.0) * 255.0).round() as u8,
            b: (rgba.b.clamp(0.0, 1.0) * 255.0).round() as u8,
            a: (rgba.a.clamp(0.0, 1.0) * 255.0).round() as u8,
        }
    }
}
