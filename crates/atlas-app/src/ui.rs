//! Small reusable view helpers (buttons, chips, avatars, tooltips, toasts, separators).

use gpui::{
    AnyView, App, Context, Div, ElementId, FontWeight, Hsla, Render, SharedString, Stateful,
    Window, div, prelude::*, px,
};

use crate::theme::Theme;

struct TooltipView {
    text: SharedString,
}

impl Render for TooltipView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *cx.global::<Theme>();
        div().pl(px(8.)).pt(px(12.)).child(
            div()
                .max_w(px(320.))
                .px(px(8.))
                .py(px(5.))
                .rounded(px(5.))
                .bg(t.panel_top)
                .border_1()
                .border_color(t.border)
                .shadow_md()
                .text_size(px(11.))
                .line_height(px(15.))
                .text_color(t.text)
                .child(self.text.clone()),
        )
    }
}

/// Standard styled tooltip for `.tooltip(...)`.
pub fn tooltip(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text: SharedString = text.into();
    move |_, cx| {
        let text = text.clone();
        cx.new(|_| TooltipView { text }).into()
    }
}

/// A bordered push button. Attach `.on_click(...)` on the result.
pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    t: &Theme,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    let hover_bg = t.panel_top;
    let active_bg = t.selected_row;
    let text = t.text;
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .px(px(10.))
        .h(px(26.))
        .rounded(px(5.))
        .border_1()
        .border_color(t.border)
        .bg(t.panel_raised)
        .text_color(t.text_normal)
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg).text_color(text))
        .active(move |style| style.bg(active_bg))
        .child(label)
}

/// A bordered toggle button that stays visibly active without hover glitches.
pub fn toggle_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    t: &Theme,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    let accent = t.accent;
    let hover_bg = t.panel_top;
    let active_bg = t.selected_row;
    let text = t.text;
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .px(px(10.))
        .h(px(26.))
        .rounded(px(5.))
        .border_1()
        .border_color(if active { t.accent } else { t.border })
        .bg(if active { t.accent } else { t.panel_raised })
        .text_color(if active {
            t.text_on_accent
        } else {
            t.text_normal
        })
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .cursor_pointer()
        .when(active, |d| {
            d.hover(move |style| style.bg(accent.opacity(0.88)))
                .active(move |style| style.bg(accent.opacity(0.76)))
        })
        .when(!active, |d| {
            d.hover(move |style| style.bg(hover_bg).text_color(text))
                .active(move |style| style.bg(active_bg))
        })
        .child(label)
}

/// Accent colored primary button.
pub fn primary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    t: &Theme,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    let accent = t.accent;
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .px(px(12.))
        .h(px(28.))
        .rounded(px(5.))
        .bg(t.accent)
        .text_color(t.text_on_accent)
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |style| style.bg(accent.opacity(0.88)))
        .active(move |style| style.bg(accent.opacity(0.76)))
        .child(label)
}

/// Flat toolbar style button without border.
pub fn ghost_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    t: &Theme,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    let hover_bg = t.toolbar_hover;
    let active_bg = t.selected_row;
    let text = t.text;
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .px(px(8.))
        .h(px(26.))
        .rounded(px(5.))
        .text_color(t.text_normal)
        .text_size(px(12.))
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg).text_color(text))
        .active(move |style| style.bg(active_bg))
        .child(label)
}

/// Subtle destructive flat button (Remove / Clear actions).
pub fn danger_ghost_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    t: &Theme,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    let danger = t.danger;
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .px(px(8.))
        .h(px(24.))
        .rounded(px(5.))
        .text_color(t.text_secondary)
        .text_size(px(11.))
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |style| style.bg(danger.opacity(0.18)).text_color(danger))
        .active(move |style| style.bg(danger.opacity(0.28)).text_color(danger))
        .child(label)
}

/// Small rounded label (branch / tag / state).
pub fn chip(label: impl Into<SharedString>, background: Hsla, foreground: Hsla) -> Div {
    let label: SharedString = label.into();
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(18.))
        .px(px(6.))
        .rounded(px(9.))
        .border_1()
        .border_color(foreground.opacity(0.22))
        .bg(background)
        .text_color(foreground)
        .text_size(px(11.))
        .whitespace_nowrap()
        .child(label)
}

/// Bounded chip that truncates cleanly when a branch/tag name is very long.
pub fn chip_truncated(
    label: impl Into<SharedString>,
    background: Hsla,
    foreground: Hsla,
    max_width: f32,
) -> Div {
    let label: SharedString = label.into();
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(18.))
        .max_w(px(max_width))
        .px(px(6.))
        .rounded(px(9.))
        .border_1()
        .border_color(foreground.opacity(0.22))
        .bg(background)
        .text_color(foreground)
        .text_size(px(11.))
        .overflow_hidden()
        .child(div().min_w(px(0.)).truncate().child(label))
}

/// Circle with initials, used where no remote avatar image is fetched.
pub fn avatar(initials: impl Into<SharedString>, color: Hsla, size: f32) -> Div {
    let initials: SharedString = initials.into();
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded(px(size / 2.))
        .bg(color)
        .text_color(gpui::white())
        .text_size(px(size * 0.42))
        .font_weight(FontWeight::MEDIUM)
        .child(initials)
}

pub fn separator_h(t: &Theme) -> Div {
    div().h(px(1.)).w_full().flex_none().bg(t.border)
}

#[allow(dead_code)]
pub fn separator_v(t: &Theme) -> Div {
    div().w(px(1.)).h_full().flex_none().bg(t.border)
}

/// Section heading used in panels.
pub fn heading(label: impl Into<SharedString>, t: &Theme) -> Div {
    let label: SharedString = label.into();
    div()
        .flex()
        .items_center()
        .h(px(28.))
        .px(px(10.))
        .flex_none()
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.text_secondary)
        .child(label)
}

/// Centered muted message, safely bounded and wrapped for long errors.
pub fn empty_state(message: impl Into<SharedString>, t: &Theme) -> Div {
    let message: SharedString = message.into();
    div()
        .flex()
        .flex_1()
        .items_center()
        .justify_center()
        .p(px(20.))
        .child(
            div()
                .max_w(px(440.))
                .text_center()
                .text_size(px(13.))
                .line_height(px(19.))
                .text_color(t.text_secondary)
                .child(message),
        )
}

/// Subtle floating feedback toast anchored at bottom-right.
pub fn toast(message: impl Into<SharedString>, accent: Hsla, t: &Theme) -> Div {
    let message: SharedString = message.into();
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .max_w(px(380.))
        .px(px(12.))
        .py(px(8.))
        .rounded(px(7.))
        .bg(t.panel_top)
        .border_1()
        .border_color(t.border)
        .shadow_lg()
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(t.text)
        .child(div().flex_none().size(px(7.)).rounded(px(4.)).bg(accent))
        .child(div().flex_1().min_w(px(0.)).child(message))
}

/// Deterministic color for an author (by name hash) so avatars are stable.
pub fn author_color(name: &str, t: &Theme) -> Hsla {
    let mut hash: u32 = 2166136261;
    for byte in name.bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(16777619);
    }
    t.lane((hash % 10) as usize)
}

/// Platform shortcut helper (`cmd-...` on macOS, `ctrl-...` elsewhere).
pub fn secondary(mac: &'static str, other: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        mac
    } else {
        other
    }
}
