//! Reusable modern rounded GPUI view helpers (buttons, chips, real user avatars,
//! tooltips, toasts, separators).

use std::sync::Arc;

use gpui::{
    AnyView, App, Context, Div, ElementId, FontWeight, Hsla, Image, ObjectFit, Render,
    SharedString, Stateful, Window, div, img, linear_color_stop, linear_gradient, prelude::*, px,
};

use crate::theme::Theme;

struct TooltipView {
    text: SharedString,
}

impl Render for TooltipView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *cx.global::<Theme>();
        // Tooltips are separate views: they don't inherit the root's interface font.
        div()
            .pl(px(8.))
            .pt(px(12.))
            .font_family(crate::theme::ui_font())
            .child(
                div()
                    .max_w(px(340.))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(8.))
                    .bg(t.panel_top)
                    .border_1()
                    .border_color(t.border)
                    .shadow_lg()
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

/// A modern rounded bordered push button. Attach `.on_click(...)` on the result.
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
        .px(px(11.))
        .h(px(28.))
        .rounded(px(6.))
        .border_1()
        .border_color(t.border)
        .bg(t.panel_raised)
        .shadow_xs()
        .text_color(t.text_normal)
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg).text_color(text))
        .active(move |style| style.bg(active_bg))
        .child(label)
}

/// A bordered toggle button with smooth gradient fill when active.
pub fn toggle_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    t: &Theme,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    let accent = t.accent;
    let accent_end = t.accent_end;
    let hover_bg = t.panel_top;
    let active_bg = t.selected_row;
    let text = t.text;
    let mut el = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .px(px(11.))
        .h(px(28.))
        .rounded(px(6.))
        .border_1()
        .border_color(if active {
            gpui::white().opacity(0.22)
        } else {
            t.border
        })
        .text_color(if active {
            t.text_on_accent
        } else {
            t.text_normal
        })
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .cursor_pointer();
    el = if active {
        el.bg(linear_gradient(
            180.,
            linear_color_stop(accent, 0.),
            linear_color_stop(accent_end, 1.),
        ))
        .shadow_xs()
        .hover(move |style| style.bg(accent.opacity(0.92)))
        .active(move |style| style.bg(accent_end))
    } else {
        el.bg(t.panel_raised)
            .hover(move |style| style.bg(hover_bg).text_color(text))
            .active(move |style| style.bg(active_bg))
    };
    el.child(label)
}

/// Accent gradient primary button.
pub fn primary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    t: &Theme,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    let accent = t.accent;
    let accent_end = t.accent_end;
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .px(px(14.))
        .h(px(30.))
        .rounded(px(6.))
        .border_1()
        .border_color(gpui::white().opacity(0.20))
        .bg(linear_gradient(
            180.,
            linear_color_stop(accent, 0.),
            linear_color_stop(accent_end, 1.),
        ))
        .shadow_sm()
        .text_color(t.text_on_accent)
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |style| style.bg(accent))
        .active(move |style| style.bg(accent_end))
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
        .px(px(9.))
        .h(px(28.))
        .rounded(px(6.))
        .text_color(t.text_normal)
        .text_size(px(12.))
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |style| style.bg(hover_bg).text_color(text))
        .active(move |style| style.bg(active_bg))
        .child(label)
}

/// Subtle destructive flat button (Remove / Sign out actions).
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
        .px(px(9.))
        .h(px(26.))
        .rounded(px(6.))
        .text_color(t.text_secondary)
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(move |style| style.bg(danger.opacity(0.16)).text_color(danger))
        .active(move |style| style.bg(danger.opacity(0.28)).text_color(danger))
        .child(label)
}

/// Small pill label (branch / tag / state).
pub fn chip(label: impl Into<SharedString>, background: Hsla, foreground: Hsla) -> Div {
    let label: SharedString = label.into();
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(20.))
        .px(px(6.))
        .rounded(px(5.))
        .border_1()
        .border_color(foreground.opacity(0.22))
        .bg(background)
        .text_color(foreground)
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(label)
}

/// Bounded pill chip that truncates cleanly when a branch/tag name is very long.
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
        .h(px(20.))
        .max_w(px(max_width))
        .px(px(6.))
        .rounded(px(5.))
        .border_1()
        .border_color(foreground.opacity(0.22))
        .bg(background)
        .text_color(foreground)
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .overflow_hidden()
        .child(div().min_w(px(0.)).truncate().child(label))
}

/// Real circular user avatar photo when loaded, gracefully falling back to colored initials.
pub fn user_avatar(
    image: Option<Arc<Image>>,
    initials: impl Into<SharedString>,
    color: Hsla,
    size: f32,
    t: &Theme,
) -> Div {
    if let Some(image) = image {
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(size))
            .rounded_full()
            .border_1()
            .border_color(t.border)
            .overflow_hidden()
            .bg(t.panel_top)
            .child(
                img(image)
                    .size(px(size))
                    .rounded_full()
                    .object_fit(ObjectFit::Cover),
            )
    } else {
        avatar(initials, color, size)
    }
}

/// Circle with initials, used as immediate placeholder before remote avatar finishes loading.
pub fn avatar(initials: impl Into<SharedString>, color: Hsla, size: f32) -> Div {
    let initials: SharedString = initials.into();
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded_full()
        .border_1()
        .border_color(gpui::white().opacity(0.18))
        .bg(color)
        .text_color(gpui::white())
        .text_size(px((size * 0.42).max(8.5)))
        .font_weight(FontWeight::SEMIBOLD)
        .child(initials)
}

pub fn separator_h(t: &Theme) -> Div {
    div().h(px(1.)).w_full().flex_none().bg(t.border_subtle)
}

#[allow(dead_code)]
pub fn separator_v(t: &Theme) -> Div {
    div().w(px(1.)).h_full().flex_none().bg(t.border_subtle)
}

/// Section heading used in panels.
pub fn heading(label: impl Into<SharedString>, t: &Theme) -> Div {
    let label: SharedString = label.into();
    div()
        .flex()
        .items_center()
        .h(px(32.))
        .px(px(12.))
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
        .p(px(24.))
        .child(
            div()
                .max_w(px(440.))
                .text_center()
                .text_size(px(13.))
                .line_height(px(20.))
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
        .gap(px(9.))
        .max_w(px(380.))
        .px(px(14.))
        .py(px(10.))
        .rounded(px(8.))
        .bg(t.panel_top)
        .border_1()
        .border_color(t.border)
        .shadow_lg()
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(t.text)
        .child(div().flex_none().size(px(8.)).rounded_full().bg(accent))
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

/// Miniature native keyboard shortcut keycap pill (`⌘P`, `Esc`, `↵`).
pub fn kbd(label: impl Into<SharedString>, t: &Theme) -> Div {
    let label: SharedString = label.into();
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .px(px(5.))
        .h(px(18.))
        .rounded(px(5.))
        .bg(t.panel_bg)
        .border_1()
        .border_color(t.border)
        .text_size(px(10.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(t.text_secondary)
        .whitespace_nowrap()
        .child(label)
}

/// Platform shortcut helper (`cmd-...` on macOS, `ctrl-...` elsewhere).
pub fn secondary(mac: &'static str, other: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        mac
    } else {
        other
    }
}
