//! Rendering of one repository tab: header, refs panel, graph / files / reviews / issues,
//! detail panel, diff viewer and quick file finder.

use std::ops::Range;
use std::time::Duration;

use atlas_core::diff::LineKind;
use atlas_core::graph::GraphRow;
use atlas_core::highlight::Span;
use atlas_core::model::*;
use atlas_core::util;
use gpui::{
    Animation, AnimationExt, AnyElement, App, ClickEvent, ClipboardItem, Context, FontStyle,
    FontWeight, HighlightStyle, Hsla, IntoElement, KeyDownEvent, ListHorizontalSizingBehavior,
    MouseButton, ParentElement, PathBuilder, Pixels, Point, Render, StatefulInteractiveElement,
    Styled, StyledText, Window, canvas, div, ease_out_quint, fill, point, prelude::*, px, size,
    transparent_black, uniform_list,
};

use crate::avatar_cache;
use crate::file_icons;
use crate::repo::{
    Detail, DiffCell, DiffRow, FINDER_RESULTS, FlatRow, Loadable, MainTab, RefKind, RepoView,
};
use crate::scrollbar;
use crate::settings_global::{SettingsGlobal, update_settings};
use crate::theme::{Theme, hex_to_hsla, mono_font};
use crate::ui;

const ROW_H: f32 = 30.0;
const LANE_W: f32 = 14.0;
const MAX_LANES_SHOWN: usize = 14;

enum RefRow {
    Header(&'static str, usize),
    Branch(usize),
    Tag(usize),
}

fn kind_color(kind: ChangeKind, t: &Theme) -> Hsla {
    match kind {
        ChangeKind::Added => t.success,
        ChangeKind::Deleted => t.danger,
        ChangeKind::Renamed | ChangeKind::Copied => t.accent,
        ChangeKind::Modified | ChangeKind::TypeChanged => t.warning,
    }
}

/// Below this window width the repository header drops button labels and secondary info, and
/// the side panels get narrower, so every control stays reachable at the 900px minimum size.
const NARROW_WINDOW: f32 = 1200.;

fn is_narrow(window: &Window) -> bool {
    window.viewport_size().width < px(NARROW_WINDOW)
}

/// `1234` → `1.2k`, `54321` → `54.3k`, `1200000` → `1.2M` (GitHub-style counters).
fn compact_count(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        // Tier bounds leave no value that would round up to "1000.0k" / "1000.0M".
        1_000..=999_949 => format!("{:.1}k", n as f64 / 1_000.).replace(".0k", "k"),
        999_950..=999_949_999 => format!("{:.1}M", n as f64 / 1_000_000.).replace(".0M", "M"),
        _ => format!("{:.1}B", n as f64 / 1_000_000_000.).replace(".0B", "B"),
    }
}

fn state_color(state: ItemState, t: &Theme) -> Hsla {
    match state {
        ItemState::Open => t.success,
        ItemState::Closed => t.danger,
        ItemState::Merged => t.merged,
    }
}

fn styled_line(spans: &[Span]) -> StyledText {
    let mut text = String::new();
    let mut highlights = Vec::new();
    for span in spans {
        let start = text.len();
        text.push_str(&span.text);
        if span.color.is_some() || span.bold || span.italic {
            highlights.push((
                start..text.len(),
                HighlightStyle {
                    color: span.color.map(hex_to_hsla),
                    font_weight: span.bold.then_some(FontWeight::BOLD),
                    font_style: span.italic.then_some(FontStyle::Italic),
                    ..Default::default()
                },
            ));
        }
    }
    if text.is_empty() {
        text.push(' ');
    }
    StyledText::new(text).with_highlights(highlights)
}

/// Renders a diff line with Zed-style layered syntax highlighting AND intra-line word-diff
/// background shading (strictly sorted, non-overlapping byte ranges).
fn styled_diff_line(
    text: &str,
    spans: &[Span],
    mark: Option<Range<usize>>,
    mark_bg: Hsla,
) -> StyledText {
    if spans.is_empty() {
        let shown = if text.is_empty() { " " } else { text };
        return match mark {
            Some(range) if range.start < range.end && range.end <= text.len() => {
                StyledText::new(shown.to_string()).with_highlights([(
                    range,
                    HighlightStyle {
                        background_color: Some(mark_bg),
                        ..Default::default()
                    },
                )])
            }
            _ => StyledText::new(shown.to_string()),
        };
    }

    let mut joined = String::new();
    let mut span_ranges: Vec<(Range<usize>, HighlightStyle)> = Vec::with_capacity(spans.len());
    for span in spans {
        let start = joined.len();
        joined.push_str(&span.text);
        let end = joined.len();
        if start < end {
            span_ranges.push((
                start..end,
                HighlightStyle {
                    color: span.color.map(hex_to_hsla),
                    font_weight: span.bold.then_some(FontWeight::BOLD),
                    font_style: span.italic.then_some(FontStyle::Italic),
                    ..Default::default()
                },
            ));
        }
    }
    if joined.is_empty() {
        return StyledText::new(" ".to_string());
    }

    let valid_mark = mark.filter(|r| {
        r.start < r.end
            && r.end <= joined.len()
            && joined.is_char_boundary(r.start)
            && joined.is_char_boundary(r.end)
    });

    let mut highlights: Vec<(Range<usize>, HighlightStyle)> =
        Vec::with_capacity(span_ranges.len() + 2);
    for (range, style) in span_ranges {
        match &valid_mark {
            Some(m) if range.start < m.end && m.start < range.end => {
                // Split span into up to three non-overlapping slices around the inline diff mark.
                if range.start < m.start {
                    highlights.push((range.start..m.start, style));
                }
                let mid_start = range.start.max(m.start);
                let mid_end = range.end.min(m.end);
                let mut marked = style;
                marked.background_color = Some(mark_bg);
                highlights.push((mid_start..mid_end, marked));
                if m.end < range.end {
                    highlights.push((m.end..range.end, style));
                }
            }
            _ => {
                if style.color.is_some()
                    || style.font_weight.is_some()
                    || style.font_style.is_some()
                {
                    highlights.push((range, style));
                }
            }
        }
    }

    StyledText::new(joined).with_highlights(highlights)
}

fn stroke(window: &mut Window, from: Point<Pixels>, to: Point<Pixels>, color: Hsla) {
    let mut builder = PathBuilder::stroke(px(2.0));
    builder.move_to(from);
    builder.line_to(to);
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

/// Paints the lane segments and the node of one graph row.
fn graph_cell(row: GraphRow, t: Theme, lanes: bool, width: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _cx| {
            let x_of = |column: usize| {
                let column = column.min(MAX_LANES_SHOWN);
                bounds.left() + px(4.0 + LANE_W * column as f32 + LANE_W / 2.0)
            };
            let top = bounds.top();
            let bottom = bounds.bottom();
            let mid = top + bounds.size.height / 2.0;
            let column = if lanes { row.column } else { 0 };
            if lanes {
                for seg in &row.top {
                    stroke(
                        window,
                        point(x_of(seg.from), top),
                        point(x_of(seg.to), mid),
                        t.lane(seg.color),
                    );
                }
                for seg in &row.bottom {
                    stroke(
                        window,
                        point(x_of(seg.from), mid),
                        point(x_of(seg.to), bottom),
                        t.lane(seg.color),
                    );
                }
            }
            let color = t.lane(row.color);
            let node = gpui::Bounds::centered_at(point(x_of(column), mid), size(px(10.), px(10.)));
            if row.is_merge && lanes {
                window.paint_quad(
                    fill(node, t.app_bg)
                        .corner_radii(px(5.))
                        .border_widths(px(2.))
                        .border_color(color),
                );
            } else {
                window.paint_quad(fill(node, color).corner_radii(px(5.)));
            }
        },
    )
    .w(px(width))
    .h(px(ROW_H))
    .flex_none()
}

impl RepoView {
    fn ref_rows(&self, cx: &App) -> Vec<RefRow> {
        let needle = self.ref_filter_input.read(cx).text().trim().to_lowercase();
        let matches = |name: &str| needle.is_empty() || name.to_lowercase().contains(&needle);
        let branches: Vec<usize> = (0..self.branches.len())
            .filter(|i| matches(&self.branches[*i].name))
            .collect();
        let tags: Vec<usize> = (0..self.tags.len())
            .filter(|i| matches(&self.tags[*i].name))
            .collect();
        let mut rows = Vec::with_capacity(branches.len() + tags.len() + 2);
        rows.push(RefRow::Header("BRANCHES", branches.len()));
        rows.extend(branches.into_iter().map(RefRow::Branch));
        rows.push(RefRow::Header("TAGS", tags.len()));
        rows.extend(tags.into_iter().map(RefRow::Tag));
        rows
    }

    /// Detail panel content for a pull request / issue that is not in the loaded list (deep link
    /// to an old item, or a filter that excludes it): say why, offer the browser.
    fn missing_item(&self, pull: bool, number: u64, t: &Theme, cx: &Context<Self>) -> AnyElement {
        let (loading, noun, url) = if pull {
            (
                self.pulls.loading,
                if self.is_gitlab() {
                    "Merge request"
                } else {
                    "Pull request"
                },
                self.repo.pull_url(number),
            )
        } else {
            (self.issues.loading, "Issue", self.repo.issue_url(number))
        };
        let message = if loading {
            format!("Loading #{number}…")
        } else {
            format!(
                "#{number} is not in the loaded list. It may be older than the pages loaded so far, \
                 or hidden by the current filter."
            )
        };
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .px(px(14.))
            .child(
                div()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(t.text_secondary)
                    .child(message),
            )
            .when(!loading, |d| {
                d.child(div().flex().child(self.open_in_browser_button(
                    if pull {
                        "missing-pull-browser"
                    } else {
                        "missing-issue-browser"
                    },
                    "Open in browser",
                    if pull {
                        "Open this item in the browser"
                    } else {
                        "Open this issue in the browser"
                    },
                    url,
                    t,
                    cx,
                )))
            })
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(t.text_disabled)
                    .child(format!("{noun} #{number}")),
            )
            .into_any_element()
    }

    fn open_in_browser_button(
        &self,
        id: &'static str,
        label: &'static str,
        tooltip_text: &'static str,
        url: String,
        t: &Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        ui::ghost_button(id, label, t)
            .tooltip(ui::tooltip(tooltip_text))
            .on_click(cx.listener(move |_this, _: &ClickEvent, _window, cx| {
                cx.open_url(&url);
            }))
            .into_any_element()
    }

    // ---- header ----------------------------------------------------------------------------

    fn render_header(&self, t: &Theme, window: &Window, cx: &Context<Self>) -> AnyElement {
        let compact = is_narrow(window);
        let info = self.info.ready();
        let (stars, forks) = info.map(|i| (i.stars, i.forks)).unwrap_or((0, 0));
        let rate = self.provider.rate_limit();
        let favorite = cx
            .global::<SettingsGlobal>()
            .0
            .is_favorite(&self.repo.web_url());
        let url = self.repo.web_url();
        let fav_url = url.clone();
        let current_ref = self.current_ref.clone();
        let detail_open = self.right_panel_open;
        let detail_accent_soft = t.accent_soft;
        let detail_text_accent = t.text_accent;
        div()
            .flex()
            .flex_none()
            .w_full()
            .min_w(px(0.))
            .items_center()
            .gap(px(6.))
            .h(px(46.))
            .px(px(12.))
            .rounded(px(10.))
            .bg(t.toolbar_bg)
            .border_1()
            .border_color(t.border)
            .shadow_xs()
            .overflow_hidden()
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text)
                    .flex_none()
                    .max_w(px(195.))
                    .truncate()
                    .child(self.title()),
            )
            .when(info.map(|i| i.is_private).unwrap_or(false), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(4.))
                        .px(px(6.))
                        .h(px(18.))
                        .rounded(px(5.))
                        .bg(t.accent_soft)
                        .text_size(px(10.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text_accent)
                        .child(file_icons::ui_icon("lock_outlined", 10., t.text_accent))
                        .child("private"),
                )
            })
            .when(info.map(|i| i.archived).unwrap_or(false), |d| {
                d.child(ui::chip("archived", t.panel_top, t.text_secondary))
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(t.text_secondary)
                    .child(info.map(|i| i.description.clone()).unwrap_or_default()),
            )
            .child(
                div()
                    .id("hdr-ref")
                    .flex_none()
                    .tooltip(ui::tooltip(format!("Active ref: {current_ref}")))
                    .child(ui::chip_truncated(
                        format!("ref: {current_ref}"),
                        t.accent_soft,
                        t.text_accent,
                        126.,
                    )),
            )
            .when(info.is_some(), |d| {
                d.child(
                    div()
                        .id("hdr-stats")
                        .tooltip(ui::tooltip(format!("{stars} stars · {forks} forks")))
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(8.))
                        .whitespace_nowrap()
                        .text_size(px(11.))
                        .text_color(t.text_secondary)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(3.))
                                .child(file_icons::ui_icon("star_filled", 11., t.warning))
                                .child(compact_count(stars)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(3.))
                                .child(file_icons::ui_icon("git_branch", 11., t.text_secondary))
                                .child(compact_count(forks)),
                        ),
                )
            })
            // In compact mode the rate limit only shows when it matters (running out).
            .when_some(rate.filter(|r| !compact || r.remaining < 10), |d, r| {
                let low = r.remaining < 10;
                d.child(
                    div()
                        .id("hdr-rate")
                        .flex_none()
                        .whitespace_nowrap()
                        .text_size(px(11.))
                        .text_color(if low { t.warning } else { t.text_disabled })
                        .tooltip(ui::tooltip(format!(
                            "API rate limit: {} of {} requests remaining",
                            r.remaining, r.limit
                        )))
                        .child(format!("API {}/{}", r.remaining, r.limit)),
                )
            })
            .child(
                ui::ghost_button("hdr-fav", "", t)
                    .w(px(28.))
                    .px(px(0.))
                    .child(file_icons::ui_icon(
                        if favorite { "star_filled" } else { "star" },
                        13.,
                        if favorite {
                            t.warning
                        } else {
                            t.text_secondary
                        },
                    ))
                    .tooltip(ui::tooltip(if favorite {
                        "Remove from favorites"
                    } else {
                        "Add to favorites"
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        let key = fav_url.clone();
                        let was_fav = cx.global::<SettingsGlobal>().0.is_favorite(&key);
                        update_settings(cx, |s| s.toggle_favorite(&key));
                        this.show_toast(
                            if was_fav {
                                "Removed from favorites"
                            } else {
                                "Added to favorites"
                            },
                            false,
                            cx,
                        );
                    })),
            )
            .child(
                ui::ghost_button("hdr-find", "", t)
                    .gap(px(5.))
                    .tooltip(ui::tooltip(format!(
                        "Quick file finder ({})",
                        crate::theme::shortcut("P")
                    )))
                    .child(file_icons::ui_icon(
                        "magnifying_glass",
                        12.,
                        t.text_secondary,
                    ))
                    .when(compact, |d| d.w(px(28.)).px(px(0.)).gap(px(0.)))
                    .when(!compact, |d| d.child("Find"))
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.open_finder(window, cx)
                        }),
                    ),
            )
            .child(
                ui::ghost_button("hdr-refresh", "", t)
                    .gap(px(5.))
                    .tooltip(ui::tooltip(format!(
                        "Refresh repository ({})",
                        crate::theme::shortcut("R")
                    )))
                    .child(file_icons::ui_icon("rotate_cw", 12., t.text_secondary))
                    .when(compact, |d| d.w(px(28.)).px(px(0.)).gap(px(0.)))
                    .when(!compact, |d| d.child("Refresh"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.refresh(cx);
                        this.show_toast("Refreshing repository…", false, cx);
                    })),
            )
            .child(
                ui::ghost_button("hdr-browser", "", t)
                    .gap(px(4.))
                    .tooltip(ui::tooltip("Open repository in browser"))
                    .when(compact, |d| d.w(px(28.)).px(px(0.)).gap(px(0.)))
                    .when(!compact, |d| d.child("Browser"))
                    .child(file_icons::ui_icon("arrow_up_right", 11., t.text_secondary))
                    .on_click(cx.listener(move |_this, _: &ClickEvent, _window, cx| {
                        cx.open_url(&url);
                    })),
            )
            .child(
                ui::ghost_button("hdr-detail", "Details", t)
                    .when(detail_open, |d| {
                        d.bg(detail_accent_soft).text_color(detail_text_accent)
                    })
                    .tooltip(ui::tooltip(if detail_open {
                        "Hide details panel"
                    } else {
                        "Show details panel"
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.right_panel_open = !this.right_panel_open;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    // ---- left panel --------------------------------------------------------------------------

    fn render_left(&self, t: &Theme, window: &Window, cx: &Context<Self>) -> AnyElement {
        let count = self.ref_rows(cx).len();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(if is_narrow(window) { 212. } else { 248. }))
            .h_full()
            .rounded(px(10.))
            .overflow_hidden()
            .bg(t.sidebar_bg)
            .border_1()
            .border_color(t.border)
            .shadow_xs()
            .child(ui::heading("REFERENCES", t))
            .child(
                div()
                    .w_full()
                    .px(px(10.))
                    .pb(px(8.))
                    .overflow_hidden()
                    .child(self.ref_filter_input.clone()),
            )
            .child(match &self.branches_state {
                Loadable::Failed(message) => ui::empty_state(message.clone(), t).into_any_element(),
                _ => scrollbar::frame(
                    uniform_list("refs", count, cx.processor(Self::render_ref_rows))
                        .track_scroll(&self.ref_scroll)
                        .w_full()
                        .flex_1()
                        .min_h(px(0.)),
                    scrollbar::vertical("refs-scrollbar", &self.ref_scroll, t),
                )
                .into_any_element(),
            })
            .into_any_element()
    }

    fn render_ref_rows(
        &mut self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = *cx.global::<Theme>();
        let rows = self.ref_rows(cx);
        let gitlab = self.is_gitlab();
        range
            .filter_map(|ix| {
                let row = rows.get(ix)?;
                Some(match row {
                    RefRow::Header(label, count) => div()
                        .id(("ref-header", ix))
                        .flex()
                        .items_center()
                        .w_full()
                        .h(px(28.))
                        .px(px(12.))
                        .when(ix > 0, |d| d.border_t_1().border_color(t.border_subtle))
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text_secondary)
                        .child(format!("{label} ({count})"))
                        .into_any_element(),
                    RefRow::Branch(bi) => {
                        let branch = &self.branches[*bi];
                        let name = branch.name.clone();
                        let shown = self.graph_refs.contains(&branch.name);
                        let current = self.current_ref == branch.name;
                        let (toggle_name, solo_name) = (name.clone(), name.clone());
                        let checked = shown || gitlab;
                        div()
                            .id(("ref-branch", ix))
                            .relative()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .w_full()
                            .h(px(28.))
                            .px(px(10.))
                            .overflow_hidden()
                            .cursor_pointer()
                            .tooltip(ui::tooltip(branch.name.clone()))
                            .when(current, |d| {
                                d.bg(t.selected_row).child(
                                    div()
                                        .absolute()
                                        .top(px(4.))
                                        .bottom(px(4.))
                                        .left(px(2.))
                                        .w(px(3.))
                                        .rounded_full()
                                        .bg(t.accent),
                                )
                            })
                            .when(!current, |d| d.hover(move |s| s.bg(t.hover_row)))
                            .active(move |s| s.bg(t.selected_row))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                this.set_ref(&name, cx);
                            }))
                            .child(
                                div()
                                    .id(("ref-toggle", ix))
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .justify_center()
                                    .size(px(15.))
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(if gitlab {
                                        t.text_disabled
                                    } else if checked {
                                        t.accent
                                    } else {
                                        t.border
                                    })
                                    .when(checked, |d| d.bg(t.accent))
                                    .text_size(px(9.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(t.text_on_accent)
                                    .tooltip(ui::tooltip(if gitlab {
                                        "All branches shown on GitLab"
                                    } else if shown {
                                        "Hide branch from graph"
                                    } else {
                                        "Show branch in graph"
                                    }))
                                    .when(checked, |d| {
                                        d.child(file_icons::ui_icon("check", 10., t.text_on_accent))
                                    })
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, _window, cx| {
                                            cx.stop_propagation();
                                            this.toggle_graph_ref(&toggle_name, cx);
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .truncate()
                                    .text_size(px(12.))
                                    .font_weight(if current {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if current { t.text } else { t.text_normal })
                                    .child(branch.name.clone()),
                            )
                            .when(branch.is_default, |d| {
                                d.child(ui::chip("default", t.accent_soft, t.text_accent))
                            })
                            .when(branch.protected, |d| {
                                d.child(
                                    div()
                                        .id(("ref-lock", ix))
                                        .flex()
                                        .flex_none()
                                        .items_center()
                                        .justify_center()
                                        .size(px(18.))
                                        .rounded(px(5.))
                                        .bg(t.panel_top)
                                        .tooltip(ui::tooltip("Protected branch"))
                                        .child(file_icons::ui_icon(
                                            "lock_outlined",
                                            10.,
                                            t.text_secondary,
                                        )),
                                )
                            })
                            .when(!gitlab, |d| {
                                d.child(
                                    div()
                                        .id(("ref-solo", ix))
                                        .flex()
                                        .flex_none()
                                        .items_center()
                                        .justify_center()
                                        .h(px(18.))
                                        .px(px(6.))
                                        .rounded(px(5.))
                                        .border_1()
                                        .border_color(t.border)
                                        .bg(t.panel_raised)
                                        .text_size(px(10.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(t.text_secondary)
                                        .cursor_pointer()
                                        .tooltip(ui::tooltip("Show only this branch in graph"))
                                        .hover(move |s| {
                                            s.bg(t.panel_top)
                                                .text_color(t.text)
                                                .border_color(t.accent)
                                        })
                                        .active(move |s| s.bg(t.selected_row))
                                        .child("solo")
                                        .on_click(cx.listener(
                                            move |this, _: &ClickEvent, _window, cx| {
                                                cx.stop_propagation();
                                                this.solo_graph_ref(&solo_name, cx);
                                            },
                                        )),
                                )
                            })
                            .into_any_element()
                    }
                    RefRow::Tag(ti) => {
                        let tag = &self.tags[*ti];
                        let (name, sha) = (tag.name.clone(), tag.sha.clone());
                        let current = self.current_ref == tag.name;
                        div()
                            .id(("ref-tag", ix))
                            .relative()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .w_full()
                            .h(px(28.))
                            .px(px(10.))
                            .overflow_hidden()
                            .cursor_pointer()
                            .tooltip(ui::tooltip(tag.name.clone()))
                            .when(current, |d| {
                                d.bg(t.selected_row).child(
                                    div()
                                        .absolute()
                                        .top(px(4.))
                                        .bottom(px(4.))
                                        .left(px(2.))
                                        .w(px(3.))
                                        .rounded_full()
                                        .bg(t.accent),
                                )
                            })
                            .when(!current, |d| d.hover(move |s| s.bg(t.hover_row)))
                            .active(move |s| s.bg(t.selected_row))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                this.set_ref(&name, cx);
                                this.tab = MainTab::Graph;
                                this.select_commit(&sha, cx);
                            }))
                            .child(file_icons::ui_icon("tag", 12., t.warning))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .truncate()
                                    .text_size(px(12.))
                                    .font_weight(if current {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if current { t.text } else { t.text_normal })
                                    .child(tag.name.clone()),
                            )
                            .into_any_element()
                    }
                })
            })
            .collect()
    }

    // ---- center ------------------------------------------------------------------------------

    fn tab_button(&self, tab: MainTab, label: String, t: &Theme, cx: &Context<Self>) -> AnyElement {
        let active = self.tab == tab;
        let id: &'static str = match tab {
            MainTab::Graph => "tab-graph",
            MainTab::Files => "tab-files",
            MainTab::Pulls => "tab-pulls",
            MainTab::Issues => "tab-issues",
        };
        let hover = t.toolbar_hover;
        let selected = t.selected_row;
        let text = t.text;
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(px(26.))
            .px(px(12.))
            .rounded(px(7.))
            .text_size(px(12.))
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .whitespace_nowrap()
            .cursor_pointer()
            .border_1()
            .border_color(if active {
                t.border
            } else {
                transparent_black()
            })
            .bg(if active {
                t.panel_raised
            } else {
                transparent_black()
            })
            .when(active, |d| d.shadow_xs())
            .text_color(if active { t.text } else { t.text_secondary })
            .when(!active, |d| d.hover(move |s| s.bg(hover).text_color(text)))
            .active(move |s| s.bg(selected))
            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| this.set_tab(tab, cx)))
            .child(label)
            .into_any_element()
    }

    fn render_center(&self, t: &Theme, window: &Window, cx: &Context<Self>) -> AnyElement {
        let review = self.repo.kind.review_noun().to_string();
        let tabs = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(px(38.))
            .px(px(8.))
            .bg(t.toolbar_bg)
            .border_b_1()
            .border_color(t.border_subtle)
            .overflow_hidden()
            .child(
                ui::ghost_button("toggle-left", "", t)
                    .mr(px(4.))
                    .size(px(26.))
                    .px(px(0.))
                    .child(file_icons::render_svg(
                        if self.left_panel_open {
                            "chevron_left"
                        } else {
                            "chevron_right"
                        },
                        px(13.),
                        t.text_secondary,
                    ))
                    .tooltip(ui::tooltip(if self.left_panel_open {
                        "Hide references panel"
                    } else {
                        "Show references panel"
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.left_panel_open = !this.left_panel_open;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .p(px(2.))
                    .rounded(px(8.))
                    .bg(t.panel_bg)
                    .border_1()
                    .border_color(t.border_subtle)
                    .child(self.tab_button(MainTab::Graph, "Graph".to_string(), t, cx))
                    .child(self.tab_button(MainTab::Files, "Files".to_string(), t, cx))
                    .child(self.tab_button(MainTab::Pulls, review, t, cx))
                    .child(self.tab_button(MainTab::Issues, "Issues".to_string(), t, cx)),
            );
        let content = if self.diff.is_some() {
            self.render_diff(t, cx)
        } else {
            match self.tab {
                MainTab::Graph => self.render_graph(t, window, cx),
                MainTab::Files => self.render_files(t, window, cx),
                MainTab::Pulls => self.render_pulls(t, cx),
                MainTab::Issues => self.render_issues(t, cx),
            }
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .rounded(px(10.))
            .bg(t.app_bg)
            .border_1()
            .border_color(t.border)
            .shadow_xs()
            .overflow_hidden()
            .child(tabs)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .w_full()
                    .min_w(px(0.))
                    .min_h(px(0.))
                    .overflow_hidden()
                    .child(content),
            )
            .into_any_element()
    }

    // ---- graph ---------------------------------------------------------------------------------

    fn render_graph(&self, t: &Theme, _window: &Window, cx: &Context<Self>) -> AnyElement {
        let loaded = self.commits.len();
        let shown = self.visible.len();
        let status = if self.is_filtering() {
            format!("{shown} of {loaded} commits match")
        } else {
            format!("{loaded} commits")
        };
        let error = self.logs.values().find_map(|l| l.error.clone());
        let toolbar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .h(px(40.))
            .px(px(10.))
            .border_b_1()
            .border_color(t.border_subtle)
            .overflow_hidden()
            .child(
                div()
                    .flex_1()
                    .min_w(px(140.))
                    .max_w(px(320.))
                    .overflow_hidden()
                    .child(self.filter_input.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(11.))
                    .text_color(t.text_secondary)
                    .child(if self.is_gitlab() {
                        format!("{status} · all branches")
                    } else {
                        format!("{status} · {} ref(s)", self.graph_refs.len())
                    }),
            )
            .when(self.commits_loading(), |d| {
                d.child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .text_size(px(11.))
                        .text_color(t.text_accent)
                        .child("loading…"),
                )
            })
            .when(self.can_load_more_commits(), |d| {
                d.child(
                    ui::button("graph-more", "Load older", t)
                        .tooltip(ui::tooltip("Load older commits"))
                        .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                            this.load_more_commits(cx)
                        })),
                )
            });
        let body = if let Some(message) = error.filter(|_| self.commits.is_empty()) {
            ui::empty_state(message, t).into_any_element()
        } else if self.commits.is_empty() && self.commits_loading() {
            ui::empty_state("Loading commits…", t).into_any_element()
        } else if self.visible.is_empty() {
            ui::empty_state("No commits match the filter.", t).into_any_element()
        } else {
            scrollbar::frame(
                uniform_list(
                    "commits",
                    self.visible.len(),
                    cx.processor(Self::render_commit_rows),
                )
                .track_scroll(&self.graph_scroll)
                .w_full()
                .flex_1()
                .min_h(px(0.)),
                scrollbar::vertical("commits-scrollbar", &self.graph_scroll, t),
            )
            .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .overflow_hidden()
            .child(toolbar)
            .child(body)
            .into_any_element()
    }

    fn render_commit_rows(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = *cx.global::<Theme>();
        let now = util::now_epoch();
        let lanes = !self.is_filtering();
        let width = if lanes {
            self.graph.max_width.min(MAX_LANES_SHOWN + 1) as f32 * LANE_W + 8.0
        } else {
            26.0
        };
        let is_github = !self.is_gitlab();
        // Narrow windows: the summary is the column that matters, so drop the author name (the
        // avatar stays) and show fewer ref chips rather than squeezing the message to nothing.
        let narrow = is_narrow(window);
        let max_chips = if narrow { 2 } else { 3 };
        range
            .filter_map(|ix| {
                let commit_index = *self.visible.get(ix)?;
                let commit = self.commits.get(commit_index)?;
                let row = self.graph.rows.get(commit_index)?.clone();
                let selected = self.selected_commit.as_deref() == Some(commit.sha.as_str());
                let sha = commit.sha.clone();
                let labels = self.ref_labels.get(&commit.sha);
                let author = commit.author.display().to_string();
                let author_color = ui::author_color(&author, &t);
                let initials = commit.author.initials();
                let avatar_url = avatar_cache::person_avatar_url(&commit.author, is_github);
                let avatar_img = avatar_cache::get_or_fetch(avatar_url.as_deref(), cx);
                let mut chips: Vec<AnyElement> = Vec::new();
                if let Some(labels) = labels {
                    for label in labels.iter().take(max_chips) {
                        let (bg, fg) = match label.kind {
                            RefKind::Branch if label.is_default => (t.accent, t.text_on_accent),
                            RefKind::Branch => (t.lane_soft(row.color), t.text),
                            RefKind::Tag => (t.panel_top, t.warning),
                        };
                        chips.push(
                            ui::chip_truncated(label.name.clone(), bg, fg, 120.).into_any_element(),
                        );
                    }
                    if labels.len() > max_chips {
                        chips.push(
                            ui::chip(
                                format!("+{}", labels.len() - max_chips),
                                t.panel_top,
                                t.text_secondary,
                            )
                            .into_any_element(),
                        );
                    }
                }
                Some(
                    div()
                        .id(("commit", ix))
                        .relative()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .h(px(ROW_H))
                        .w_full()
                        .pr(px(12.))
                        .overflow_hidden()
                        .cursor_pointer()
                        .when(selected, |d| {
                            d.bg(t.selected_row).child(
                                div()
                                    .absolute()
                                    .top(px(4.))
                                    .bottom(px(4.))
                                    .left(px(2.))
                                    .w(px(3.))
                                    .rounded_full()
                                    .bg(t.accent),
                            )
                        })
                        .when(!selected, |d| d.hover(move |s| s.bg(t.hover_row)))
                        .active(move |s| s.bg(t.selected_row))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            this.select_commit(&sha, cx);
                        }))
                        .child(graph_cell(row, t, lanes, width))
                        .when(!chips.is_empty(), |d| {
                            d.child(div().flex().flex_none().gap(px(4.)).children(chips))
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(12.))
                                .text_color(t.text)
                                .child(commit.summary().to_string()),
                        )
                        .child(ui::user_avatar(avatar_img, initials, author_color, 20., &t))
                        .when(!narrow, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .w(px(116.))
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(t.text_secondary)
                                    .child(author),
                            )
                        })
                        .child(
                            div()
                                .flex_none()
                                .w(px(64.))
                                .text_right()
                                .text_size(px(11.))
                                .text_color(t.text_secondary)
                                .child(util::relative_time(now, commit.time)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .w(px(56.))
                                .text_right()
                                .font_family(mono_font())
                                .text_size(px(11.))
                                .text_color(t.text_secondary)
                                .child(commit.short_sha().to_string()),
                        )
                        .into_any_element(),
                )
            })
            .collect()
    }

    // ---- files ---------------------------------------------------------------------------------

    fn render_files(&self, t: &Theme, window: &Window, cx: &Context<Self>) -> AnyElement {
        let tree = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(if is_narrow(window) { 200. } else { 240. }))
            .h_full()
            .overflow_hidden()
            .border_r_1()
            .border_color(t.border)
            .bg(t.panel_bg)
            .child(match self.files.dirs.get("") {
                None | Some(Loadable::Loading) | Some(Loadable::Idle) => {
                    ui::empty_state("Loading files…", t).into_any_element()
                }
                Some(Loadable::Failed(message)) => {
                    ui::empty_state(message.clone(), t).into_any_element()
                }
                Some(Loadable::Ready(_)) => scrollbar::frame(
                    uniform_list(
                        "tree",
                        self.files.flat.len(),
                        cx.processor(Self::render_tree_rows),
                    )
                    .track_scroll(&self.files.tree_scroll)
                    .w_full()
                    .flex_1()
                    .min_h(px(0.)),
                    scrollbar::vertical("tree-scrollbar", &self.files.tree_scroll, t),
                )
                .into_any_element(),
            });
        div()
            .flex()
            .flex_1()
            .min_h(px(0.))
            .overflow_hidden()
            .child(tree)
            .child(self.render_file_view(t, cx))
            .into_any_element()
    }

    fn render_tree_rows(
        &mut self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = *cx.global::<Theme>();
        range
            .filter_map(|ix| {
                let row: &FlatRow = self.files.flat.get(ix)?;
                let path = row.path.clone();
                let selected = self.files.selected.as_deref() == Some(row.path.as_str());
                let kind = row.kind;
                let entry_icon: AnyElement = match kind {
                    EntryKind::Dir => {
                        file_icons::folder_icon(&row.name, row.expanded, &t).into_any_element()
                    }
                    EntryKind::Submodule => {
                        file_icons::render_svg("git", px(15.), t.warning).into_any_element()
                    }
                    EntryKind::Symlink => {
                        file_icons::render_svg("file", px(15.), t.text_accent).into_any_element()
                    }
                    EntryKind::File => file_icons::file_icon(&row.path, 15., &t).into_any_element(),
                };
                Some(
                    div()
                        .id(("tree-row", ix))
                        .relative()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .w_full()
                        .h(px(27.))
                        .pl(px(8. + row.depth as f32 * 14.))
                        .pr(px(10.))
                        .overflow_hidden()
                        .cursor_pointer()
                        .tooltip(ui::tooltip(row.path.clone()))
                        .when(selected, |d| {
                            d.bg(t.selected_row).child(
                                div()
                                    .absolute()
                                    .top(px(4.))
                                    .bottom(px(4.))
                                    .left(px(2.))
                                    .w(px(3.))
                                    .rounded_full()
                                    .bg(t.accent),
                            )
                        })
                        .when(!selected, |d| d.hover(move |s| s.bg(t.hover_row)))
                        .active(move |s| s.bg(t.selected_row))
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _window, cx| match kind {
                                EntryKind::Dir => this.toggle_dir(&path, cx),
                                EntryKind::File | EntryKind::Symlink => this.open_file(&path, cx),
                                EntryKind::Submodule => {}
                            },
                        ))
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .justify_center()
                                .w(px(12.))
                                .when(kind == EntryKind::Dir, |d| {
                                    d.child(file_icons::chevron(row.expanded, &t))
                                }),
                        )
                        .child(entry_icon)
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .truncate()
                                .text_size(px(12.))
                                .font_weight(if row.kind == EntryKind::Dir || selected {
                                    FontWeight::MEDIUM
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(if row.kind == EntryKind::Dir || selected {
                                    t.text
                                } else {
                                    t.text_normal
                                })
                                .child(row.name.clone()),
                        )
                        .when(row.loading, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .text_size(px(10.))
                                    .text_color(t.text_disabled)
                                    .child("…"),
                            )
                        })
                        .into_any_element(),
                )
            })
            .collect()
    }

    fn render_file_view(&self, t: &Theme, cx: &Context<Self>) -> AnyElement {
        let shell = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .overflow_hidden();
        match &self.files.file {
            Loadable::Idle => shell
                .child(ui::empty_state(
                    "Select a file to view it. Press Ctrl/Cmd+P to search by name.",
                    t,
                ))
                .into_any_element(),
            Loadable::Loading => shell
                .child(ui::empty_state("Loading file…", t))
                .into_any_element(),
            Loadable::Failed(message) => shell
                .child(ui::empty_state(message.clone(), t))
                .into_any_element(),
            Loadable::Ready(file) => {
                let url = self.repo.blob_url(&self.current_ref, &file.path);
                let copy_path = file.path.clone();
                let header = div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .h(px(36.))
                    .px(px(12.))
                    .bg(t.panel_bg)
                    .border_b_1()
                    .border_color(t.border_subtle)
                    .overflow_hidden()
                    .child(file_icons::file_icon(&file.path, 15., t))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .font_family(mono_font())
                            .text_size(px(12.))
                            .text_color(t.text)
                            .child(file.path.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .text_size(px(11.))
                            .text_color(t.text_secondary)
                            .child(format!(
                                "{} · {} · {} lines",
                                file.language,
                                util::human_size(file.size),
                                file.lines.len()
                            )),
                    )
                    .child(
                        ui::ghost_button("file-copy", "Copy path", t)
                            .tooltip(ui::tooltip("Copy file path to clipboard"))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy_path.clone()));
                                this.show_toast("File path copied", false, cx);
                            })),
                    )
                    .child(self.open_in_browser_button(
                        "file-browser",
                        "Browser",
                        "Open this file in the browser",
                        url,
                        t,
                        cx,
                    ));
                let body = if file.binary {
                    ui::empty_state(
                        format!(
                            "Binary file ({}) — not shown. Use \"Browser\" to view it on the web.",
                            util::human_size(file.size)
                        ),
                        t,
                    )
                    .into_any_element()
                } else {
                    let list = scrollbar::frame(
                        uniform_list(
                            "lines",
                            file.lines.len(),
                            cx.processor(Self::render_line_rows),
                        )
                        .track_scroll(&self.files.file_scroll)
                        .with_width_from_item(Some(file.widest))
                        .with_horizontal_sizing_behavior(
                            ListHorizontalSizingBehavior::Unconstrained,
                        )
                        .w_full()
                        .flex_1()
                        .min_h(px(0.)),
                        scrollbar::both("lines-scrollbar", &self.files.file_scroll, t),
                    );
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h(px(0.))
                        .overflow_hidden()
                        .when(file.truncated, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .px(px(12.))
                                    .py(px(5.))
                                    .bg(t.warning.opacity(0.18))
                                    .border_b_1()
                                    .border_color(t.warning.opacity(0.35))
                                    .text_size(px(11.))
                                    .text_color(t.text)
                                    .child("File truncated: it is larger than the viewer limit."),
                            )
                        })
                        .child(list)
                        .into_any_element()
                };
                shell.child(header).child(body).into_any_element()
            }
        }
    }

    fn render_line_rows(
        &mut self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = *cx.global::<Theme>();
        let size = cx.global::<SettingsGlobal>().0.code_font_size;
        let Loadable::Ready(file) = &self.files.file else {
            return Vec::new();
        };
        // Rows are positioned at `scroll_offset.x` by `uniform_list`, so shifting the gutter back
        // by the same amount pins the line numbers to the left edge while the code scrolls
        // underneath (like Zed's editor gutter). The offset is already clamped for this frame.
        let scroll_x = self.files.file_scroll.0.borrow().base_handle.offset().x;
        let digits = file.lines.len().max(1).to_string().len().max(3) as f32;
        // Measured in the chosen code font (it may be wider than the usual 0.6em).
        let text_system = cx.text_system().clone();
        let digit_w = text_system
            .ch_advance(text_system.resolve_font(&gpui::font(mono_font())), px(size))
            .map(f32::from)
            .unwrap_or(size * 0.62);
        let gutter_w = px((digits * digit_w + 22.).round());
        // Opaque, so code scrolling under the gutter never shows through.
        let gutter_bg = t.app_bg.blend(t.panel_bg.opacity(0.55));
        range
            .filter_map(|ix| {
                let spans = file.lines.get(ix)?;
                Some(
                    div()
                        .relative()
                        .flex()
                        .items_center()
                        .h(px(size + 6.))
                        // Code starts after the gutter; trailing room keeps the end of the
                        // longest line clear of the vertical scrollbar.
                        .pl(gutter_w + px(12.))
                        .pr(px(24.))
                        .font_family(mono_font())
                        .text_size(px(size))
                        .text_color(t.text_normal)
                        .whitespace_nowrap()
                        .child(styled_line(spans))
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .left(-scroll_x)
                                .flex()
                                .items_center()
                                .justify_end()
                                .h_full()
                                .w(gutter_w)
                                .pr(px(10.))
                                .bg(gutter_bg)
                                .border_r_1()
                                .border_color(t.border_subtle)
                                .text_color(t.text_disabled)
                                .child((ix + 1).to_string()),
                        )
                        .into_any_element(),
                )
            })
            .collect()
    }

    // ---- diff ----------------------------------------------------------------------------------

    fn render_diff(&self, t: &Theme, cx: &Context<Self>) -> AnyElement {
        let Some(diff) = &self.diff else {
            return div().into_any_element();
        };
        let split = cx.global::<SettingsGlobal>().0.side_by_side_diff;
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(36.))
            .px(px(12.))
            .bg(t.panel_bg)
            .border_b_1()
            .border_color(t.border)
            .overflow_hidden()
            .child(ui::chip(
                diff.change.kind.letter(),
                kind_color(diff.change.kind, t).opacity(0.25),
                kind_color(diff.change.kind, t),
            ))
            .child(file_icons::file_icon(&diff.change.path, 15., t))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .font_family(mono_font())
                    .text_size(px(12.))
                    .text_color(t.text)
                    .child(diff.title.clone()),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .font_family(mono_font())
                    .text_size(px(11.))
                    .child(
                        div()
                            .text_color(t.success)
                            .child(format!("+{}", diff.change.additions)),
                    )
                    .child(
                        div()
                            .text_color(t.danger)
                            .child(format!("−{}", diff.change.deletions)),
                    ),
            )
            .child(
                ui::button(
                    "diff-mode",
                    if split { "Unified" } else { "Side by side" },
                    t,
                )
                .tooltip(ui::tooltip("Switch diff layout"))
                .on_click(cx.listener(|_this, _: &ClickEvent, _window, cx| {
                    let current = cx.global::<SettingsGlobal>().0.side_by_side_diff;
                    update_settings(cx, |s| s.side_by_side_diff = !current);
                })),
            )
            .child(
                ui::button("diff-close", "Close", t)
                    .tooltip(ui::tooltip("Close diff (Esc)"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| this.close_diff(cx))),
            );
        let rows_len = if split {
            diff.split.len()
        } else {
            diff.unified.len()
        };
        let body = if diff.change.binary {
            ui::empty_state("Binary file — no textual diff available.", t).into_any_element()
        } else if diff.change.patch.is_none() {
            ui::empty_state(
                "The provider did not return a diff for this file (too large or unchanged content). Use \"Open in browser\".",
                t,
            )
            .into_any_element()
        } else if rows_len == 0 {
            ui::empty_state("No textual changes (mode or rename only).", t).into_any_element()
        } else {
            // Measure a code row (hunk headers are not sized to the code) so `uniform_list`
            // knows how far it can scroll horizontally.
            let rows = if split { &diff.split } else { &diff.unified };
            let measure_ix = rows.iter().position(|row| row.header.is_none());
            scrollbar::frame(
                uniform_list("diff-rows", rows_len, cx.processor(Self::render_diff_rows))
                    .track_scroll(&diff.scroll)
                    .with_width_from_item(measure_ix)
                    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                    .w_full()
                    .flex_1()
                    .min_h(px(0.)),
                scrollbar::both("diff-scrollbar", &diff.scroll, t),
            )
            .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .overflow_hidden()
            .child(header)
            .child(body)
            .into_any_element()
    }

    fn diff_cell(
        &self,
        cell: Option<&DiffCell>,
        min_width: Pixels,
        t: &Theme,
        ix: usize,
        side: usize,
    ) -> AnyElement {
        let base = div()
            .id((if side == 0 { "diff-l" } else { "diff-r" }, ix))
            .flex()
            .flex_1()
            .items_center()
            // Wide enough for the longest line, so long lines scroll instead of being cut.
            .min_w(min_width)
            .h_full()
            .overflow_hidden();
        let Some(cell) = cell else {
            return base.bg(t.panel_bg.opacity(0.65)).into_any_element();
        };
        let (background, word, sign, sign_color) = match cell.kind {
            LineKind::Add => (t.added_line, t.added_word, "+", t.success),
            LineKind::Del => (t.deleted_line, t.deleted_word, "-", t.danger),
            _ => (
                transparent_black(),
                transparent_black(),
                " ",
                t.text_disabled,
            ),
        };
        base.bg(background)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_end()
                    .h_full()
                    .w(px(48.))
                    .pr(px(8.))
                    .border_r_1()
                    .border_color(t.border_subtle)
                    .text_color(t.text_disabled)
                    .child(cell.number.map(|n| n.to_string()).unwrap_or_default()),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .w(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(sign_color)
                    .child(sign),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .whitespace_nowrap()
                    .child(styled_diff_line(
                        &cell.text,
                        &cell.spans,
                        cell.mark.clone(),
                        word,
                    )),
            )
            .into_any_element()
    }

    fn render_diff_rows(
        &mut self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = *cx.global::<Theme>();
        let split = cx.global::<SettingsGlobal>().0.side_by_side_diff;
        let font = cx.global::<SettingsGlobal>().0.code_font_size;
        let Some(diff) = &self.diff else {
            return Vec::new();
        };
        let rows: &Vec<DiffRow> = if split { &diff.split } else { &diff.unified };
        // Cell width = number gutter (48) + sign (18) + the longest line in the mono font.
        let text_system = cx.text_system().clone();
        let advance = text_system
            .ch_advance(text_system.resolve_font(&gpui::font(mono_font())), px(font))
            .unwrap_or(px(font * 0.62));
        let cell_w = px(48. + 18. + 24.) + advance * diff.widest_chars as f32;
        let row_w = if split { cell_w * 2. + px(1.) } else { cell_w };
        range
            .filter_map(|ix| {
                let row = rows.get(ix)?;
                let line = div()
                    .flex()
                    .items_center()
                    .w_full()
                    .h(px(font + 6.))
                    .font_family(mono_font())
                    .text_size(px(font))
                    .text_color(t.text_normal)
                    .overflow_hidden();
                if let Some(header) = &row.header {
                    return Some(
                        line.bg(t.accent_soft)
                            .px(px(10.))
                            .border_y_1()
                            .border_color(t.border_subtle)
                            .text_color(t.text_accent)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .truncate()
                                    .child(header.clone()),
                            )
                            .into_any_element(),
                    );
                }
                Some(if split {
                    line.min_w(row_w)
                        .child(self.diff_cell(row.left.as_ref(), cell_w, &t, ix, 0))
                        .child(div().flex_none().w(px(1.)).h_full().bg(t.border))
                        .child(self.diff_cell(row.right.as_ref(), cell_w, &t, ix, 1))
                        .into_any_element()
                } else {
                    let cell = row.left.as_ref().or(row.right.as_ref());
                    line.min_w(row_w)
                        .child(self.diff_cell(cell, cell_w, &t, ix, 0))
                        .into_any_element()
                })
            })
            .collect()
    }

    // ---- pull requests & issues --------------------------------------------------------------------

    fn filter_chips(&self, pulls: bool, t: &Theme, cx: &Context<Self>) -> AnyElement {
        let current = if pulls {
            self.pulls.filter
        } else {
            self.issues.filter
        };
        let accent = t.accent;
        let hover_bg = t.panel_top;
        let active_bg = t.selected_row;
        let text = t.text;
        let mut row = div().flex().flex_none().gap(px(6.));
        for (filter, label, id) in [
            (ItemFilter::Open, "Open", 0usize),
            (ItemFilter::Closed, "Closed", 1),
            (ItemFilter::All, "All", 2),
        ] {
            let active = current == filter;
            let element_id = (if pulls { "pull-filter" } else { "issue-filter" }, id);
            row = row.child(
                div()
                    .id(element_id)
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .px(px(10.))
                    .h(px(24.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(if active { t.accent } else { t.border })
                    .cursor_pointer()
                    .text_size(px(11.))
                    .font_weight(FontWeight::MEDIUM)
                    .whitespace_nowrap()
                    .bg(if active { t.accent } else { t.panel_raised })
                    .text_color(if active {
                        t.text_on_accent
                    } else {
                        t.text_normal
                    })
                    .when(active, |d| {
                        d.hover(move |s| s.bg(accent.opacity(0.88)))
                            .active(move |s| s.bg(accent.opacity(0.76)))
                    })
                    .when(!active, |d| {
                        d.hover(move |s| s.bg(hover_bg).text_color(text))
                            .active(move |s| s.bg(active_bg))
                    })
                    .child(label)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        if pulls {
                            this.pulls.filter = filter;
                            this.load_pulls(true, cx);
                        } else {
                            this.issues.filter = filter;
                            this.load_issues(true, cx);
                        }
                    })),
            );
        }
        row.into_any_element()
    }

    fn render_pulls(&self, t: &Theme, cx: &Context<Self>) -> AnyElement {
        let noun = self.repo.kind.review_noun();
        let toolbar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .h(px(40.))
            .px(px(10.))
            .border_b_1()
            .border_color(t.border_subtle)
            .overflow_hidden()
            .child(self.filter_chips(true, t, cx))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(11.))
                    .text_color(t.text_secondary)
                    .child(format!(
                        "{} {} loaded",
                        self.pulls.items.len(),
                        noun.to_lowercase()
                    )),
            )
            .when(self.pulls.next_page.is_some(), |d| {
                d.child(ui::button("pulls-more", "Load more", t).on_click(
                    cx.listener(|this, _: &ClickEvent, _window, cx| this.load_pulls(false, cx)),
                ))
            });
        let body = if let Some(error) = &self.pulls.error {
            ui::empty_state(error.clone(), t).into_any_element()
        } else if self.pulls.loading && self.pulls.items.is_empty() {
            ui::empty_state("Loading…", t).into_any_element()
        } else if self.pulls.items.is_empty() {
            ui::empty_state(format!("No {} found.", noun.to_lowercase()), t).into_any_element()
        } else {
            scrollbar::frame(
                uniform_list(
                    "pulls",
                    self.pulls.items.len(),
                    cx.processor(Self::render_pull_rows),
                )
                .track_scroll(&self.pulls.scroll)
                .w_full()
                .flex_1()
                .min_h(px(0.)),
                scrollbar::vertical("pulls-scrollbar", &self.pulls.scroll, t),
            )
            .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .overflow_hidden()
            .child(toolbar)
            .child(body)
            .into_any_element()
    }

    fn render_pull_rows(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = *cx.global::<Theme>();
        let now = util::now_epoch();
        let is_github = !self.is_gitlab();
        // Narrow windows keep the title readable: branches and author name go (avatar stays).
        let narrow = is_narrow(window);
        range
            .filter_map(|ix| {
                let pr = self.pulls.items.get(ix)?;
                let number = pr.number;
                let selected = self.detail == Detail::Pull(number);
                let label = if pr.draft {
                    "Draft".to_string()
                } else {
                    pr.state.label().to_string()
                };
                let author = pr.author.display().to_string();
                let author_color = ui::author_color(&author, &t);
                let initials = pr.author.initials();
                let avatar_url = avatar_cache::person_avatar_url(&pr.author, is_github);
                let avatar_img = avatar_cache::get_or_fetch(avatar_url.as_deref(), cx);
                Some(
                    div()
                        .id(("pull", ix))
                        .relative()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .w_full()
                        .h(px(36.))
                        .px(px(12.))
                        .overflow_hidden()
                        .cursor_pointer()
                        .when(selected, |d| {
                            d.bg(t.selected_row).child(
                                div()
                                    .absolute()
                                    .top(px(5.))
                                    .bottom(px(5.))
                                    .left(px(2.))
                                    .w(px(3.))
                                    .rounded_full()
                                    .bg(t.accent),
                            )
                        })
                        .when(!selected, |d| d.hover(move |s| s.bg(t.hover_row)))
                        .active(move |s| s.bg(t.selected_row))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            this.select_pull(number, cx);
                        }))
                        .child(ui::chip(
                            label,
                            state_color(pr.state, &t).opacity(0.25),
                            state_color(pr.state, &t),
                        ))
                        .child(
                            div()
                                .flex_none()
                                .font_family(mono_font())
                                .text_size(px(11.))
                                .text_color(t.text_secondary)
                                .child(format!("#{number}")),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(12.))
                                .text_color(t.text)
                                .child(pr.title.clone()),
                        )
                        .when(!narrow, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .max_w(px(190.))
                                    .truncate()
                                    .font_family(mono_font())
                                    .text_size(px(11.))
                                    .text_color(t.text_secondary)
                                    .child(format!(
                                        "{} → {}",
                                        util::truncate_chars(&pr.source_branch, 18),
                                        util::truncate_chars(&pr.target_branch, 12)
                                    )),
                            )
                        })
                        .child(ui::user_avatar(avatar_img, initials, author_color, 18., &t))
                        .when(!narrow, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .w(px(96.))
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(t.text_secondary)
                                    .child(author),
                            )
                        })
                        .child(
                            div()
                                .flex_none()
                                .w(px(64.))
                                .text_right()
                                .text_size(px(11.))
                                .text_color(t.text_secondary)
                                .child(util::relative_time(now, pr.updated_at)),
                        )
                        .into_any_element(),
                )
            })
            .collect()
    }

    fn render_issues(&self, t: &Theme, cx: &Context<Self>) -> AnyElement {
        let toolbar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .h(px(40.))
            .px(px(10.))
            .border_b_1()
            .border_color(t.border_subtle)
            .overflow_hidden()
            .child(self.filter_chips(false, t, cx))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(11.))
                    .text_color(t.text_secondary)
                    .child(format!("{} issues loaded", self.issues.items.len())),
            )
            .when(self.issues.next_page.is_some(), |d| {
                d.child(ui::button("issues-more", "Load more", t).on_click(
                    cx.listener(|this, _: &ClickEvent, _window, cx| this.load_issues(false, cx)),
                ))
            });
        let body = if let Some(error) = &self.issues.error {
            ui::empty_state(error.clone(), t).into_any_element()
        } else if self.issues.loading && self.issues.items.is_empty() {
            ui::empty_state("Loading…", t).into_any_element()
        } else if self.issues.items.is_empty() {
            ui::empty_state("No issues found.", t).into_any_element()
        } else {
            scrollbar::frame(
                uniform_list(
                    "issues",
                    self.issues.items.len(),
                    cx.processor(Self::render_issue_rows),
                )
                .track_scroll(&self.issues.scroll)
                .w_full()
                .flex_1()
                .min_h(px(0.)),
                scrollbar::vertical("issues-scrollbar", &self.issues.scroll, t),
            )
            .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .overflow_hidden()
            .child(toolbar)
            .child(body)
            .into_any_element()
    }

    fn render_issue_rows(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = *cx.global::<Theme>();
        let narrow = is_narrow(window);
        let now = util::now_epoch();
        let is_github = !self.is_gitlab();
        range
            .filter_map(|ix| {
                let issue = self.issues.items.get(ix)?;
                let number = issue.number;
                let selected = self.detail == Detail::Issue(number);
                let author = issue.author.display().to_string();
                let author_color = ui::author_color(&author, &t);
                let initials = issue.author.initials();
                let avatar_url = avatar_cache::person_avatar_url(&issue.author, is_github);
                let avatar_img = avatar_cache::get_or_fetch(avatar_url.as_deref(), cx);
                Some(
                    div()
                        .id(("issue", ix))
                        .relative()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .w_full()
                        .h(px(36.))
                        .px(px(12.))
                        .overflow_hidden()
                        .cursor_pointer()
                        .when(selected, |d| {
                            d.bg(t.selected_row).child(
                                div()
                                    .absolute()
                                    .top(px(5.))
                                    .bottom(px(5.))
                                    .left(px(2.))
                                    .w(px(3.))
                                    .rounded_full()
                                    .bg(t.accent),
                            )
                        })
                        .when(!selected, |d| d.hover(move |s| s.bg(t.hover_row)))
                        .active(move |s| s.bg(t.selected_row))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            this.detail = Detail::Issue(number);
                            this.detail_scroll.set_offset(Point::default());
                            this.right_panel_open = true;
                            cx.notify();
                        }))
                        .child(ui::chip(
                            issue.state.label(),
                            state_color(issue.state, &t).opacity(0.25),
                            state_color(issue.state, &t),
                        ))
                        .child(
                            div()
                                .flex_none()
                                .font_family(mono_font())
                                .text_size(px(11.))
                                .text_color(t.text_secondary)
                                .child(format!("#{number}")),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(12.))
                                .text_color(t.text)
                                .child(issue.title.clone()),
                        )
                        .child(ui::user_avatar(avatar_img, initials, author_color, 18., &t))
                        .when(!narrow, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .w(px(96.))
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(t.text_secondary)
                                    .child(author),
                            )
                        })
                        .child(
                            div()
                                .flex_none()
                                .w(px(64.))
                                .text_right()
                                .text_size(px(11.))
                                .text_color(t.text_secondary)
                                .child(util::relative_time(now, issue.updated_at)),
                        )
                        .into_any_element(),
                )
            })
            .collect()
    }

    // ---- right (detail) panel ------------------------------------------------------------------------

    fn render_right(&self, t: &Theme, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let width = if window.viewport_size().width < px(1080.) {
            px(300.)
        } else {
            px(340.)
        };
        let content = match &self.detail {
            Detail::Overview => self.detail_overview(t),
            Detail::Commit(_) => self.detail_commit(t, cx),
            Detail::Pull(number) => self.detail_pull(*number, t, cx),
            Detail::Issue(number) => self.detail_issue(*number, t, cx),
        };
        div()
            .relative()
            .flex_none()
            .w(width)
            .h_full()
            .rounded(px(10.))
            .overflow_hidden()
            .bg(t.panel_bg)
            .border_1()
            .border_color(t.border)
            .shadow_xs()
            .child(
                div()
                    .id("detail-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.detail_scroll)
                    .child(content),
            )
            .child(scrollbar::vertical(
                "detail-scrollbar",
                &self.detail_scroll,
                t,
            ))
            .into_any_element()
    }

    fn text_block(text: &str, t: &Theme) -> AnyElement {
        let mut block = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w(px(0.))
            .overflow_hidden()
            .text_size(px(12.))
            .line_height(px(18.))
            .text_color(t.text_normal);
        for line in text.lines() {
            block = block.child(div().w_full().min_w(px(0.)).min_h(px(18.)).child(
                if line.is_empty() {
                    " ".to_string()
                } else {
                    line.to_string()
                },
            ));
        }
        block.into_any_element()
    }

    fn detail_overview(&self, t: &Theme) -> AnyElement {
        let mut panel = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w(px(0.))
            .gap(px(10.))
            .p(px(14.))
            .overflow_hidden();
        match &self.info {
            Loadable::Failed(message) => {
                panel = panel
                    .child(
                        div()
                            .text_color(t.danger)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(13.))
                            .child("Could not open this repository"),
                    )
                    .child(
                        div()
                            .px(px(10.))
                            .py(px(8.))
                            .rounded(px(6.))
                            .bg(t.danger.opacity(0.14))
                            .border_1()
                            .border_color(t.danger.opacity(0.35))
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(t.text)
                            .child(message.clone()),
                    )
                    .when(!self.provider.has_token(), |d| {
                        d.child(
                            div()
                                .px(px(10.))
                                .py(px(8.))
                                .rounded(px(6.))
                                .bg(t.accent_soft)
                                .border_1()
                                .border_color(t.accent.opacity(0.35))
                                .text_size(px(12.))
                                .line_height(px(17.))
                                .text_color(t.text)
                                .child("Private repository? Click \"Sign in\" in the top bar to authenticate your GitHub or GitLab account."),
                        )
                    });
            }
            Loadable::Ready(info) => {
                panel = panel
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.text)
                            .child(info.full_name.clone()),
                    )
                    .when(!info.description.trim().is_empty(), |d| {
                        d.child(Self::text_block(&info.description, t))
                    })
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(6.))
                            .when_some(info.language.clone(), |d, l| {
                                d.child(ui::chip(l, t.accent_soft, t.text_accent))
                            })
                            .when_some(info.license.clone(), |d, l| {
                                d.child(ui::chip(l, t.panel_top, t.text_normal))
                            })
                            .children(
                                info.topics
                                    .iter()
                                    .map(|topic| ui::chip(topic.clone(), t.panel_top, t.text_secondary)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(10.))
                            .px(px(10.))
                            .py(px(8.))
                            .rounded(px(6.))
                            .bg(t.panel_raised)
                            .border_1()
                            .border_color(t.border_subtle)
                            .text_size(px(12.))
                            .text_color(t.text_secondary)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(file_icons::ui_icon("star_filled", 12., t.warning))
                                    .child(compact_count(info.stars)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(file_icons::ui_icon(
                                        "git_branch",
                                        12.,
                                        t.text_secondary,
                                    ))
                                    .child(compact_count(info.forks)),
                            )
                            .child(format!("{} open issues", compact_count(info.open_issues))),
                    )
                    .when_some(info.updated_at, |d, ts| {
                        d.child(
                            div()
                                .text_size(px(12.))
                                .text_color(t.text_secondary)
                                .child(format!("Last push {}", util::format_date(ts))),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .text_color(t.text_disabled)
                            .child(format!(
                                "{} branch(es) · {} tag(s) loaded. {}",
                                self.branches.len(),
                                self.tags.len(),
                                if self.provider.has_token() {
                                    "Authenticated requests."
                                } else {
                                    "Anonymous requests: add a token in Settings for higher rate limits and private repositories."
                                }
                            )),
                    );
            }
            _ => {
                panel = panel.child(
                    div()
                        .text_size(px(12.))
                        .text_color(t.text_secondary)
                        .child("Loading repository…"),
                );
            }
        }
        panel
            .child(
                div()
                    .mt(px(6.))
                    .text_size(px(11.))
                    .line_height(px(16.))
                    .text_color(t.text_disabled)
                    .child("Select a commit, pull request or issue to see its details here."),
            )
            .into_any_element()
    }

    fn file_rows(&self, files: &[FileChange], t: &Theme, cx: &Context<Self>) -> AnyElement {
        let mut list = div().flex().flex_col();
        let active_diff_path = self.diff.as_ref().map(|d| d.change.path.as_str());
        for (ix, change) in files.iter().enumerate() {
            let color = kind_color(change.kind, t);
            let picked = change.clone();
            let active = active_diff_path == Some(change.path.as_str());
            let hover = t.hover_row;
            let selected = t.selected_row;
            // Name first, directory dimmed after it: truncating the full path at the end would
            // hide exactly the file name in a 300px panel.
            let name = change.path.rsplit('/').next().unwrap_or(&change.path);
            let dir = change.path[..change.path.len() - name.len()].trim_end_matches('/');
            list = list.child(
                div()
                    .id(("change", ix))
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(26.))
                    .px(px(14.))
                    .overflow_hidden()
                    .cursor_pointer()
                    .tooltip(ui::tooltip(change.path.clone()))
                    .when(active, |d| {
                        d.bg(t.selected_row).child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left_0()
                                .w(px(2.))
                                .bg(t.accent),
                        )
                    })
                    .when(!active, |d| d.hover(move |s| s.bg(hover)))
                    .active(move |s| s.bg(selected))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        this.open_diff(picked.clone(), cx);
                    }))
                    .child(
                        div()
                            .flex_none()
                            .w(px(14.))
                            .font_family(mono_font())
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(11.))
                            .text_color(color)
                            .child(change.kind.letter()),
                    )
                    .child(file_icons::file_icon(&change.path, 14., t))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w(px(0.))
                            .items_baseline()
                            .gap(px(6.))
                            .overflow_hidden()
                            .child(
                                div()
                                    .flex_none()
                                    .max_w(px(180.))
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(if active { t.text } else { t.text_normal })
                                    .child(name.to_string()),
                            )
                            .when(!dir.is_empty(), |d| {
                                d.child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .truncate()
                                        .text_size(px(11.))
                                        .text_color(t.text_disabled)
                                        .child(dir.to_string()),
                                )
                            }),
                    )
                    .child(if change.binary {
                        div()
                            .flex_none()
                            .font_family(mono_font())
                            .text_size(px(10.))
                            .text_color(t.text_disabled)
                            .child("bin")
                            .into_any_element()
                    } else {
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(4.))
                            .font_family(mono_font())
                            .text_size(px(11.))
                            .when(change.additions > 0, |d| {
                                d.child(
                                    div()
                                        .text_color(t.success)
                                        .child(format!("+{}", change.additions)),
                                )
                            })
                            .when(change.deletions > 0, |d| {
                                d.child(
                                    div()
                                        .text_color(t.danger)
                                        .child(format!("−{}", change.deletions)),
                                )
                            })
                            .into_any_element()
                    }),
            );
        }
        list.into_any_element()
    }

    fn detail_commit(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let shell = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w(px(0.))
            .gap(px(10.))
            .py(px(14.))
            .overflow_hidden();
        match &self.commit_detail {
            Loadable::Idle => shell
                .child(ui::empty_state("Select a commit.", t))
                .into_any_element(),
            Loadable::Loading => shell
                .child(ui::empty_state("Loading commit…", t))
                .into_any_element(),
            Loadable::Failed(message) => shell
                .child(
                    div()
                        .mx(px(14.))
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .bg(t.danger.opacity(0.14))
                        .border_1()
                        .border_color(t.danger.opacity(0.35))
                        .text_color(t.danger)
                        .text_size(px(12.))
                        .child(message.clone()),
                )
                .into_any_element(),
            Loadable::Ready(detail) => {
                let commit = &detail.commit;
                let sha = commit.sha.clone();
                let url = self.repo.commit_url(&commit.sha);
                let author = commit.author.display().to_string();
                let color = ui::author_color(&author, t);
                let avatar_url = avatar_cache::person_avatar_url(&commit.author, !self.is_gitlab());
                let avatar_img = avatar_cache::get_or_fetch(avatar_url.as_deref(), cx);
                let panel_top = t.panel_top;
                let accent = t.accent;
                let selected = t.selected_row;
                let parents: Vec<AnyElement> = commit
                    .parents
                    .iter()
                    .enumerate()
                    .map(|(ix, parent)| {
                        let target = parent.clone();
                        div()
                            .id(("parent", ix))
                            .flex()
                            .flex_none()
                            .items_center()
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(4.))
                            .bg(t.panel_raised)
                            .border_1()
                            .border_color(t.border)
                            .cursor_pointer()
                            .font_family(mono_font())
                            .text_size(px(11.))
                            .text_color(t.link)
                            .tooltip(ui::tooltip(format!("Jump to parent {target}")))
                            .hover(move |s| s.bg(panel_top).border_color(accent))
                            .active(move |s| s.bg(selected))
                            .child(util::short_sha(parent).to_string())
                            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                this.select_commit(&target, cx);
                            }))
                            .into_any_element()
                    })
                    .collect();
                shell
                    .child(
                        div()
                            .px(px(14.))
                            .text_size(px(14.))
                            .line_height(px(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.text)
                            .child(commit.summary().to_string()),
                    )
                    .when(!commit.body().is_empty(), |d| {
                        d.child(div().px(px(14.)).child(Self::text_block(commit.body(), t)))
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(14.))
                            .overflow_hidden()
                            .child(ui::user_avatar(
                                avatar_img,
                                commit.author.initials(),
                                color,
                                28.,
                                t,
                            ))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(t.text)
                                            .child(author),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(11.))
                                            .text_color(t.text_secondary)
                                            .child(util::format_datetime(commit.time) + " UTC"),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .mx(px(14.))
                            .px(px(8.))
                            .py(px(5.))
                            .rounded(px(5.))
                            .bg(t.code_bg)
                            .border_1()
                            .border_color(t.border_subtle)
                            .overflow_hidden()
                            .child(
                                div()
                                    .truncate()
                                    .font_family(mono_font())
                                    .text_size(px(11.))
                                    .text_color(t.text_secondary)
                                    .child(commit.sha.clone()),
                            ),
                    )
                    .when(!parents.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(6.))
                                .px(px(14.))
                                .text_size(px(11.))
                                .text_color(t.text_secondary)
                                .child("Parents")
                                .children(parents),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(6.))
                            .px(px(14.))
                            .child(
                                ui::button("commit-copy", "Copy SHA", t)
                                    .tooltip(ui::tooltip("Copy full commit SHA"))
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, _window, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                sha.clone(),
                                            ));
                                            this.show_toast("Commit SHA copied", false, cx);
                                        },
                                    )),
                            )
                            .child(self.open_in_browser_button(
                                "commit-browser",
                                "Open in browser",
                                "Open this commit in the browser",
                                url,
                                t,
                                cx,
                            )),
                    )
                    .child(ui::separator_h(t))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .px(px(14.))
                            .text_size(px(12.))
                            .text_color(t.text_secondary)
                            .child(format!("{} file(s) changed", detail.files.len()))
                            .child(
                                div()
                                    .font_family(mono_font())
                                    .text_size(px(11.))
                                    .text_color(t.success)
                                    .child(format!("+{}", detail.additions)),
                            )
                            .child(
                                div()
                                    .font_family(mono_font())
                                    .text_size(px(11.))
                                    .text_color(t.danger)
                                    .child(format!("−{}", detail.deletions)),
                            )
                            .when(detail.truncated, |d| {
                                d.child(ui::chip("truncated", t.warning.opacity(0.2), t.warning))
                            }),
                    )
                    .child(self.file_rows(&detail.files, t, cx))
                    .into_any_element()
            }
        }
    }

    fn detail_pull(&self, number: u64, t: &Theme, cx: &Context<Self>) -> AnyElement {
        let shell = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w(px(0.))
            .gap(px(10.))
            .py(px(14.))
            .overflow_hidden();
        let Some(pr) = self.pulls.items.iter().find(|p| p.number == number) else {
            return shell
                .child(self.missing_item(true, number, t, cx))
                .into_any_element();
        };
        let url = self.repo.pull_url(number);
        shell
            .child(
                div()
                    .px(px(14.))
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text)
                    .child(format!("#{number} {}", pr.title)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .px(px(14.))
                    .child(ui::chip(
                        pr.state.label(),
                        state_color(pr.state, t).opacity(0.25),
                        state_color(pr.state, t),
                    ))
                    .when(pr.draft, |d| {
                        d.child(ui::chip("Draft", t.panel_top, t.text_secondary))
                    })
                    .children(
                        pr.labels
                            .iter()
                            .map(|l| ui::chip(l.name.clone(), t.panel_top, t.text_normal)),
                    ),
            )
            .child(
                div()
                    .mx(px(14.))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .bg(t.panel_raised)
                    .border_1()
                    .border_color(t.border_subtle)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(11.))
                    .text_color(t.text_secondary)
                    .child(
                        div()
                            .font_family(mono_font())
                            .text_color(t.text)
                            .child(pr.source_branch.clone()),
                    )
                    .child("→")
                    .child(
                        div()
                            .font_family(mono_font())
                            .text_color(t.text)
                            .child(pr.target_branch.clone()),
                    )
                    .child(format!("· by {}", pr.author.display())),
            )
            .when(!pr.body.trim().is_empty(), |d| {
                d.child(div().px(px(14.)).child(Self::text_block(&pr.body, t)))
            })
            .child(div().px(px(14.)).child(self.open_in_browser_button(
                "pull-browser",
                "Open in browser",
                "Open this item in the browser",
                url,
                t,
                cx,
            )))
            .child(ui::separator_h(t))
            .child(match &self.pull_files {
                Loadable::Loading => {
                    ui::empty_state("Loading changed files…", t).into_any_element()
                }
                Loadable::Failed(message) => div()
                    .mx(px(14.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(6.))
                    .bg(t.danger.opacity(0.14))
                    .border_1()
                    .border_color(t.danger.opacity(0.35))
                    .text_color(t.danger)
                    .text_size(px(12.))
                    .child(message.clone())
                    .into_any_element(),
                Loadable::Ready(files) => div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .px(px(14.))
                            .pb(px(6.))
                            .text_size(px(12.))
                            .text_color(t.text_secondary)
                            .child(format!("{} file(s) changed", files.len())),
                    )
                    .child(self.file_rows(files, t, cx))
                    .into_any_element(),
                Loadable::Idle => div().into_any_element(),
            })
            .into_any_element()
    }

    fn detail_issue(&self, number: u64, t: &Theme, cx: &Context<Self>) -> AnyElement {
        let shell = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w(px(0.))
            .gap(px(10.))
            .py(px(14.))
            .overflow_hidden();
        let Some(issue) = self.issues.items.iter().find(|i| i.number == number) else {
            return shell
                .child(self.missing_item(false, number, t, cx))
                .into_any_element();
        };
        let url = self.repo.issue_url(number);
        shell
            .child(
                div()
                    .px(px(14.))
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text)
                    .child(format!("#{number} {}", issue.title)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .px(px(14.))
                    .child(ui::chip(
                        issue.state.label(),
                        state_color(issue.state, t).opacity(0.25),
                        state_color(issue.state, t),
                    ))
                    .children(
                        issue
                            .labels
                            .iter()
                            .map(|l| ui::chip(l.name.clone(), t.panel_top, t.text_normal)),
                    ),
            )
            .child(
                div()
                    .px(px(14.))
                    .text_size(px(11.))
                    .text_color(t.text_secondary)
                    .child(format!(
                        "by {} · opened {} · {} comment(s)",
                        issue.author.display(),
                        util::format_date(issue.created_at),
                        issue.comments
                    )),
            )
            .when(!issue.body.trim().is_empty(), |d| {
                d.child(div().px(px(14.)).child(Self::text_block(&issue.body, t)))
            })
            .child(div().px(px(14.)).child(self.open_in_browser_button(
                "issue-browser",
                "Open in browser",
                "Open this issue in the browser",
                url,
                t,
                cx,
            )))
            .into_any_element()
    }

    // ---- quick finder overlay ----------------------------------------------------------------------------

    fn render_finder(&self, t: &Theme, cx: &Context<Self>) -> AnyElement {
        let results = self.finder_results(cx, FINDER_RESULTS);
        // Rows are direct children of the scrolled list so `ScrollHandle::scroll_to_item`
        // (keyboard navigation) can find them.
        let mut rows_col = div()
            .id("finder-list")
            .flex()
            .flex_col()
            .w_full()
            .max_h(px(340.))
            .overflow_y_scroll()
            .track_scroll(&self.finder_scroll);
        if results.is_empty() && !matches!(self.tree, Loadable::Loading) {
            rows_col = rows_col.child(
                div()
                    .flex_none()
                    .w_full()
                    .py(px(24.))
                    .text_center()
                    .text_size(px(12.))
                    .text_color(t.text_secondary)
                    .child("No matching files."),
            );
        }
        for (ix, path) in results.iter().enumerate() {
            let picked = path.clone();
            let selected = ix == self.finder_selected;
            let name = path.rsplit('/').next().unwrap_or(path).to_string();
            let dir = path[..path.len() - name.len()]
                .trim_end_matches('/')
                .to_string();
            let hover = t.hover_row;
            let active_bg = t.selected_row;
            rows_col = rows_col.child(
                div()
                    .id(("finder-item", ix))
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .w_full()
                    .h(px(30.))
                    .px(px(12.))
                    .rounded(px(5.))
                    .overflow_hidden()
                    .cursor_pointer()
                    .when(selected, |d| {
                        d.bg(t.selected_row).child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left_0()
                                .w(px(2.))
                                .bg(t.accent),
                        )
                    })
                    .when(!selected, |d| d.hover(move |s| s.bg(hover)))
                    .active(move |s| s.bg(active_bg))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.close_finder(window, cx);
                        this.tab = MainTab::Files;
                        this.reveal_path(&picked, cx);
                        this.open_file(&picked, cx);
                    }))
                    .child(file_icons::file_icon(path, 15., t))
                    .child(
                        div()
                            .flex_none()
                            .max_w(px(260.))
                            .truncate()
                            .text_size(px(12.))
                            .font_weight(if selected {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(t.text)
                            .child(name),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(11.))
                            .text_color(t.text_secondary)
                            .child(dir),
                    ),
            );
        }
        let list = div()
            .relative()
            .w_full()
            .child(rows_col)
            .child(scrollbar::vertical(
                "finder-scrollbar",
                &self.finder_scroll,
                t,
            ));
        let status = match &self.tree {
            Loadable::Loading => Some("Indexing files…".to_string()),
            Loadable::Failed(message) => Some(message.clone()),
            Loadable::Ready(tree) if tree.truncated => {
                Some("The provider truncated the file list: results may be incomplete.".to_string())
            }
            _ => None,
        };
        div()
            .id("finder-overlay")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .p(px(24.))
            .pt(px(64.))
            .bg(t.overlay)
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close_finder(window, cx)),
            )
            .child(
                div()
                    .id("finder-box")
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .w_full()
                    .max_w(px(600.))
                    .max_h_full()
                    .overflow_hidden()
                    .p(px(10.))
                    .rounded(px(10.))
                    .bg(t.panel_raised)
                    .border_1()
                    .border_color(t.border)
                    .shadow_lg()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(self.finder_input.clone())
                    .when_some(status, |d, message| {
                        d.child(
                            div()
                                .px(px(6.))
                                .text_size(px(11.))
                                .text_color(t.text_secondary)
                                .child(message),
                        )
                    })
                    .child(list)
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_between()
                            .pt(px(6.))
                            .px(px(4.))
                            .border_t_1()
                            .border_color(t.border_subtle)
                            .text_size(px(11.))
                            .text_color(t.text_disabled)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .child(ui::kbd("↑↓", t))
                                            .child("navigate"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .child(ui::kbd("↵", t))
                                            .child("open"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .child(ui::kbd("Esc", t))
                                            .child("close"),
                                    ),
                            ),
                    )
                    .with_animation(
                        "finder-enter",
                        Animation::new(Duration::from_millis(160)).with_easing(ease_out_quint()),
                        |palette, delta| {
                            palette
                                .opacity(0.25 + 0.75 * delta)
                                .mt(px((1.0 - delta) * 10.0))
                        },
                    ),
            )
            .into_any_element()
    }
}

impl Render for RepoView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *cx.global::<Theme>();
        self.sync_diff_theme(t.is_dark);
        let banner = self.error_banner();
        let body = div()
            .flex()
            .flex_1()
            .w_full()
            .min_w(px(0.))
            .min_h(px(0.))
            .gap(px(8.))
            .overflow_hidden()
            .when(self.left_panel_open, |d| {
                d.child(self.render_left(&t, window, cx))
            })
            .child(self.render_center(&t, window, cx))
            .when(self.right_panel_open, |d| {
                d.child(self.render_right(&t, window, cx))
            });
        div()
            .id("repo-view")
            .key_context("RepoView")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                if this.finder_open {
                    match key {
                        "down" => this.finder_move(1, cx),
                        "up" => this.finder_move(-1, cx),
                        "escape" => this.close_finder(window, cx),
                        _ => {}
                    }
                    return;
                }
                if key == "escape" && this.diff.is_some() {
                    this.close_diff(cx);
                    return;
                }
                if this.tab == MainTab::Graph && this.diff.is_none() {
                    match key {
                        "down" => this.move_selection(1, cx),
                        "up" => this.move_selection(-1, cx),
                        _ => {}
                    }
                }
            }))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .min_w(px(0.))
            .min_h(px(0.))
            .overflow_hidden()
            .px(px(8.))
            .pb(px(8.))
            .gap(px(8.))
            .text_color(t.text_normal)
            .text_size(px(13.))
            .child(self.render_header(&t, window, cx))
            .when_some(banner, |d, message| {
                d.child(
                    div()
                        .flex_none()
                        .px(px(12.))
                        .py(px(7.))
                        .rounded(px(10.))
                        .bg(t.danger.opacity(0.18))
                        .border_1()
                        .border_color(t.danger.opacity(0.35))
                        .overflow_hidden()
                        .text_color(t.text)
                        .text_size(px(12.))
                        .child(div().min_w(px(0.)).truncate().child(message)),
                )
            })
            .child(body)
            .when(self.finder_open, |d| d.child(self.render_finder(&t, cx)))
            .when_some(self.toast.clone(), |d, (seq, message, is_error)| {
                let accent = if is_error { t.danger } else { t.success };
                d.child(
                    div()
                        .absolute()
                        .bottom(px(18.))
                        .right(px(18.))
                        .child(ui::toast(message, accent, &t))
                        .with_animation(
                            ("toast-enter", seq),
                            Animation::new(Duration::from_millis(180))
                                .with_easing(ease_out_quint()),
                            |toast, delta| toast.opacity(delta).mb(px(delta * 4.0)),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::compact_count;

    #[test]
    fn compact_counts_read_like_github() {
        assert_eq!(compact_count(0), "0");
        assert_eq!(compact_count(999), "999");
        assert_eq!(compact_count(1_000), "1k");
        assert_eq!(compact_count(1_234), "1.2k");
        assert_eq!(compact_count(54_321), "54.3k");
        assert_eq!(compact_count(999_949), "999.9k");
        assert_eq!(compact_count(999_950), "1M");
        assert_eq!(compact_count(1_260_000), "1.3M");
        assert_eq!(compact_count(2_000_000_000), "2B");
    }
}
