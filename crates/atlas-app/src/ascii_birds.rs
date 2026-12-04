//! Seamless infinite looping ASCII birds animation for the Repo Atlas opening screen,
//! adapted from CameronFoxly's "Birds" (ascii-motion.app) using staggered toroidal wrapping
//! so the flock flies continuously without empty gaps or jump cuts.

use std::sync::Arc;
use std::time::Duration;

use atlas_core::ascii_cinema::{self, AsciiLine, AsciiScene};
use gpui::{
    Animation, AnimationExt, AnyElement, FontWeight, HighlightStyle, Hsla, Pixels, StyledText, div,
    linear_color_stop, linear_gradient, prelude::*, pulsating_between, px, rgba,
};

use crate::theme::{Theme, default_mono_font};

/// Same grid as the cinema scenes, so the stage keeps its size when a scene replaces the birds.
const COLS: usize = 96;
const ROWS: usize = 20;
const _: () = assert!(COLS == ascii_cinema::COLS && ROWS == ascii_cinema::ROWS);
/// Width / height of one character cell assumed by the cinema decoder.
const CELL_ASPECT: f32 = 0.56;
/// Inner padding of the stage around the art.
const STAGE_PAD_X: f32 = 16.;
const STAGE_PAD_Y: f32 = 14.;
/// Largest art font: beyond this the scene gets blurry/blocky rather than more detailed.
const MAX_ART_FONT: f32 = 10.;
const MIN_ART_FONT: f32 = 5.;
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
    // The 96×20 stage is larger than the original 72×9 one: a few more birds keep it lively.
    Bird {
        x0: 0.04,
        y0: 0.36,
        vx: 1.0,
        vy: 1.0,
        flaps: 8.0,
        flap_offset: 0.52,
        large: true,
    },
    Bird {
        x0: 0.90,
        y0: 0.56,
        vx: 1.0,
        vy: 1.0,
        flaps: 10.0,
        flap_offset: 0.83,
        large: false,
    },
    Bird {
        x0: 0.40,
        y0: 0.94,
        vx: 1.0,
        vy: 1.0,
        flaps: 10.0,
        flap_offset: 0.12,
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

/// The stage is a dark "screen" in both themes: the luminance ramp maps bright pixels to dense
/// glyphs, which only reads correctly as light-on-dark (on a light background every scene would
/// look like a photographic negative).
const SCREEN_TOP: u32 = 0x0F141CFF;
const SCREEN_BOTTOM: u32 = 0x080B10FF;

fn styled_ascii_line(line: String) -> StyledText {
    // Fixed palette tuned for the dark screen (independent of the app theme).
    let core: Hsla = rgba(0x9CD1FFFF).into();
    let mid: Hsla = rgba(0x79C0FFC2).into();
    let soft: Hsla = rgba(0x9BA6B68C).into();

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

fn styled_cinema_line(line: &AsciiLine) -> StyledText {
    let highlights: Vec<_> = line
        .spans
        .iter()
        .map(|(range, rgb)| {
            (
                range.clone(),
                HighlightStyle {
                    color: Some(rgba((*rgb << 8) | 0xFF).into()),
                    ..Default::default()
                },
            )
        })
        .collect();
    StyledText::new(line.text.clone()).with_highlights(highlights)
}

/// Everything the opening-screen banner needs to render one frame.
pub struct CinemaBanner {
    pub scene: Option<Arc<AsciiScene>>,
    /// Bumped on every new scene so its animation restarts from frame 0.
    pub scene_seq: usize,
    pub loading: bool,
    /// The last fetch failed (offline or the APIs are down).
    pub failed: bool,
    /// Width the banner occupies, used to size the art so all 96 columns fit.
    pub width: Pixels,
    /// Advance of one monospace glyph divided by the font size (measured by the text system).
    pub advance_ratio: f32,
}

impl CinemaBanner {
    /// Font size, line height and stage height for the current width. The line height follows
    /// the cell aspect the decoder assumed, so scenes are not squashed or stretched.
    fn metrics(&self) -> (f32, f32, f32) {
        let ratio = self.advance_ratio.clamp(0.4, 0.8);
        let usable = (f32::from(self.width) - STAGE_PAD_X * 2.).max(0.);
        let font = (usable / (COLS as f32 * ratio)).clamp(MIN_ART_FONT, MAX_ART_FONT);
        let line_height = (font * ratio / CELL_ASPECT).round().max(1.);
        let stage_height = line_height * ROWS as f32 + STAGE_PAD_Y * 2.;
        (font, line_height, stage_height)
    }
}

fn category_color(category: &str, t: &Theme) -> Hsla {
    match category {
        "CINEMA" => t.warning,
        "ANIME" => t.merged,
        "OFFLINE" => t.text_secondary,
        _ => t.accent,
    }
}

/// GPU-animated dense ASCII cinema hero banner for the opening screen.
///
/// A dark "screen" plays dense full-color animated scenes fetched from live Movie / TV Series /
/// Anime APIs (`archive.org`, `nekos.best`, `otakugifs.xyz`), falling back seamlessly to the
/// built-in infinite looping Birds animation while loading or offline. Below it, a caption bar
/// (never overlapping the art) names the scene and holds the "next scene" control.
pub fn render_cinema_banner(banner: CinemaBanner, t: Theme, next_button: AnyElement) -> AnyElement {
    let (font, line_height, stage_height) = banner.metrics();
    let (category, title, source): (&'static str, String, String) = match &banner.scene {
        Some(scene) => (
            scene.category,
            scene.title.clone(),
            if banner.failed {
                "couldn't load another scene".to_string()
            } else {
                format!("via {}", scene.source)
            },
        ),
        None if banner.loading => (
            "ASCII",
            "Birds in Flight".to_string(),
            "fetching a scene…".to_string(),
        ),
        None if banner.failed => (
            "OFFLINE",
            "Birds in Flight".to_string(),
            "built-in animation".to_string(),
        ),
        None => (
            "ASCII",
            "Birds in Flight".to_string(),
            "built-in animation".to_string(),
        ),
    };

    let art = div()
        .flex()
        .flex_col()
        .flex_none()
        .font_family(default_mono_font())
        .text_size(px(font))
        .line_height(px(line_height))
        .whitespace_nowrap();
    let art: AnyElement = match banner.scene {
        Some(scene) => {
            let duration = Duration::from_millis(scene.total_duration_ms());
            art.with_animation(
                ("ascii-cinema-loop", banner.scene_seq),
                Animation::new(duration).repeat(),
                move |stack, delta| {
                    let frame = scene.frame_at(delta);
                    stack.children(frame.lines.iter().map(styled_cinema_line))
                },
            )
            .into_any_element()
        }
        None => art
            .with_animation(
                "ascii-birds-loop",
                // 118-column wrap in 8 s ≈ the original flight speed (94 columns in 6.4 s).
                Animation::new(Duration::from_millis(8000)).repeat(),
                |stack, delta| {
                    stack.children(render_grid(delta).into_iter().map(styled_ascii_line))
                },
            )
            .into_any_element(),
    };

    let stage = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w_full()
        .h(px(stage_height))
        // GPUI clips children to rectangles only, so the screen rounds its own top corners to
        // follow the hero card (radius 12 minus its 1px border).
        .rounded_t(px(11.))
        .px(px(STAGE_PAD_X))
        .py(px(STAGE_PAD_Y))
        .overflow_hidden()
        .bg(linear_gradient(
            180.,
            linear_color_stop(rgba(SCREEN_TOP), 0.),
            linear_color_stop(rgba(SCREEN_BOTTOM), 1.),
        ))
        .child(art);

    let accent = category_color(category, &t);
    let pill = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(5.))
        .h(px(20.))
        .px(px(7.))
        .rounded(px(5.))
        .bg(accent.opacity(0.14))
        .border_1()
        .border_color(accent.opacity(0.32))
        .text_size(px(10.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(accent)
        .child({
            let dot = div().flex_none().size(px(6.)).rounded_full().bg(accent);
            if banner.loading {
                dot.with_animation(
                    "ascii-loading-dot",
                    Animation::new(Duration::from_millis(1000))
                        .repeat()
                        .with_easing(pulsating_between(0.25, 1.)),
                    |dot, delta| dot.opacity(delta),
                )
                .into_any_element()
            } else {
                dot.into_any_element()
            }
        })
        .child(category);

    let caption = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .w_full()
        .h(px(38.))
        .px(px(12.))
        .bg(t.panel_bg)
        .border_t_1()
        .border_color(t.border_subtle)
        .child(pill)
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .items_baseline()
                .gap(px(8.))
                .overflow_hidden()
                .child(
                    div()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text)
                        .child(title),
                )
                .child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .text_size(px(11.))
                        .text_color(t.text_disabled)
                        .child(source),
                ),
        )
        .child(next_button);

    div()
        .flex()
        .flex_col()
        .w_full()
        .overflow_hidden()
        .child(stage)
        .child(caption)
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
