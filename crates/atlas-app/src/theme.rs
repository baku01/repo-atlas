//! Color theme: modern rounded GitHub/Zed-inspired dark & light palettes with
//! translucent window vibrancy support and gradient accent tokens.

use atlas_core::settings::ThemeChoice;
use gpui::{Global, Hsla, rgba};

fn c(hex: u32) -> Hsla {
    rgba(hex).into()
}

/// The ten lane colors of the commit graph (identical in every theme).
const LANES: [u32; 10] = [
    0x15A0BFFF, 0x2F81F7FF, 0xA371F7FF, 0xD264B6FF, 0xF778BAFF, 0xF85149FF, 0xFB8F44FF, 0xE3B341FF,
    0x56D364FF, 0x39C5CFFF,
];

#[derive(Clone, Copy)]
pub struct Theme {
    pub is_dark: bool,
    /// Translucent outer chrome backdrop so macOS vibrancy / Windows Mica subtly shines through.
    pub window_bg: Hsla,
    /// Translucent macOS/Windows source-list sidebar backdrop.
    pub sidebar_bg: Hsla,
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
    pub accent_end: Hsla,
    pub accent_soft: Hsla,
    pub glow: Hsla,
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
            window_bg: if cfg!(target_os = "macos") {
                c(0x0B0E14C4)
            } else if cfg!(target_os = "windows") {
                c(0x0B0E14D8)
            } else {
                c(0x0B0E14FF)
            },
            sidebar_bg: if cfg!(target_os = "macos") {
                c(0x141923C4)
            } else if cfg!(target_os = "windows") {
                c(0x141923DA)
            } else {
                c(0x151A23FF)
            },
            app_bg: c(0x0D1117FF),
            toolbar_bg: c(0x131820FF),
            toolbar_hover: c(0x222936FF),
            panel_bg: c(0x151A23FF),
            panel_raised: c(0x1C222EFF),
            panel_top: c(0x262E3DFF),
            border: c(0xFFFFFF1C),
            border_subtle: c(0xFFFFFF0E),
            text: c(0xF0F6FCFF),
            text_normal: c(0xE6EDF3E0),
            text_secondary: c(0x9BA6B6FF),
            text_disabled: c(0x6E7681FF),
            text_accent: c(0x79C0FFFF),
            text_on_accent: c(0xFFFFFFFF),
            link: c(0x58A6FFFF),
            accent: c(0x4F8EFFFF),
            accent_end: c(0x2F6FE8FF),
            accent_soft: c(0x388BFD2B),
            glow: c(0x58A6FF1F),
            selected_row: c(0x388BFD2E),
            hover_row: c(0xFFFFFF0D),
            added_line: c(0x2EA04328),
            deleted_line: c(0xF8514928),
            added_word: c(0x2EA04362),
            deleted_word: c(0xF8514962),
            success: c(0x3FB950FF),
            warning: c(0xE3B341FF),
            danger: c(0xF85149FF),
            merged: c(0xA371F7FF),
            overlay: c(0x05070BB2),
            code_bg: c(0x0D1117FF),
        }
    }

    pub fn light() -> Theme {
        Theme {
            is_dark: false,
            window_bg: if cfg!(target_os = "macos") {
                c(0xECEFF4CC)
            } else if cfg!(target_os = "windows") {
                c(0xECEFF4D8)
            } else {
                c(0xECEFF4FF)
            },
            sidebar_bg: if cfg!(target_os = "macos") {
                c(0xF6F8FAC8)
            } else if cfg!(target_os = "windows") {
                c(0xF6F8FADA)
            } else {
                c(0xF6F8FAFF)
            },
            app_bg: c(0xFFFFFFFF),
            toolbar_bg: c(0xF6F8FAFF),
            toolbar_hover: c(0xE8EDF3FF),
            panel_bg: c(0xF6F8FAFF),
            panel_raised: c(0xFFFFFFFF),
            panel_top: c(0xEEF2F7FF),
            border: c(0xD0D7DEFF),
            border_subtle: c(0xE4E9EFFF),
            text: c(0x1F2328FF),
            text_normal: c(0x24292FE6),
            text_secondary: c(0x59636EFF),
            text_disabled: c(0x8C959FFF),
            text_accent: c(0x0969DAFF),
            text_on_accent: c(0xFFFFFFFF),
            link: c(0x0969DAFF),
            accent: c(0x2563EBFF),
            accent_end: c(0x1D4ED8FF),
            accent_soft: c(0x2563EB1F),
            glow: c(0x2563EB14),
            selected_row: c(0x2563EB24),
            hover_row: c(0x0000000A),
            added_line: c(0x1A7F371E),
            deleted_line: c(0xCF222E1E),
            added_word: c(0x1A7F3748),
            deleted_word: c(0xCF222E48),
            success: c(0x1A7F37FF),
            warning: c(0xBF8700FF),
            danger: c(0xCF222EFF),
            merged: c(0x8250DFFF),
            overlay: c(0x1F232866),
            code_bg: c(0xFFFFFFF0),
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
        color.a = if self.is_dark { 0.24 } else { 0.16 };
        color
    }
}

/// Native OS sans-serif UI font so controls match macOS / Windows look and feel.
pub fn ui_font() -> &'static str {
    if cfg!(target_os = "macos") {
        ".AppleSystemUIFont"
    } else if cfg!(target_os = "windows") {
        "Segoe UI"
    } else {
        "sans-serif"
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

/// Platform-native primary keyboard shortcut label (`⌘P` on macOS, `Ctrl+P` elsewhere).
pub fn shortcut(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("⌘{key}")
    } else {
        format!("Ctrl+{key}")
    }
}

pub fn hex_to_hsla(hex: u32) -> Hsla {
    rgba((hex << 8) | 0xFF).into()
}
