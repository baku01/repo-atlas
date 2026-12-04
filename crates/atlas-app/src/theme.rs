//! Color theme. Dark and light palettes.

use atlas_core::settings::ThemeChoice;
use gpui::{Global, Hsla, rgba};

fn c(hex: u32) -> Hsla {
    rgba(hex).into()
}

/// The ten lane colors of the commit graph (identical in every theme).
const LANES: [u32; 10] = [
    0x15A0BFFF, 0x0669F7FF, 0x8E00C2FF, 0xC517B6FF, 0xD90171FF, 0xCD0101FF, 0xF25D2EFF, 0xF2CA33FF,
    0x7BD938FF, 0x2ECE9DFF,
];

#[derive(Clone, Copy)]
pub struct Theme {
    pub is_dark: bool,
    pub app_bg: Hsla,
    pub toolbar_bg: Hsla,
    pub toolbar_hover: Hsla,
    pub panel_bg: Hsla,
    pub panel_raised: Hsla,
    pub panel_top: Hsla,
    pub border: Hsla,
    pub border_subtle: Hsla,
    pub text: Hsla,
    pub text_normal: Hsla,
    pub text_secondary: Hsla,
    pub text_disabled: Hsla,
    pub text_accent: Hsla,
    pub text_on_accent: Hsla,
    pub link: Hsla,
    pub accent: Hsla,
    pub accent_soft: Hsla,
    pub selected_row: Hsla,
    pub hover_row: Hsla,
    pub added_line: Hsla,
    pub deleted_line: Hsla,
    pub added_word: Hsla,
    pub deleted_word: Hsla,
    pub success: Hsla,
    pub warning: Hsla,
    pub danger: Hsla,
    pub merged: Hsla,
    pub overlay: Hsla,
    pub code_bg: Hsla,
}

impl Global for Theme {}

impl Theme {
    pub fn dark() -> Theme {
        Theme {
            is_dark: true,
            app_bg: c(0x1C1E23FF),
            toolbar_bg: c(0x2A2D34FF),
            toolbar_hover: c(0x33373FFF),
            panel_bg: c(0x272A31FF),
            panel_raised: c(0x32363FFF),
            panel_top: c(0x3D424DFF),
            border: c(0xFFFFFF1F),
            border_subtle: c(0xFFFFFF0F),
            text: c(0xFFFFFFFF),
            text_normal: c(0xFFFFFFD9),
            text_secondary: c(0xFFFFFF99),
            text_disabled: c(0xFFFFFF66),
            text_accent: c(0x93A9ECFF),
            text_on_accent: c(0xFFFFFFFF),
            link: c(0x40C5ECFF),
            accent: c(0x4D88FFFF),
            accent_soft: c(0x4D88FF33),
            selected_row: c(0x4D88FF33),
            hover_row: c(0x4D88FF1A),
            added_line: c(0x5CB85C33),
            deleted_line: c(0xD9413D33),
            added_word: c(0x5CB85C66),
            deleted_word: c(0xD9413D66),
            success: c(0x5CB85CFF),
            warning: c(0xDE9B43FF),
            danger: c(0xD9413DFF),
            merged: c(0xA371F7FF),
            overlay: c(0x00000099),
            code_bg: c(0x1C1E23FF),
        }
    }

    pub fn light() -> Theme {
        Theme {
            is_dark: false,
            app_bg: c(0xFCFCFCFF),
            toolbar_bg: c(0xFAFAFAFF),
            toolbar_hover: c(0xEBEBEBFF),
            panel_bg: c(0xF3F3F3FF),
            panel_raised: c(0xFAFAFAFF),
            panel_top: c(0xFFFFFFFF),
            border: c(0xCCCCCCFF),
            border_subtle: c(0xE6E6E6FF),
            text: c(0x000000FF),
            text_normal: c(0x000000D9),
            text_secondary: c(0x00000099),
            text_disabled: c(0x00000066),
            text_accent: c(0x395BBFFF),
            text_on_accent: c(0xFFFFFFFF),
            link: c(0x005C95FF),
            accent: c(0x4D88FFFF),
            accent_soft: c(0x4D88FF26),
            selected_row: c(0x5F8EED33),
            hover_row: c(0x5F8EED19),
            added_line: c(0x00A85726),
            deleted_line: c(0x9F1A1626),
            added_word: c(0x00A85755),
            deleted_word: c(0x9F1A1655),
            success: c(0x00A857FF),
            warning: c(0xDE9B43FF),
            danger: c(0x9F1A16FF),
            merged: c(0x8250DFFF),
            overlay: c(0xC8C8C8CC),
            code_bg: c(0xFCFCFCFF),
        }
    }

    pub fn from_choice(choice: ThemeChoice) -> Theme {
        match choice {
            ThemeChoice::Dark => Theme::dark(),
            ThemeChoice::Light => Theme::light(),
        }
    }

    pub fn lane(&self, index: usize) -> Hsla {
        c(LANES[index % LANES.len()])
    }

    /// Soft background used for ref chips, derived from a lane color.
    pub fn lane_soft(&self, index: usize) -> Hsla {
        let mut color = self.lane(index);
        color.a = if self.is_dark { 0.28 } else { 0.18 };
        color
    }
}

/// Monospace family used for code, hashes and diffs.
pub fn mono_font() -> &'static str {
    if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(target_os = "windows") {
        "Consolas"
    } else {
        "monospace"
    }
}

pub fn hex_to_hsla(hex: u32) -> Hsla {
    rgba((hex << 8) | 0xFF).into()
}
