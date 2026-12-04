//! Seamless infinite looping ASCII birds animation for the Repo Atlas opening screen,
//! adapted from CameronFoxly's "Birds" (ascii-motion.app) using staggered toroidal wrapping
//! so the flock flies continuously without empty gaps or jump cuts.

use std::sync::Arc;
use std::time::Duration;

use atlas_core::ascii_cinema::{AsciiLine, AsciiScene};
use gpui::{
    Animation, AnimationExt, AnyElement, FontWeight, HighlightStyle, Hsla, StyledText, div,
    prelude::*, px, rgba,
};

use crate::theme::{Theme, mono_font};

const COLS: usize = 72;
const ROWS: usize = 9;
/// Virtual wrap dimensions (wider/taller than visible canvas so birds enter & exit off-edge).
const WRAP_W: f32 = (COLS + 22) as f32;
const WRAP_H: f32 = (ROWS + 12) as f32;

/// 6-phase large bird wingbeat cycle (matching `@`, `U`, `*`, `+`, `;`, `:`, `.` ASCII style).
const LARGE_FRAMES: &[&[&str]] = &[
    // 0: Wings high
    &[
        "  .@@:      :@.  ",
        " ;@@@@;    .@@@; ",
        "  +@@@@@++@@@@@  ",
        "    .@@@@@@@@+   ",
        "       :@@U      ",
        "       ;@@.      ",
    ],
    // 1: Starting downstroke
    &[
        "   .@@.   ::     ",
        " U@@@@U:@* .;*   ",
        "  +@@@@@@@@@@*   ",
        "    .@@@@@@@+    ",
        "       U@@       ",
        "      .@U:       ",
    ],
    // 2: Full wide spread
    &[
        "                 ",
        "   ;@@@@;  @@.   ",
        " ;@@@@@@@@@U;.   ",
        "  .U@*@@@@@@@@@: ",
        "      :@@@;U@@@U ",
        "       .@@@@     ",
    ],
    // 3: Low downstroke
    &[
        "                 ",
        "     .@@@.       ",
        "   :U@@@@@*      ",
        "  :@@@* .@@@@.   ",
        " .@+      .@@@;  ",
        " :*         .U:  ",
    ],
    // 4: Tucked glide
    &[
        "                 ",
        "     ;@+.        ",
        "   .+@@@@U       ",
        "  :@+  @@@@;     ",
        "       .@@U*     ",
        "        ;@;      ",
    ],
    // 5: Rising upstroke
    &[
        "    U*     .     ",
        "    @@U   .@;    ",
        "  ; +*@*@@@@*    ",
        "  @@@@@@@@@:     ",
        "    +@@:         ",
        "      @@@        ",
    ],
];

/// 4-phase smaller mid/background bird wingbeat cycle for depth parallax.
const SMALL_FRAMES: &[&[&str]] = &[
    &["  .@.  .@  ", " :@@@@@@@; ", "   .@@@:   ", "    ;U.    "],
    &["           ", " .@@+@@@+  ", " :@@@@@@@; ", "  *@   @@. "],
    &["           ", "   :@@@.   ", " +@@@@@@U  ", "*@.    .@@ "],
    &["   ;@  +.  ", "  :@@@@@:  ", "   .@@@;   ", "     U:    "],
];

struct Bird {
    /// Initial X phase in `[0, 1)`.
    x0: f32,
    /// Initial Y phase in `[0, 1)`.
    y0: f32,
    /// Integer horizontal wrap cycles per loop (guarantees exact seamless loop at delta=1.0).
    vx: f32,
    /// Integer upward vertical wrap cycles per loop.
    vy: f32,
    /// Integer wingbeat cycles per loop.
    flaps: f32,
    /// Initial wingbeat phase offset `[0, 1)`.
    flap_offset: f32,
    /// Whether to use the large foreground sprite or small mid/distant sprite.
    large: bool,
}

/// Staggered flock: every bird moves an integer number of wrap cycles in X, Y, and wingbeat
/// during `delta ∈ [0, 1)`, so frame `delta = 0.0` and `delta = 1.0` match identically.
const FLOCK: &[Bird] = &[
    Bird {
        x0: 0.14,
        y0: 0.78,
        vx: 1.0,
        vy: 1.0,
        flaps: 8.0,
        flap_offset: 0.00,
        large: true,
    },
    Bird {
        x0: 0.48,
        y0: 0.44,
        vx: 1.0,
        vy: 1.0,
        flaps: 8.0,
        flap_offset: 0.35,
        large: true,
    },
    Bird {
        x0: 0.78,
        y0: 0.15,
        vx: 1.0,
        vy: 1.0,
        flaps: 8.0,
        flap_offset: 0.68,
        large: true,
    },
    Bird {
        x0: 0.30,
        y0: 0.22,
        vx: 1.0,
        vy: 1.0,
        flaps: 10.0,
        flap_offset: 0.20,
        large: false,
    },
    Bird {
        x0: 0.66,
        y0: 0.70,
        vx: 1.0,
        vy: 1.0,
        flaps: 10.0,
        flap_offset: 0.55,
        large: false,
    },
];

/// Renders one ASCII frame into `ROWS` lines of `COLS` characters for `delta ∈ [0.0, 1.0]`.
pub fn render_grid(delta: f32) -> Vec<String> {
    let d = delta.rem_euclid(1.0);
    let mut grid = vec![vec![' '; COLS]; ROWS];

    // Paint smaller background birds first so large foreground birds cleanly layer in front.
    for pass_large in [false, true] {
        for bird in FLOCK.iter().filter(|b| b.large == pass_large) {
            let frames = if bird.large {
                LARGE_FRAMES
            } else {
                SMALL_FRAMES
            };
            let phase = (d * bird.flaps + bird.flap_offset).rem_euclid(1.0);
            let frame_idx = ((phase * frames.len() as f32).floor() as usize) % frames.len();
            let sprite = frames[frame_idx];

            // Toroidal upward-right glide with gentle periodic wing-bob (sinusoid of integer cycles).
            let ux = (bird.x0 + d * bird.vx).rem_euclid(1.0);
            let uy = (bird.y0 - d * bird.vy).rem_euclid(1.0);
            let bob = (phase * std::f32::consts::TAU).sin() * 0.45;

            let origin_x = (ux * WRAP_W).round() as isize - 17;
            let origin_y = (uy * WRAP_H + bob).round() as isize - 6;

            for (sy, line) in sprite.iter().enumerate() {
                let gy = origin_y + sy as isize;
                if gy < 0 || gy >= ROWS as isize {
                    continue;
                }
                for (sx, ch) in line.chars().enumerate() {
                    if ch == ' ' {
                        continue;
                    }
                    let gx = origin_x + sx as isize;
                    if gx >= 0 && gx < COLS as isize {
                        grid[gy as usize][gx as usize] = ch;
                    }
                }
            }
        }
    }

    grid.into_iter()
        .map(|row| row.into_iter().collect())
        .collect()
}

fn styled_ascii_line(line: String, t: &Theme) -> StyledText {
    let core = if t.is_dark { t.text_accent } else { t.text };
    let mid = if t.is_dark {
        t.text_accent.opacity(0.76)
    } else {
        t.text.opacity(0.72)
    };
    let soft = if t.is_dark {
        t.text_secondary.opacity(0.55)
    } else {
        t.text_secondary.opacity(0.52)
    };

    let mut highlights = Vec::new();
    for (idx, ch) in line.char_indices() {
        let color = match ch {
            '@' => Some(core),
            'U' | '*' => Some(mid),
            '+' | ';' | ':' | '.' => Some(soft),
            _ => None,
        };
        if let Some(color) = color {
            let end = idx + ch.len_utf8();
            highlights.push((
                idx..end,
                HighlightStyle {
                    color: Some(color),
                    font_weight: (ch == '@').then_some(FontWeight::BOLD),
                    ..Default::default()
                },
            ));
        }
    }
    StyledText::new(line).with_highlights(highlights)
}

fn cinema_rgb_to_hsla(rgb: u32, dark: bool) -> Hsla {
    if dark {
        rgba((rgb << 8) | 0xFF).into()
    } else {
        let r = (((rgb >> 16) & 0xFF) as f32 * 0.62) as u32;
        let g = (((rgb >> 8) & 0xFF) as f32 * 0.62) as u32;
        let b = ((rgb & 0xFF) as f32 * 0.62) as u32;
        rgba((r << 24) | (g << 16) | (b << 8) | 0xFF).into()
    }
}

fn styled_cinema_line(line: &AsciiLine, dark: bool) -> StyledText {
    let highlights: Vec<_> = line
        .spans
        .iter()
        .map(|(range, rgb)| {
            (
                range.clone(),
                HighlightStyle {
                    color: Some(cinema_rgb_to_hsla(*rgb, dark)),
                    ..Default::default()
                },
            )
        })
        .collect();
    StyledText::new(line.text.clone()).with_highlights(highlights)
}

/// GPU-animated dense ASCII cinema hero banner for the opening screen.
///
/// Plays dense full-color animated scenes fetched from live Movie / TV Series / Anime APIs
/// (`archive.org`, `nekos.best`, `otakugifs.xyz`), falling back seamlessly to the built-in
/// infinite looping Birds animation while loading or offline.
pub fn render_cinema_banner(
    scene: Option<Arc<AsciiScene>>,
    scene_seq: usize,
    loading: bool,
    t: Theme,
    shuffle_button: AnyElement,
) -> AnyElement {
    let (badge_cat, badge_title) = match &scene {
        Some(s) => (s.category, s.title.clone()),
        None if loading => ("CINEMA", "Loading iconic scene…".to_string()),
        None => ("ASCII", "Birds in Flight".to_string()),
    };

    let stage: AnyElement = if let Some(scene) = scene {
        let duration = Duration::from_millis(scene.total_duration_ms());
        let dark = t.is_dark;
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .with_animation(
                ("ascii-cinema-loop", scene_seq),
                Animation::new(duration).repeat(),
                move |container, delta| {
                    let frame = scene.frame_at(delta);
                    let mut stack = div()
                        .flex()
                        .flex_col()
                        .font_family(mono_font())
                        .text_size(px(8.0))
                        .line_height(px(8.2))
                        .whitespace_nowrap();
                    for line in &frame.lines {
                        stack = stack.child(styled_cinema_line(line, dark));
                    }
                    container.child(stack)
                },
            )
            .into_any_element()
    } else {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .with_animation(
                "ascii-birds-loop",
                Animation::new(Duration::from_millis(6400)).repeat(),
                move |container, delta| {
                    let lines = render_grid(delta);
                    let mut stack = div()
                        .flex()
                        .flex_col()
                        .font_family(mono_font())
                        .text_size(px(10.5))
                        .line_height(px(10.5))
                        .whitespace_nowrap();
                    for line in lines {
                        stack = stack.child(styled_ascii_line(line, &t));
                    }
                    container.child(stack)
                },
            )
            .into_any_element()
    };

    let caption_bg = if t.is_dark {
        t.panel_bg.opacity(0.84)
    } else {
        t.panel_raised.opacity(0.88)
    };

    div()
        .relative()
        .w_full()
        .h(px(192.))
        .rounded(px(8.))
        .border_1()
        .border_color(t.border_subtle)
        .bg(t.code_bg.opacity(if t.is_dark { 0.92 } else { 0.78 }))
        .overflow_hidden()
        .child(stage)
        .child(
            div()
                .absolute()
                .bottom(px(8.))
                .left(px(10.))
                .right(px(10.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .max_w(px(420.))
                        .px(px(8.))
                        .h(px(22.))
                        .rounded(px(6.))
                        .bg(caption_bg)
                        .border_1()
                        .border_color(t.border)
                        .overflow_hidden()
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(9.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.text_accent)
                                .child(badge_cat),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(10.5))
                                .text_color(t.text_secondary)
                                .child(badge_title),
                        ),
                )
                .child(shuffle_button),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loop_is_seamless_at_boundaries() {
        let start = render_grid(0.0);
        let end = render_grid(1.0);
        assert_eq!(start, end, "delta=0.0 and delta=1.0 must match seamlessly");
        assert_eq!(start.len(), ROWS);
        assert!(start.iter().all(|row| row.chars().count() == COLS));
    }

    #[test]
    fn flock_has_no_empty_frames() {
        for step in 0..40 {
            let delta = step as f32 / 40.0;
            let frame = render_grid(delta);
            let non_space = frame
                .iter()
                .flat_map(|r| r.chars())
                .filter(|c| *c != ' ')
                .count();
            assert!(
                non_space > 20,
                "frame at delta={delta} should never have a dead empty gap"
            );
        }
    }
}
