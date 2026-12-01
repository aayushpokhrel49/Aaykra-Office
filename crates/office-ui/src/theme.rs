//! Global theme state. Every window shares one `Theme` instance, so switching
//! the theme repaints the entire application at once.

use gpui::{App, BorrowAppContext, Global, WindowAppearance};
use office_core::{Theme, ThemeMode};

#[derive(Clone)]
pub struct ActiveTheme {
    pub theme: Theme,
}

impl Global for ActiveTheme {}

pub fn set_theme(cx: &mut App, mode: ThemeMode) {
    let system_dark = cx.window_appearance() == WindowAppearance::Dark;
    let theme = Theme::new(mode, system_dark);
    if cx.has_global::<ActiveTheme>() {
        cx.update_global::<ActiveTheme, _>(|global, _| global.theme = theme);
    } else {
        cx.set_global(ActiveTheme { theme });
    }
    cx.refresh_windows();
}

pub fn active_theme(cx: &App) -> Theme {
    cx.try_global::<ActiveTheme>()
        .map(|global| global.theme)
        .unwrap_or_else(|| Theme::new(ThemeMode::Dark, true))
}
