//! `Settings` shared through GPUI's global state.

use atlas_core::settings::Settings;
use gpui::{App, Global};

pub struct SettingsGlobal(pub Settings);

impl Global for SettingsGlobal {}

/// Mutates the settings, persists them and redraws every window.
pub fn update_settings(cx: &mut App, change: impl FnOnce(&mut Settings)) {
    let mut settings = cx.global::<SettingsGlobal>().0.clone();
    change(&mut settings);
    if let Err(error) = settings.save() {
        log::warn!("cannot save settings: {error}");
    }
    crate::theme::apply_fonts(&settings);
    cx.set_global(SettingsGlobal(settings));
    cx.refresh_windows();
}
