//! Root view: tab bar, home screen, settings dialog and the auto-update banner.

use std::sync::Arc;
use std::time::Duration;

use atlas_core::http::Http;
use atlas_core::provider;
use atlas_core::settings::{ThemeChoice, UpdateMode, updates_dir};
use atlas_core::update::{self, Relaunch, ReleaseInfo, UpdateConfig};
use atlas_core::url::{self, KnownHost, ProviderKind};
use atlas_core::util;
use gpui::{
    AnyElement, App, ClickEvent, Context, Entity, FocusHandle, Focusable, FontWeight, KeyBinding,
    KeyDownEvent, Menu, MenuItem, MouseButton, SystemMenuType, Window, actions, div, prelude::*,
    px, transparent_black,
};

use crate::repo::RepoView;
use crate::settings_global::{SettingsGlobal, update_settings};
use crate::task::run_async;
use crate::text_input::{InputEvent, TextInput};
use crate::theme::Theme;
use crate::ui::{self, secondary};

actions!(
    atlas,
    [
        NewTab,
        CloseTab,
        NextTab,
        PreviousTab,
        OpenSettings,
        FindFile,
        RefreshRepo,
        FocusFilter,
        CheckUpdates,
        Quit,
    ]
);

pub const APP_NAME: &str = "Repo Atlas";
const MAX_RESTORED_TABS: usize = 6;
const UPDATE_INTERVAL: Duration = Duration::from_secs(4 * 3600);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(secondary("cmd-t", "ctrl-t"), NewTab, None),
        KeyBinding::new(secondary("cmd-w", "ctrl-w"), CloseTab, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, None),
        KeyBinding::new(secondary("cmd-,", "ctrl-,"), OpenSettings, None),
        KeyBinding::new(secondary("cmd-p", "ctrl-p"), FindFile, None),
        KeyBinding::new(secondary("cmd-r", "ctrl-r"), RefreshRepo, None),
        KeyBinding::new(secondary("cmd-f", "ctrl-f"), FocusFilter, None),
        KeyBinding::new(secondary("cmd-q", "ctrl-q"), Quit, None),
    ]);
}

pub fn set_menus(cx: &mut App) {
    cx.set_menus([
        Menu::new(APP_NAME).items([
            MenuItem::action("Settings…", OpenSettings),
            MenuItem::action("Check for Updates…", CheckUpdates),
            MenuItem::separator(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action("Quit", Quit),
        ]),
        Menu::new("File").items([
            MenuItem::action("New Tab", NewTab),
            MenuItem::action("Close Tab", CloseTab),
            MenuItem::separator(),
            MenuItem::action("Find File…", FindFile),
            MenuItem::action("Refresh", RefreshRepo),
        ]),
    ]);
}

pub fn apply_theme(cx: &mut App) {
    let choice = cx.global::<SettingsGlobal>().0.theme;
    cx.set_global(Theme::from_choice(choice));
}

struct TabEntry {
    key: String,
    title: String,
    view: Entity<RepoView>,
}

#[derive(Clone)]
enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    Available(Box<UpdateConfig>, Box<ReleaseInfo>),
    Working(String),
    Installed(String, Relaunch),
    Failed(String),
}

pub struct AtlasApp {
    focus_handle: FocusHandle,
    http: Arc<Http>,
    tabs: Vec<TabEntry>,
    /// `None` shows the home screen.
    active: Option<usize>,
    url_input: Entity<TextInput>,
    home_error: Option<String>,
    settings_open: bool,
    github_token: Entity<TextInput>,
    gitlab_token: Entity<TextInput>,
    host_input: Entity<TextInput>,
    host_token: Entity<TextInput>,
    host_kind: ProviderKind,
    settings_note: Option<String>,
    update: UpdateState,
    update_hidden: bool,
    last_title: String,
    _subscriptions: Vec<gpui::Subscription>,
}

impl AtlasApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let url_input = cx.new(|cx| {
            TextInput::new("https://github.com/owner/name  or  owner/name", cx).clearable(true)
        });
        let github_token = cx.new(|cx| {
            TextInput::new("github.com access token (optional)", cx)
                .masked(true)
                .clearable(true)
        });
        let gitlab_token = cx.new(|cx| {
            TextInput::new("gitlab.com access token (optional)", cx)
                .masked(true)
                .clearable(true)
        });
        let host_input = cx.new(|cx| {
            TextInput::new("self-hosted host, e.g. gitlab.example.org", cx).clearable(true)
        });
        let host_token = cx.new(|cx| {
            TextInput::new("token for that host (optional)", cx)
                .masked(true)
                .clearable(true)
        });
        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe_in(
            &url_input,
            window,
            |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::Submit => {
                    let text = input.read(cx).text();
                    this.open_repo(&text, window, cx);
                }
                InputEvent::Changed => {
                    if this.home_error.is_some() {
                        this.home_error = None;
                        cx.notify();
                    }
                }
                InputEvent::Cancel => {}
            },
        ));
        for input in [&github_token, &gitlab_token, &host_input, &host_token] {
            subscriptions.push(cx.subscribe_in(
                input,
                window,
                |this, _input, event: &InputEvent, window, cx| match event {
                    InputEvent::Cancel => {
                        if this.settings_open {
                            this.close_settings(window, cx);
                        }
                    }
                    InputEvent::Submit => {
                        if this.settings_open {
                            this.save_settings(cx);
                        }
                    }
                    InputEvent::Changed => {}
                },
            ));
        }
        let focus_handle = cx.focus_handle();
        let mut app = AtlasApp {
            focus_handle,
            http: Arc::new(Http::new(concat!("repo-atlas/", env!("CARGO_PKG_VERSION")))),
            tabs: Vec::new(),
            active: None,
            url_input,
            home_error: None,
            settings_open: false,
            github_token,
            gitlab_token,
            host_input,
            host_token,
            host_kind: ProviderKind::GitLab,
            settings_note: None,
            update: UpdateState::Idle,
            update_hidden: false,
            last_title: String::new(),
            _subscriptions: subscriptions,
        };
        let restore = cx.global::<SettingsGlobal>().0.open_tabs.clone();
        for address in restore.iter().take(MAX_RESTORED_TABS) {
            let _ = app.open_repo_quiet(address, window, cx);
        }
        if !app.tabs.is_empty() {
            app.active = Some(0);
        }
        app.start_update_loop(cx);
        let handle = app.url_input.focus_handle(cx);
        if app.tabs.is_empty() {
            handle.focus(window, cx);
        } else {
            app.focus_content(window, cx);
        }
        app
    }

    // ---- tabs ----------------------------------------------------------------------------------

    fn persist_tabs(&self, cx: &mut Context<Self>) {
        let urls: Vec<String> = self.tabs.iter().map(|t| t.key.clone()).collect();
        update_settings(cx, |s| s.open_tabs = urls);
    }

    /// Opens a repository without touching the home screen error line. Returns the tab index.
    fn open_repo_quiet(
        &mut self,
        input: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<usize, String> {
        let settings = cx.global::<SettingsGlobal>().0.clone();
        let parsed = url::parse(input, &settings.hosts).map_err(|e| e.to_string())?;
        let key = parsed.repo.web_url();
        if let Some(index) = self
            .tabs
            .iter()
            .position(|t| t.key.eq_ignore_ascii_case(&key))
        {
            return Ok(index);
        }
        let token = settings.token_for(&parsed.repo.host, parsed.repo.kind);
        let provider = provider::connect(parsed.repo.clone(), token, self.http.clone());
        let title = parsed.repo.display();
        let repo = parsed.repo.clone();
        let target = parsed.target.clone();
        let view = cx.new(|cx| RepoView::new(repo, provider, target, window, cx));
        self.tabs.push(TabEntry {
            key: key.clone(),
            title: title.clone(),
            view,
        });
        let now = util::now_epoch();
        update_settings(cx, |s| s.add_recent(&key, &title, now));
        Ok(self.tabs.len() - 1)
    }

    pub fn open_repo(&mut self, input: &str, window: &mut Window, cx: &mut Context<Self>) {
        match self.open_repo_quiet(input, window, cx) {
            Ok(index) => {
                self.home_error = None;
                self.active = Some(index);
                self.url_input.update(cx, |i, cx| i.set_text("", cx));
                self.persist_tabs(cx);
                self.focus_content(window, cx);
            }
            Err(message) => self.home_error = Some(message),
        }
        cx.notify();
    }

    fn select_tab(&mut self, active: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.active = active;
        match active {
            None => {
                let handle = self.url_input.focus_handle(cx);
                handle.focus(window, cx);
            }
            Some(_) => self.focus_content(window, cx),
        }
        cx.notify();
    }

    /// Focuses the active repository view (so its arrow-key navigation receives key events), or
    /// the root when the home screen is shown.
    fn focus_content(&self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = match self.active.and_then(|i| self.tabs.get(i)) {
            Some(tab) => tab.view.read(cx).focus_handle.clone(),
            None => self.focus_handle.clone(),
        };
        handle.focus(window, cx);
    }

    fn close_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        self.tabs.remove(index);
        self.active = match self.active {
            _ if self.tabs.is_empty() => None,
            Some(a) if a > index => Some(a - 1),
            Some(a) if a == index => Some(index.min(self.tabs.len() - 1)),
            other => other,
        };
        self.persist_tabs(cx);
        let active = self.active;
        self.select_tab(active, window, cx);
    }

    fn active_view(&self) -> Option<Entity<RepoView>> {
        self.active
            .and_then(|i| self.tabs.get(i))
            .map(|t| t.view.clone())
    }

    fn step_tab(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let total = self.tabs.len() as isize + 1;
        let current = self.active.map(|a| a as isize + 1).unwrap_or(0);
        let next = (current + delta).rem_euclid(total);
        let active = if next == 0 {
            None
        } else {
            Some(next as usize - 1)
        };
        self.select_tab(active, window, cx);
    }

    // ---- updates -----------------------------------------------------------------------------------

    fn start_update_loop(&mut self, cx: &mut Context<Self>) {
        if UpdateConfig::from_build().is_none() {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            loop {
                let alive = this
                    .update(cx, |this, cx| this.check_updates(false, cx))
                    .is_ok();
                if !alive {
                    break;
                }
                cx.background_executor().timer(UPDATE_INTERVAL).await;
            }
        })
        .detach();
    }

    fn check_updates(&mut self, manual: bool, cx: &mut Context<Self>) {
        let mode = cx.global::<SettingsGlobal>().0.update_mode;
        if !manual && mode == UpdateMode::Off {
            return;
        }
        if matches!(
            self.update,
            UpdateState::Checking | UpdateState::Working(_) | UpdateState::Installed(..)
        ) {
            return;
        }
        let Some(config) = UpdateConfig::from_build() else {
            if manual {
                self.update = UpdateState::Failed(
                    "This build has no update channel (built without ATLAS_UPDATE_REPO)."
                        .to_string(),
                );
                self.update_hidden = false;
                cx.notify();
            }
            return;
        };
        self.update = UpdateState::Checking;
        self.update_hidden = !manual;
        cx.notify();
        let job_config = config.clone();
        run_async(
            cx,
            move || update::check(&job_config),
            move |this, result, cx| {
                let now = util::now_epoch();
                update_settings(cx, |s| s.last_update_check = now);
                match result {
                    Ok(Some(release)) => {
                        if mode == UpdateMode::Auto || manual {
                            this.install_update(config, release, cx);
                        } else {
                            this.update_hidden = false;
                            this.update =
                                UpdateState::Available(Box::new(config), Box::new(release));
                        }
                    }
                    Ok(None) => {
                        this.update = if manual {
                            UpdateState::UpToDate
                        } else {
                            UpdateState::Idle
                        };
                    }
                    Err(error) => {
                        log::warn!("update check failed: {error}");
                        this.update = if manual {
                            UpdateState::Failed(error.to_string())
                        } else {
                            UpdateState::Idle
                        };
                    }
                }
                cx.notify();
            },
        );
    }

    fn install_update(
        &mut self,
        config: UpdateConfig,
        release: ReleaseInfo,
        cx: &mut Context<Self>,
    ) {
        let version = release.version.to_string();
        self.update_hidden = false;
        self.update = UpdateState::Working(format!("Downloading version {version}…"));
        cx.notify();
        let page = release.html_url.clone();
        run_async(
            cx,
            move || {
                let archive = update::download(&config, &release, &updates_dir())?;
                update::install(&archive)
            },
            move |this, result, cx| {
                this.update = match result {
                    Ok(relaunch) => UpdateState::Installed(version, relaunch),
                    Err(error) => UpdateState::Failed(format!(
                        "Update failed: {error}. You can download it manually from {page}"
                    )),
                };
                cx.notify();
            },
        );
    }

    // ---- settings ------------------------------------------------------------------------------------

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = cx.global::<SettingsGlobal>().0.clone();
        let github = settings
            .tokens
            .get("github.com")
            .cloned()
            .unwrap_or_default();
        let gitlab = settings
            .tokens
            .get("gitlab.com")
            .cloned()
            .unwrap_or_default();
        self.github_token
            .update(cx, |i, cx| i.set_text(&github, cx));
        self.gitlab_token
            .update(cx, |i, cx| i.set_text(&gitlab, cx));
        self.host_input.update(cx, |i, cx| i.set_text("", cx));
        self.host_token.update(cx, |i, cx| i.set_text("", cx));
        self.settings_note = None;
        self.settings_open = true;
        let handle = self.github_token.focus_handle(cx);
        handle.focus(window, cx);
        cx.notify();
    }

    fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_open = false;
        let active = self.active;
        self.select_tab(active, window, cx);
    }

    fn save_settings(&mut self, cx: &mut Context<Self>) {
        let github = self.github_token.read(cx).text();
        let gitlab = self.gitlab_token.read(cx).text();
        let host = self.host_input.read(cx).text().trim().to_lowercase();
        let host_token = self.host_token.read(cx).text();
        let kind = self.host_kind;
        let mut note = String::from(
            "Saved. Tokens apply to repositories opened from now on (reopen open tabs).",
        );
        if !host.is_empty() && (host.contains('/') || host.contains(' ')) {
            note = "Host must be a bare host name such as gitlab.example.org.".to_string();
        } else {
            update_settings(cx, |s| {
                s.set_token("github.com", &github);
                s.set_token("gitlab.com", &gitlab);
                if !host.is_empty() {
                    s.hosts.retain(|h| h.host != host);
                    s.hosts.push(KnownHost {
                        host: host.clone(),
                        kind,
                    });
                    s.set_token(&host, &host_token);
                }
            });
            self.host_input.update(cx, |i, cx| i.set_text("", cx));
            self.host_token.update(cx, |i, cx| i.set_text("", cx));
        }
        self.settings_note = Some(note);
        cx.notify();
    }

    // ---- rendering ---------------------------------------------------------------------------------------

    fn render_tab_bar(&self, t: &Theme, cx: &Context<Self>) -> AnyElement {
        let hover_bg = t.toolbar_hover;
        let text_color = t.text;
        let danger = t.danger;
        let tab_base = |active: bool| {
            div()
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .h(px(30.))
                .px(px(12.))
                .rounded_t(px(6.))
                .border_t_1()
                .border_l_1()
                .border_r_1()
                .border_color(if active {
                    t.border
                } else {
                    transparent_black()
                })
                .cursor_pointer()
                .text_size(px(12.))
                .font_weight(if active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .bg(if active { t.app_bg } else { t.panel_bg })
                .text_color(if active { t.text } else { t.text_secondary })
                .overflow_hidden()
                .when(active, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .right_0()
                            .h(px(2.))
                            .bg(t.accent),
                    )
                })
                .when(!active, |d| {
                    d.hover(move |s| s.bg(hover_bg).text_color(text_color))
                })
        };
        let mut tabs_strip = div()
            .id("tabs-scroll")
            .flex()
            .flex_shrink_1()
            .min_w(px(0.))
            .items_end()
            .gap(px(2.))
            .overflow_x_scroll();
        tabs_strip =
            tabs_strip.child(
                tab_base(self.active.is_none())
                    .id("tab-home")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.select_tab(None, window, cx)
                    }))
                    .child("Home"),
            );
        for (index, tab) in self.tabs.iter().enumerate() {
            let active = self.active == Some(index);
            tabs_strip = tabs_strip.child(
                tab_base(active)
                    .id(("tab", index))
                    .max_w(px(240.))
                    .pr(px(6.))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.select_tab(Some(index), window, cx)
                    }))
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.close_tab(index, window, cx);
                        }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .child(tab.title.clone()),
                    )
                    .child(
                        div()
                            .id(("tab-close", index))
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(18.))
                            .rounded(px(4.))
                            .text_size(px(13.))
                            .text_color(t.text_secondary)
                            .tooltip(ui::tooltip("Close tab"))
                            .hover(move |s| s.bg(danger.opacity(0.2)).text_color(danger))
                            .active(move |s| s.bg(danger.opacity(0.3)).text_color(danger))
                            .child("×")
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                this.close_tab(index, window, cx);
                            })),
                    ),
            );
        }
        div()
            .flex()
            .flex_none()
            .items_end()
            .h(px(36.))
            .px(px(6.))
            .gap(px(4.))
            .bg(t.panel_bg)
            .border_b_1()
            .border_color(t.border)
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w(px(0.))
                    .items_end()
                    .gap(px(4.))
                    .overflow_hidden()
                    .child(tabs_strip)
                    .child(
                        ui::ghost_button("tab-new", "+", t)
                            .h(px(24.))
                            .w(px(24.))
                            .px(px(0.))
                            .mb(px(4.))
                            .tooltip(ui::tooltip("New tab (Cmd/Ctrl+T)"))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.select_tab(None, window, cx)
                            })),
                    ),
            )
            .child(
                ui::ghost_button("open-settings", "Settings", t)
                    .h(px(24.))
                    .mb(px(4.))
                    .tooltip(ui::tooltip("Settings (Cmd/Ctrl+,)"))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.open_settings(window, cx)
                    })),
            )
            .into_any_element()
    }

    fn render_update_banner(&self, t: &Theme, cx: &Context<Self>) -> Option<AnyElement> {
        if self.update_hidden {
            return None;
        }
        let row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .h(px(34.))
            .px(px(12.))
            .border_b_1()
            .border_color(t.border)
            .overflow_hidden()
            .text_size(px(12.))
            .text_color(t.text);
        let msg = |text: String| div().flex_1().min_w(px(0.)).truncate().child(text);
        let dismiss = || {
            ui::ghost_button("update-dismiss", "Dismiss", t)
                .h(px(24.))
                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                    this.update = UpdateState::Idle;
                    cx.notify();
                }))
        };
        match &self.update {
            UpdateState::Idle => None,
            UpdateState::Checking => Some(
                row.bg(t.panel_raised)
                    .child(msg("Checking for updates…".to_string()))
                    .into_any_element(),
            ),
            UpdateState::UpToDate => Some(
                row.bg(t.panel_raised)
                    .child(msg(format!(
                        "{APP_NAME} is up to date (version {}).",
                        env!("CARGO_PKG_VERSION")
                    )))
                    .child(dismiss())
                    .into_any_element(),
            ),
            UpdateState::Available(config, release) => {
                let (config, release) = ((**config).clone(), (**release).clone());
                Some(
                    row.bg(t.accent_soft)
                        .child(msg(format!("Version {} is available.", release.version)))
                        .child(
                            ui::primary_button("update-install", "Install update", t)
                                .h(px(24.))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                    this.install_update(config.clone(), release.clone(), cx);
                                })),
                        )
                        .child(dismiss())
                        .into_any_element(),
                )
            }
            UpdateState::Working(message) => Some(
                row.bg(t.accent_soft)
                    .child(msg(message.clone()))
                    .into_any_element(),
            ),
            UpdateState::Installed(version, relaunch) => {
                let relaunch = relaunch.clone();
                Some(
                    row.bg(t.success.opacity(0.22))
                        .child(msg(format!(
                            "Version {version} was installed. Restart to finish updating."
                        )))
                        .child(
                            ui::primary_button("update-restart", "Restart now", t)
                                .h(px(24.))
                                .on_click(
                                    cx.listener(move |_this, _: &ClickEvent, _window, cx| {
                                        match update::relaunch(&relaunch) {
                                            Ok(()) => cx.quit(),
                                            Err(error) => log::error!("restart failed: {error}"),
                                        }
                                    }),
                                ),
                        )
                        .child(dismiss())
                        .into_any_element(),
                )
            }
            UpdateState::Failed(message) => Some(
                row.bg(t.danger.opacity(0.22))
                    .child(msg(message.clone()))
                    .child(dismiss())
                    .into_any_element(),
            ),
        }
    }

    fn repo_link(
        &self,
        id: (&'static str, usize),
        url: String,
        title: String,
        remove_kind: Option<&'static str>,
        t: &Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let hover = t.hover_row;
        let selected = t.selected_row;
        let danger = t.danger;
        let lower = url.to_ascii_lowercase();
        let (host_label, host_bg, host_fg) = if lower.contains("gitlab") {
            ("GitLab", t.warning.opacity(0.18), t.warning)
        } else if lower.contains("github") || !lower.contains("://") {
            ("GitHub", t.accent_soft, t.text_accent)
        } else {
            ("Git", t.panel_top, t.text_secondary)
        };
        let remove_url = url.clone();
        div()
            .id(id)
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(32.))
            .px(px(8.))
            .rounded(px(5.))
            .overflow_hidden()
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(selected))
            .on_click(
                cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.open_repo(&url, window, cx)
                }),
            )
            .child(ui::chip(host_label, host_bg, host_fg))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(13.))
                    .text_color(t.text)
                    .child(title),
            )
            .when_some(remove_kind, |d, kind| {
                let tooltip_text = if kind == "favorite" {
                    "Remove from favorites"
                } else {
                    "Remove from recent"
                };
                d.child(
                    div()
                        .id((
                            if kind == "favorite" {
                                "fav-rm"
                            } else {
                                "rec-rm"
                            },
                            id.1,
                        ))
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(20.))
                        .rounded(px(4.))
                        .text_size(px(13.))
                        .text_color(t.text_disabled)
                        .tooltip(ui::tooltip(tooltip_text))
                        .hover(move |s| s.bg(danger.opacity(0.18)).text_color(danger))
                        .active(move |s| s.bg(danger.opacity(0.28)).text_color(danger))
                        .child("×")
                        .on_click(cx.listener(move |_this, _: &ClickEvent, _window, cx| {
                            cx.stop_propagation();
                            let target = remove_url.clone();
                            update_settings(cx, |s| {
                                if kind == "favorite" {
                                    s.favorites.retain(|f| !f.eq_ignore_ascii_case(&target));
                                } else {
                                    s.recent.retain(|r| !r.url.eq_ignore_ascii_case(&target));
                                }
                            });
                        })),
                )
            })
            .into_any_element()
    }

    fn render_home(&self, t: &Theme, cx: &Context<Self>) -> AnyElement {
        let settings = &cx.global::<SettingsGlobal>().0;
        let card = || {
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .p(px(5.))
                .rounded(px(8.))
                .bg(t.panel_bg)
                .border_1()
                .border_color(t.border_subtle)
        };
        let mut recent = card();
        for (ix, item) in settings.recent.iter().take(10).enumerate() {
            recent = recent.child(self.repo_link(
                ("recent", ix),
                item.url.clone(),
                item.title.clone(),
                Some("recent"),
                t,
                cx,
            ));
        }
        let mut favorites = card();
        for (ix, url) in settings.favorites.iter().enumerate() {
            let title = url
                .split_once("://")
                .map(|(_, r)| r)
                .unwrap_or(url)
                .to_string();
            favorites = favorites.child(self.repo_link(
                ("favorite", ix),
                url.clone(),
                title,
                Some("favorite"),
                t,
                cx,
            ));
        }
        let mut examples = card();
        for (ix, example) in [
            "zed-industries/zed",
            "rust-lang/rust",
            "https://gitlab.com/gitlab-org/gitlab-foss",
        ]
        .iter()
        .enumerate()
        {
            examples = examples.child(self.repo_link(
                ("example", ix),
                example.to_string(),
                example.to_string(),
                None,
                t,
                cx,
            ));
        }
        let section = |label: &str| {
            div()
                .mt(px(20.))
                .mb(px(6.))
                .px(px(2.))
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.text_secondary)
                .child(label.to_string())
        };
        div()
            .id("home-scroll")
            .flex()
            .flex_1()
            .min_h(px(0.))
            .justify_center()
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .max_w(px(680.))
                    .px(px(24.))
                    .py(px(40.))
                    .child(
                        div()
                            .text_size(px(26.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(t.text)
                            .child(APP_NAME),
                    )
                    .child(
                        div()
                            .mt(px(4.))
                            .text_size(px(13.))
                            .line_height(px(19.))
                            .text_color(t.text_secondary)
                            .child("Explore any GitHub or GitLab repository without cloning it."),
                    )
                    .child(
                        div()
                            .mt(px(20.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().flex_1().min_w(px(0.)).child(self.url_input.clone()))
                            .child(ui::primary_button("home-open", "Open", t).on_click(
                                cx.listener(|this, _: &ClickEvent, window, cx| {
                                    let text = this.url_input.read(cx).text();
                                    this.open_repo(&text, window, cx);
                                }),
                            )),
                    )
                    .when_some(self.home_error.clone(), |d, message| {
                        d.child(
                            div()
                                .mt(px(10.))
                                .px(px(10.))
                                .py(px(8.))
                                .rounded(px(6.))
                                .bg(t.danger.opacity(0.14))
                                .border_1()
                                .border_color(t.danger.opacity(0.35))
                                .text_size(px(12.))
                                .line_height(px(17.))
                                .text_color(t.danger)
                                .child(message),
                        )
                    })
                    .child(
                        div()
                            .mt(px(8.))
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .text_color(t.text_disabled)
                            .child("Accepts web URLs (…/tree/branch/path, …/commit/sha, …/pull/1), git@ and ssh:// addresses, `git clone` lines and owner/name."),
                    )
                    .when(!settings.favorites.is_empty(), |d| {
                        d.child(section("FAVORITES")).child(favorites)
                    })
                    .when(!settings.recent.is_empty(), |d| {
                        d.child(section("RECENT")).child(recent)
                    })
                    .child(section("TRY IT"))
                    .child(examples),
            )
            .into_any_element()
    }

    fn setting_row(&self, label: &str, t: &Theme, control: impl IntoElement) -> AnyElement {
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(
                div()
                    .flex_none()
                    .w(px(140.))
                    .text_size(px(12.))
                    .text_color(t.text_secondary)
                    .child(label.to_string()),
            )
            .child(div().flex().flex_1().min_w(px(0.)).child(control))
            .into_any_element()
    }

    fn render_settings(&self, t: &Theme, cx: &Context<Self>) -> AnyElement {
        let settings = cx.global::<SettingsGlobal>().0.clone();
        let theme_row = div()
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .child(
                ui::toggle_button("theme-dark", "Dark", settings.theme == ThemeChoice::Dark, t)
                    .on_click(cx.listener(|_this, _: &ClickEvent, _window, cx| {
                        update_settings(cx, |s| s.theme = ThemeChoice::Dark);
                        apply_theme(cx);
                    })),
            )
            .child(
                ui::toggle_button(
                    "theme-light",
                    "Light",
                    settings.theme == ThemeChoice::Light,
                    t,
                )
                .on_click(cx.listener(|_this, _: &ClickEvent, _window, cx| {
                    update_settings(cx, |s| s.theme = ThemeChoice::Light);
                    apply_theme(cx);
                })),
            );
        let mut update_row = div().flex().flex_wrap().gap(px(6.));
        for (id, label, mode) in [
            ("upd-auto", "Automatic", UpdateMode::Auto),
            ("upd-notify", "Notify only", UpdateMode::Notify),
            ("upd-off", "Off", UpdateMode::Off),
        ] {
            update_row = update_row.child(
                ui::toggle_button(id, label, settings.update_mode == mode, t).on_click(
                    cx.listener(move |_this, _: &ClickEvent, _window, cx| {
                        update_settings(cx, |s| s.update_mode = mode);
                    }),
                ),
            );
        }
        update_row = update_row.child(ui::button("upd-check", "Check now", t).on_click(
            cx.listener(|this, _: &ClickEvent, _window, cx| this.check_updates(true, cx)),
        ));
        let mut size_row = div().flex().flex_wrap().gap(px(6.));
        for (id, label, value) in [("page-50", "50", 50u32), ("page-100", "100", 100)] {
            size_row = size_row.child(
                ui::toggle_button(id, label, settings.graph_page_size == value, t).on_click(
                    cx.listener(move |_this, _: &ClickEvent, _window, cx| {
                        update_settings(cx, |s| s.graph_page_size = value);
                    }),
                ),
            );
        }
        let font_row = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                ui::button("font-minus", "−", t)
                    .w(px(28.))
                    .px(px(0.))
                    .tooltip(ui::tooltip("Decrease font size"))
                    .on_click(cx.listener(|_this, _: &ClickEvent, _window, cx| {
                        update_settings(cx, |s| {
                            s.code_font_size = (s.code_font_size - 1.0).max(9.0)
                        });
                    })),
            )
            .child(
                div()
                    .w(px(44.))
                    .text_center()
                    .text_size(px(12.))
                    .text_color(t.text)
                    .child(format!("{:.0} px", settings.code_font_size)),
            )
            .child(
                ui::button("font-plus", "+", t)
                    .w(px(28.))
                    .px(px(0.))
                    .tooltip(ui::tooltip("Increase font size"))
                    .on_click(cx.listener(|_this, _: &ClickEvent, _window, cx| {
                        update_settings(cx, |s| {
                            s.code_font_size = (s.code_font_size + 1.0).min(24.0)
                        });
                    })),
            );
        let kind_row = div()
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .child(
                ui::toggle_button(
                    "kind-gitlab",
                    "GitLab",
                    self.host_kind == ProviderKind::GitLab,
                    t,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                    this.host_kind = ProviderKind::GitLab;
                    cx.notify();
                })),
            )
            .child(
                ui::toggle_button(
                    "kind-github",
                    "GitHub Enterprise",
                    self.host_kind == ProviderKind::GitHub,
                    t,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                    this.host_kind = ProviderKind::GitHub;
                    cx.notify();
                })),
            );
        let mut hosts = div().flex().flex_col().gap(px(4.));
        for (ix, host) in settings.hosts.iter().enumerate() {
            let name = host.host.clone();
            hosts = hosts.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .bg(t.panel_bg)
                    .border_1()
                    .border_color(t.border_subtle)
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(12.))
                            .text_color(t.text)
                            .child(host.host.clone()),
                    )
                    .child(ui::chip(host.kind.label(), t.panel_top, t.text_secondary))
                    .child(
                        ui::danger_ghost_button(("host-remove", ix), "Remove", t).on_click(
                            cx.listener(move |_this, _: &ClickEvent, _window, cx| {
                                let name = name.clone();
                                update_settings(cx, |s| {
                                    s.hosts.retain(|h| h.host != name);
                                    s.tokens.remove(&name);
                                });
                            }),
                        ),
                    ),
            );
        }
        let body = div()
            .id("settings-body")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .gap(px(12.))
            .p(px(18.))
            .child(self.setting_row("Theme", t, theme_row))
            .child(self.setting_row("Code font size", t, font_row))
            .child(self.setting_row("Commits per page", t, size_row))
            .child(self.setting_row("Updates", t, update_row))
            .child(ui::separator_h(t))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text)
                    .child("Access tokens"),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .line_height(px(16.))
                    .text_color(t.text_secondary)
                    .child("Optional. Needed for private repositories and higher API limits (GitHub: fine-grained token with read-only Contents, Metadata, Pull requests, Issues; GitLab: read_api). Stored locally in settings.json; GITHUB_TOKEN / GITLAB_TOKEN environment variables are also honored."),
            )
            .child(self.setting_row(
                "github.com",
                t,
                div().flex_1().min_w(px(0.)).child(self.github_token.clone()),
            ))
            .child(self.setting_row(
                "gitlab.com",
                t,
                div().flex_1().min_w(px(0.)).child(self.gitlab_token.clone()),
            ))
            .child(ui::separator_h(t))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text)
                    .child("Self-hosted servers"),
            )
            .when(!settings.hosts.is_empty(), |d| d.child(hosts))
            .child(self.setting_row(
                "Host",
                t,
                div().flex_1().min_w(px(0.)).child(self.host_input.clone()),
            ))
            .child(self.setting_row("Kind", t, kind_row))
            .child(self.setting_row(
                "Token",
                t,
                div().flex_1().min_w(px(0.)).child(self.host_token.clone()),
            ))
            .when_some(self.settings_note.clone(), |d, note| {
                let is_error = note.starts_with("Host must");
                d.child(
                    div()
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(6.))
                        .bg(if is_error {
                            t.danger.opacity(0.14)
                        } else {
                            t.accent_soft
                        })
                        .border_1()
                        .border_color(if is_error {
                            t.danger.opacity(0.35)
                        } else {
                            t.accent.opacity(0.35)
                        })
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .text_color(if is_error { t.danger } else { t.text })
                        .child(note),
                )
            });
        div()
            .id("settings-overlay")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .justify_center()
            .items_center()
            .p(px(24.))
            .bg(t.overlay)
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close_settings(window, cx)),
            )
            .child(
                div()
                    .id("settings-box")
                    .flex()
                    .flex_col()
                    .w_full()
                    .max_w(px(620.))
                    .max_h_full()
                    .overflow_hidden()
                    .rounded(px(10.))
                    .bg(t.panel_raised)
                    .border_1()
                    .border_color(t.border)
                    .shadow_lg()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_between()
                            .px(px(18.))
                            .py(px(12.))
                            .border_b_1()
                            .border_color(t.border_subtle)
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.text)
                                    .child("Settings"),
                            )
                            .child(
                                ui::ghost_button("settings-x", "×", t)
                                    .size(px(26.))
                                    .px(px(0.))
                                    .text_size(px(15.))
                                    .tooltip(ui::tooltip("Close (Esc)"))
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.close_settings(window, cx)
                                    })),
                            ),
                    )
                    .child(body)
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_end()
                            .gap(px(8.))
                            .px(px(18.))
                            .py(px(12.))
                            .border_t_1()
                            .border_color(t.border_subtle)
                            .bg(t.panel_bg)
                            .child(
                                ui::button("settings-close", "Close", t)
                                    .h(px(28.))
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.close_settings(window, cx)
                                    })),
                            )
                            .child(ui::primary_button("settings-save", "Save", t).on_click(
                                cx.listener(|this, _: &ClickEvent, _window, cx| {
                                    this.save_settings(cx)
                                }),
                            )),
                    ),
            )
            .into_any_element()
    }
}

impl Focusable for AtlasApp {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for AtlasApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *cx.global::<Theme>();
        let title = match self.active.and_then(|i| self.tabs.get(i)) {
            Some(tab) => format!("{} — {APP_NAME}", tab.title),
            None => APP_NAME.to_string(),
        };
        if title != self.last_title {
            window.set_window_title(&title);
            self.last_title = title;
        }
        let content = match self.active_view() {
            Some(view) => div()
                .flex()
                .flex_1()
                .min_h(px(0.))
                .child(view)
                .into_any_element(),
            None => self.render_home(&t, cx),
        };
        div()
            .id("atlas-root")
            .key_context("AtlasApp")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.settings_open && event.keystroke.key.as_str() == "escape" {
                    this.close_settings(window, cx);
                }
            }))
            .on_action(
                cx.listener(|this, _: &NewTab, window, cx| this.select_tab(None, window, cx)),
            )
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
                if let Some(index) = this.active {
                    this.close_tab(index, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| this.step_tab(1, window, cx)))
            .on_action(
                cx.listener(|this, _: &PreviousTab, window, cx| this.step_tab(-1, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenSettings, window, cx| this.open_settings(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &CheckUpdates, _window, cx| this.check_updates(true, cx)),
            )
            .on_action(cx.listener(|this, _: &FindFile, window, cx| {
                if let Some(view) = this.active_view() {
                    view.update(cx, |view, cx| view.open_finder(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &RefreshRepo, _window, cx| {
                if let Some(view) = this.active_view() {
                    view.update(cx, |view, cx| view.refresh(cx));
                }
            }))
            .on_action(cx.listener(|this, _: &FocusFilter, window, cx| {
                if let Some(view) = this.active_view() {
                    let handle = view.read(cx).filter_input.focus_handle(cx);
                    handle.focus(window, cx);
                }
            }))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(t.app_bg)
            .text_color(t.text_normal)
            .text_size(px(13.))
            .child(self.render_tab_bar(&t, cx))
            .when_some(self.render_update_banner(&t, cx), |d, banner| {
                d.child(banner)
            })
            .child(content)
            .when(self.settings_open, |d| {
                d.child(self.render_settings(&t, cx))
            })
    }
}
