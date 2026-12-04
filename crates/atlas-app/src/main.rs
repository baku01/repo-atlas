//! Repo Atlas — explore remote GitHub and GitLab repositories without cloning them.

#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod app;
mod ascii_birds;
mod avatar_cache;
mod file_icons;
mod platform_icon;
mod repo;
mod repo_view;
mod scrollbar;
mod settings_global;
mod task;
mod text_input;
mod theme;
mod ui;

use std::sync::{Arc, mpsc};
use std::time::Duration;

use atlas_core::http::Http;
use atlas_core::settings::Settings;
use gpui::{
    App, Bounds, TitlebarOptions, WindowBackgroundAppearance, WindowBounds, WindowOptions, point,
    prelude::*, px, size,
};

use crate::app::{APP_NAME, AtlasApp, Quit};
use crate::avatar_cache::AvatarCache;
use crate::settings_global::SettingsGlobal;

fn main() {
    atlas_core::update::cleanup_stale();
    let settings = Settings::load();
    theme::apply_fonts(&settings);

    // Addresses passed on the command line (`repo-atlas https://github.com/o/r`).
    let (sender, receiver) = mpsc::channel::<String>();
    for argument in std::env::args().skip(1).filter(|a| !a.starts_with('-')) {
        let _ = sender.send(argument);
    }

    let application = gpui_platform::application().with_assets(file_icons::AtlasAssets);
    {
        // `repo-atlas://open?url=…` links delivered by the OS while the app runs.
        let sender = sender.clone();
        application.on_open_urls(move |urls| {
            for url in urls {
                let _ = sender.send(url);
            }
        });
    }

    application.run(move |cx: &mut App| {
        platform_icon::init();
        let http = Arc::new(Http::new(concat!("repo-atlas/", env!("CARGO_PKG_VERSION"))));
        cx.set_global(AvatarCache::new(Arc::clone(&http)));
        cx.set_global(SettingsGlobal(settings));
        app::apply_theme(cx);
        text_input::bind_keys(cx);
        app::bind_keys(cx);
        app::set_menus(cx);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1400.), px(880.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_background: if cfg!(target_os = "macos") {
                WindowBackgroundAppearance::Blurred
            } else if cfg!(target_os = "windows") {
                WindowBackgroundAppearance::MicaBackdrop
            } else {
                WindowBackgroundAppearance::Opaque
            },
            titlebar: Some(TitlebarOptions {
                title: Some(APP_NAME.into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(14.), px(14.))),
            }),
            window_min_size: Some(size(px(900.), px(560.))),
            app_id: Some("com.repoatlas.app".to_string()),
            ..Default::default()
        };
        let window = cx
            .open_window(options, move |window, cx| {
                cx.new(|cx| AtlasApp::new(Arc::clone(&http), window, cx))
            })
            .expect("failed to open the main window");

        // Feeds addresses from the command line / OS into the running window.
        cx.spawn(async move |cx| {
            loop {
                while let Ok(address) = receiver.try_recv() {
                    window
                        .update(cx, |app, window, cx| {
                            app.open_repo(&address, window, cx);
                            window.activate_window();
                        })
                        .ok();
                }
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
            }
        })
        .detach();
        cx.activate(true);
    });
}
