//! Semantic design tokens. Widgets never hardcode colours; they read these
//! tokens so light/dark switching is instantaneous and consistent.

use gpui::{Hsla, Rgba, rgba};

use crate::editor::DocKind;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeMode {
    Light,
    Dark,
    #[default]
    System,
}

impl ThemeMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Dark => "Dark",
            Self::System => "System",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::System,
            Self::System => Self::Light,
        }
    }

    pub fn is_dark(self, system_dark: bool) -> bool {
        match self {
            Self::Light => false,
            Self::Dark => true,
            Self::System => system_dark,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub mode: ThemeMode,
    pub is_dark: bool,

    pub bg_app: Hsla,
    pub bg_ribbon: Hsla,
    pub bg_surface: Hsla,
    pub bg_elevated: Hsla,
    pub bg_canvas_backdrop: Hsla,
    pub bg_hover: Hsla,
    pub bg_active: Hsla,
    pub bg_selected: Hsla,
    pub bg_overlay: Hsla,

    pub text_primary: Hsla,
    pub text_secondary: Hsla,
    pub text_muted: Hsla,
    pub text_on_accent: Hsla,

    pub border_subtle: Hsla,
    pub border_strong: Hsla,
    pub focus_ring: Hsla,

    pub accent_writer: Hsla,
    pub accent_calc: Hsla,
    pub accent_slides: Hsla,
    pub accent_pdf: Hsla,
    pub accent_neutral: Hsla,

    pub selection_fill: Hsla,
    pub danger: Hsla,
    pub success: Hsla,
    pub warning: Hsla,

    pub shadow: Hsla,
    pub page_shadow: Hsla,
    pub grid_line: Hsla,
    pub grid_header: Hsla,
    pub scrollbar: Hsla,
    pub scrollbar_hover: Hsla,
    pub ribbon_group_label: Hsla,
    pub toast_bg: Hsla,
    pub tooltip_bg: Hsla,
    pub ruler: Hsla,
}

fn color(hex: u32) -> Hsla {
    Hsla::from(Rgba::from(rgba(hex)))
}

impl Theme {
    pub fn new(mode: ThemeMode, system_dark: bool) -> Self {
        if mode.is_dark(system_dark) {
            Self::dark(mode)
        } else {
            Self::light(mode)
        }
    }

    pub fn dark(mode: ThemeMode) -> Self {
        Self {
            mode,
            is_dark: true,
            bg_app: color(0x101216FF),
            bg_ribbon: color(0x181B21FF),
            bg_surface: color(0x1D2128FF),
            bg_elevated: color(0x242A33FF),
            bg_canvas_backdrop: color(0x0B0D10FF),
            bg_hover: color(0x262D37FF),
            bg_active: color(0x2F3845FF),
            bg_selected: color(0x233752FF),
            bg_overlay: color(0x000000A6),
            text_primary: color(0xE9EDF2FF),
            text_secondary: color(0xA6B0BEFF),
            text_muted: color(0x6F7A89FF),
            text_on_accent: color(0xFFFFFFFF),
            border_subtle: color(0x2A313BFF),
            border_strong: color(0x3A4452FF),
            focus_ring: color(0x5B9BFFFF),
            accent_writer: color(0x4C8DFFFF),
            accent_calc: color(0x38D39FFF),
            accent_slides: color(0xFF9254FF),
            accent_pdf: color(0xFF5F6DFF),
            accent_neutral: color(0x9AA7B8FF),
            selection_fill: color(0x4C8DFF33),
            danger: color(0xFF6B6BFF),
            success: color(0x3DDC97FF),
            warning: color(0xFFC857FF),
            shadow: color(0x00000066),
            page_shadow: color(0x00000080),
            grid_line: color(0x2B323CFF),
            grid_header: color(0x20252DFF),
            scrollbar: color(0x3A4452FF),
            scrollbar_hover: color(0x4A5666FF),
            ribbon_group_label: color(0x7E8A99FF),
            toast_bg: color(0x232A33FF),
            tooltip_bg: color(0x303844FF),
            ruler: color(0x3A4452FF),
        }
    }

    pub fn light(mode: ThemeMode) -> Self {
        Self {
            mode,
            is_dark: false,
            bg_app: color(0xF2F4F7FF),
            bg_ribbon: color(0xFFFFFFFF),
            bg_surface: color(0xFFFFFFFF),
            bg_elevated: color(0xFFFFFFFF),
            bg_canvas_backdrop: color(0xE6EAF0FF),
            bg_hover: color(0xF0F3F7FF),
            bg_active: color(0xE4EAF2FF),
            bg_selected: color(0xE3EEFFFF),
            bg_overlay: color(0x0B122033),
            text_primary: color(0x1A1F26FF),
            text_secondary: color(0x586372FF),
            text_muted: color(0x8B95A3FF),
            text_on_accent: color(0xFFFFFFFF),
            border_subtle: color(0xE1E6ECFF),
            border_strong: color(0xC9D1DBFF),
            focus_ring: color(0x2F6BFFFF),
            accent_writer: color(0x2B579AFF),
            accent_calc: color(0x217346FF),
            accent_slides: color(0xD24726FF),
            accent_pdf: color(0xB30B00FF),
            accent_neutral: color(0x5A6472FF),
            selection_fill: color(0x2F6BFF26),
            danger: color(0xD92D20FF),
            success: color(0x087443FF),
            warning: color(0xB54708FF),
            shadow: color(0x0000001A),
            page_shadow: color(0x00000026),
            grid_line: color(0xDDE3EAFF),
            grid_header: color(0xF4F6F9FF),
            scrollbar: color(0xC3CBD5FF),
            scrollbar_hover: color(0xA9B4C1FF),
            ribbon_group_label: color(0x7C8796FF),
            toast_bg: color(0xFFFFFFFF),
            tooltip_bg: color(0x1F2937FF),
            ruler: color(0xC9D1DBFF),
        }
    }

    pub fn accent(&self, kind: DocKind) -> Hsla {
        kind.accent(self)
    }

    pub fn soft_accent(&self, kind: DocKind) -> Hsla {
        let mut accent = self.accent(kind);
        accent.a = if self.is_dark { 0.18 } else { 0.12 };
        accent
    }

    pub fn muted_alpha(&self, alpha: f32) -> Hsla {
        let mut color = self.text_muted;
        color.a = alpha;
        color
    }

    pub fn border_alpha(&self, alpha: f32) -> Hsla {
        let mut color = self.border_subtle;
        color.a = alpha;
        color
    }

    /// The neutral document paper colour. PDF pages use their own background,
    /// but Writer pages and slide cards read this.
    pub fn paper(&self) -> Hsla {
        if self.is_dark {
            color(0xF3F0EAFF)
        } else {
            color(0xFFFFFFFF)
        }
    }

    pub fn paper_text(&self) -> Hsla {
        color(0x1D232BFF)
    }

    pub fn grid_header_text(&self) -> Hsla {
        self.text_secondary
    }

    pub fn toast_border(&self, kind: crate::ToastKind) -> Hsla {
        match kind {
            crate::ToastKind::Info => self.focus_ring,
            crate::ToastKind::Success => self.success,
            crate::ToastKind::Warning => self.warning,
            crate::ToastKind::Error => self.danger,
        }
    }
}
