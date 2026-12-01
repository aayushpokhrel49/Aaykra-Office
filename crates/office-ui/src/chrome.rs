//! Reusable chrome primitives shared by the workspace and every editor.

use gpui::{
    Div, ElementId, FontWeight, Hsla, IntoElement, SharedString, Stateful, div, prelude::*, px,
};
use office_core::{
    DocKind, RibbonButton, RibbonTab, StatusSpec, Theme, Toast, ToastKind,
    ZoomIn, ZoomOut, ZoomReset,
};

pub fn divider(theme: &Theme) -> Div {
    div()
        .w(px(1.0))
        .h_full()
        .flex_shrink_0()
        .bg(theme.border_subtle)
}

pub fn kbd(text: impl Into<SharedString>) -> Div {
    div()
        .px_1p5()
        .py(px(1.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(gpui::rgb(0x00000030))
        .text_size(px(10.0))
        .child(text.into())
}

pub fn badge(text: impl Into<SharedString>, color: Hsla, fill: Hsla) -> Div {
    div()
        .px_2()
        .py(px(2.0))
        .rounded_full()
        .bg(fill)
        .text_color(color)
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
}

pub fn ghost_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    let theme = *theme;
    div()
        .id(id)
        .h(px(30.0))
        .px_3()
        .flex()
        .items_center()
        .justify_center()
        .gap_1()
        .rounded(px(6.0))
        .text_size(px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.text_primary)
        .cursor_pointer()
        .hover(|style| style.bg(theme.bg_hover))
        .active(|style| style.bg(theme.bg_active))
        .child(label.into())
}

pub fn primary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: &Theme,
    accent: Hsla,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(30.0))
        .px_3()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .bg(accent)
        .text_color(theme.text_on_accent)
        .text_size(px(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .hover(|style| style.opacity(0.9))
        .child(label.into())
}

pub fn icon_button(
    id: impl Into<ElementId>,
    glyph: impl Into<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    let theme = *theme;
    div()
        .id(id)
        .size(px(28.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.0))
        .text_size(px(14.0))
        .text_color(theme.text_secondary)
        .cursor_pointer()
        .hover(|style| style.bg(theme.bg_hover).text_color(theme.text_primary))
        .child(glyph.into())
}

fn ribbon_button(button: &RibbonButton, theme: &Theme, accent: Hsla) -> Stateful<Div> {
    let action = button.action;
    let enabled = button.enabled;
    let toggled = button.toggled;
    let theme = *theme;
    let shortcut = button.shortcut.unwrap_or_default();
    div()
        .id(button.id)
        .h(px(46.0))
        .min_w(px(44.0))
        .px_1p5()
        .py_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(2.0))
        .rounded(px(5.0))
        .cursor_pointer()
        .when(toggled, |style| style.bg(theme.bg_selected))
        .when(!enabled, |style| style.opacity(0.38))
        .hover(|style| style.bg(theme.bg_hover))
        .on_click(move |_, window, cx| {
            if enabled {
                window.dispatch_action(action(), cx);
            }
        })
        .child(
            div()
                .text_size(px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if toggled { accent } else { theme.text_primary })
                .child(super::icon_glyph(button.icon.name())),
        )
        .child(
            div()
                .text_size(px(9.5))
                .text_color(theme.text_secondary)
                .whitespace_nowrap()
                .child(button.label),
        )
        .when(!shortcut.is_empty(), |style| {
            style.child(
                div()
                    .text_size(px(8.0))
                    .text_color(theme.text_muted)
                    .child(shortcut),
            )
        })
}

/// Render the groups of one active ribbon tab. Tabs themselves live in the
/// workspace so active-tab state stays with the window.
pub fn ribbon_groups(tab: &RibbonTab, theme: &Theme, accent: Hsla) -> Stateful<Div> {
    let mut row = div()
        .id("ribbon-groups")
        .flex()
        .items_center()
        .h_full()
        .px_2()
        .overflow_x_scroll();
    for group in &tab.groups {
        let mut column = div()
            .flex()
            .flex_col()
            .justify_between()
            .h_full()
            .px_2()
            .border_r_1()
            .border_color(theme.border_subtle);
        let mut tools = div().flex().items_start().gap(px(2.0)).pt_1();
        for button in &group.buttons {
            tools = tools.child(ribbon_button(button, theme, accent));
        }
        column = column.child(tools).child(
            div()
                .pb(px(2.0))
                .text_size(px(9.0))
                .text_color(theme.ribbon_group_label)
                .child(group.label),
        );
        row = row.child(column);
    }
    row
}

pub fn status_bar(spec: &StatusSpec, kind: DocKind, theme: &Theme) -> Stateful<Div> {
    let accent = kind.accent(theme);
    div()
        .id("status-bar")
        .h(px(26.0))
        .flex()
        .items_center()
        .gap_3()
        .px_3()
        .bg(theme.bg_ribbon)
        .border_t_1()
        .border_color(theme.border_subtle)
        .text_size(px(11.0))
        .text_color(theme.text_secondary)
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .size(px(6.0))
                        .rounded_full()
                        .bg(accent),
                )
                .child(spec.primary.clone()),
        )
        .when(!spec.secondary.is_empty(), |style| {
            style.child(div().text_color(theme.text_muted).child(spec.secondary.clone()))
        })
        .child(div().flex_1())
        .when(spec.show_zoom, |style| {
            style
                .child(
                    icon_button("status-zoom-out", "−", theme)
                        .on_click(|_, window, cx| window.dispatch_action(Box::new(ZoomOut), cx)),
                )
                .child(
                    div()
                        .min_w(px(40.0))
                        .text_center()
                        .child(format!("{}%", spec.zoom_percent)),
                )
                .child(
                    icon_button("status-zoom-in", "＋", theme)
                        .on_click(|_, window, cx| window.dispatch_action(Box::new(ZoomIn), cx)),
                )
                .child(
                    icon_button("status-zoom-reset", "⛶", theme).on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(ZoomReset), cx)
                    }),
                )
        })
}

pub fn toast_stack(toasts: &[Toast], theme: &Theme) -> Div {
    let mut column = div()
        .absolute()
        .right(px(18.0))
        .bottom(px(42.0))
        .flex()
        .flex_col()
        .gap_2()
        .w(px(320.0));
    for toast in toasts.iter().rev().take(4) {
        let (tone, glyph) = match toast.kind {
            ToastKind::Info => (theme.focus_ring, "i"),
            ToastKind::Success => (theme.success, "✓"),
            ToastKind::Warning => (theme.warning, "!"),
            ToastKind::Error => (theme.danger, "✕"),
        };
        column = column.child(
            div()
                .id(("toast", toast.id))
                .flex()
                .gap_2()
                .p_3()
                .rounded(px(8.0))
                .bg(theme.toast_bg)
                .border_1()
                .border_color(theme.border_strong)
                .text_color(theme.text_primary)
                .child(
                    div()
                        .mt(px(1.0))
                        .size(px(18.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(tone)
                        .text_color(theme.text_on_accent)
                        .text_size(px(11.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(glyph),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(toast.title.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(theme.text_secondary)
                                .child(toast.message.clone()),
                        ),
                ),
        );
    }
    column
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogTone {
    Neutral,
    Danger,
    Accent,
}

pub fn dialog_card(
    title: impl Into<SharedString>,
    subtitle: Option<&str>,
    theme: &Theme,
    body: impl IntoElement,
    footer: impl IntoElement,
) -> Div {
    let title = title.into();
    div()
        .flex()
        .flex_col()
        .w(px(460.0))
        .max_w(gpui::relative(0.92))
        .rounded(px(12.0))
        .bg(theme.bg_elevated)
        .border_1()
        .border_color(theme.border_strong)
        .shadow_lg()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .px_5()
                .pt_5()
                .pb_3()
                .child(
                    div()
                        .text_size(px(16.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_primary)
                        .child(title),
                )
                .when_some(subtitle, |style, subtitle| {
                    style.child(
                        div()
                            .text_size(px(11.5))
                            .text_color(theme.text_muted)
                            .child(subtitle.to_string()),
                    )
                }),
        )
        .child(div().px_5().pb_4().child(body))
        .child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap_2()
                .px_5()
                .py_3()
                .border_t_1()
                .border_color(theme.border_subtle)
                .child(footer),
        )
}

/// A small helper for command hints shown in the home launcher.
pub fn command_hint(keys: &str, label: &str, theme: &Theme) -> Div {
    let theme = *theme;
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
        .py_1()
        .child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_secondary)
                .child(label.to_string()),
        )
        .child(kbd(keys.to_string()))
}
