//! Repo Atlas — explore remote GitHub and GitLab repositories without cloning them.

#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod app;
mod platform_icon;
mod repo;
mod repo_view;
mod settings_global;
mod task;
mod text_input;
mod theme;
mod ui;

use std::sync::mpsc;
use std::time::Duration;

use atlas_core::settings::Settings;
use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};

use crate::app::{APP_NAME, AtlasApp, Quit};
use crate::settings_global::SettingsGlobal;

fn main() {
    atlas_core::update::cleanup_stale();
    let settings = Settings::load();

    // Addresses passed on the command line (`repo-atlas https://github.com/o/r`).
    let (sender, receiver) = mpsc::channel::<String>();
    for argument in std::env::args().skip(1).filter(|a| !a.starts_with('-')) {
        let _ = sender.send(argument);
    }

    let application = gpui_platform::application();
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

        let bounds = Bounds::centered(None, size(px(1360.), px(860.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(APP_NAME.into()),
                ..Default::default()
            }),
            window_min_size: Some(size(px(900.), px(560.))),
            app_id: Some("com.repoatlas.app".to_string()),
            ..Default::default()
        };
        let window = cx
            .open_window(options, |window, cx| cx.new(|cx| AtlasApp::new(window, cx)))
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
