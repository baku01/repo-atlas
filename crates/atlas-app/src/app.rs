//! Root view: unified translucent titlebar + pill tab bar, modern home screen with
//! authenticated private repository browser, Sign-in / Accounts modal, settings dialog,
//! and auto-update banner.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use atlas_core::ascii_cinema::{self, AsciiScene};
use atlas_core::auth::{self, AccountProfile, AccountRepo, DeviceCode, DevicePoll};
use atlas_core::http::Http;
use atlas_core::provider;
use atlas_core::settings::{ThemeChoice, UpdateMode, updates_dir};
use atlas_core::update::{self, Relaunch, ReleaseInfo, UpdateConfig};
use atlas_core::url::{self, KnownHost, ProviderKind};
use atlas_core::util;
use gpui::{
    Animation, AnimationExt, AnyElement, App, ClickEvent, ClipboardItem, Context, Entity,
    FocusHandle, Focusable, FontWeight, KeyBinding, KeyDownEvent, Menu, MenuItem, MouseButton,
    Rgba, ScrollHandle, ScrollStrategy, SharedString, SystemMenuType, UniformListScrollHandle,
    Window, WindowControlArea, actions, div, ease_out_quint, linear_color_stop, linear_gradient,
    prelude::*, px, transparent_black, uniform_list,
};

use crate::ascii_birds;
use crate::avatar_cache;
use crate::file_icons;
use crate::repo::RepoView;
use crate::scrollbar;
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
        OpenLogin,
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
            MenuItem::action("Accounts / Sign in…", OpenLogin),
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

/// Which font the Settings font picker is choosing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FontTarget {
    Ui,
    Code,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RepoVisibility {
    All,
    Private,
    Public,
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
    // Accounts & private repository browser
    accounts: Vec<AccountProfile>,
    accounts_loading: bool,
    my_repos: Vec<AccountRepo>,
    my_repos_loading: bool,
    my_repos_error: Option<String>,
    my_repos_filter: Entity<TextInput>,
    my_repos_visibility: RepoVisibility,
    // Sign-in / Accounts modal
    login_open: bool,
    login_kind: ProviderKind,
    login_host_input: Entity<TextInput>,
    login_token_input: Entity<TextInput>,
    login_busy: bool,
    login_error: Option<String>,
    login_note: Option<String>,
    login_device: Option<DeviceCode>,
    _device_poll: Option<gpui::Task<()>>,
    // Settings modal
    settings_open: bool,
    github_token: Entity<TextInput>,
    gitlab_token: Entity<TextInput>,
    host_input: Entity<TextInput>,
    host_token: Entity<TextInput>,
    host_kind: ProviderKind,
    settings_note: Option<String>,
    /// Open font picker in Settings (at most one at a time).
    font_picker: Option<FontTarget>,
    font_filter: Entity<TextInput>,
    /// Installed font families, loaded the first time a picker opens.
    font_names: Vec<String>,
    /// Code picker: also list fonts that don't look monospace.
    font_show_all: bool,
    font_scroll: UniformListScrollHandle,
    // Dynamic API ASCII cinema hero
    ascii_scene: Option<Arc<AsciiScene>>,
    ascii_seq: usize,
    ascii_loading: bool,
    /// The last fetch failed (offline / API down): the built-in animation keeps playing.
    ascii_failed: bool,
    home_scroll: ScrollHandle,
    /// Horizontal strip of tabs; children are `[Home, tab 0, tab 1, …]`.
    tabs_scroll: ScrollHandle,
    my_repos_scroll: ScrollHandle,
    login_scroll: ScrollHandle,
    settings_scroll: ScrollHandle,
    ascii_seed: u64,
    // Updates
    update: UpdateState,
    update_hidden: bool,
    last_title: String,
    should_move: bool,
    _subscriptions: Vec<gpui::Subscription>,
}

impl AtlasApp {
    pub fn new(http: Arc<Http>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let url_input = cx.new(|cx| {
            TextInput::new("https://github.com/owner/name  or  owner/name", cx).clearable(true)
        });
        let my_repos_filter =
            cx.new(|cx| TextInput::new("Filter your repositories…", cx).clearable(true));
        let font_filter = cx.new(|cx| TextInput::new("Search fonts…", cx).clearable(true));
        let login_host_input = cx.new(|cx| {
            TextInput::new("Host (optional — leave blank for default)", cx).clearable(true)
        });
        let login_token_input = cx.new(|cx| {
            TextInput::new("Paste your personal access token", cx)
                .masked(true)
                .clearable(true)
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
        subscriptions.push(cx.subscribe_in(
            &my_repos_filter,
            window,
            |_this, _input, event: &InputEvent, _window, cx| {
                if *event == InputEvent::Changed {
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &font_filter,
            window,
            |this, _input, event: &InputEvent, _window, cx| match event {
                InputEvent::Changed => {
                    this.font_scroll.scroll_to_item(0, ScrollStrategy::Top);
                    cx.notify();
                }
                InputEvent::Cancel => {
                    this.font_picker = None;
                    cx.notify();
                }
                // Enter picks the first match of a search (an empty search would just select
                // "System default", silently resetting the font).
                InputEvent::Submit => {
                    let searching = !this.font_filter.read(cx).text().trim().is_empty();
                    if searching
                        && let Some(target) = this.font_picker
                        && let Some(choice) = this.font_choices(target, cx).into_iter().next()
                    {
                        this.pick_font(target, choice, cx);
                    }
                }
            },
        ));
        for input in [&login_host_input, &login_token_input] {
            subscriptions.push(cx.subscribe_in(
                input,
                window,
                |this, _input, event: &InputEvent, window, cx| match event {
                    InputEvent::Cancel => {
                        if this.login_open {
                            this.close_login(window, cx);
                        }
                    }
                    InputEvent::Submit => {
                        if this.login_open {
                            this.submit_login_token(cx);
                        }
                    }
                    InputEvent::Changed => {
                        if this.login_error.is_some() {
                            this.login_error = None;
                            cx.notify();
                        }
                    }
                },
            ));
        }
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
            http,
            tabs: Vec::new(),
            active: None,
            url_input,
            home_error: None,
            accounts: Vec::new(),
            accounts_loading: false,
            my_repos: Vec::new(),
            my_repos_loading: false,
            my_repos_error: None,
            my_repos_filter,
            my_repos_visibility: RepoVisibility::All,
            login_open: false,
            login_kind: ProviderKind::GitHub,
            login_host_input,
            login_token_input,
            login_busy: false,
            login_error: None,
            login_note: None,
            login_device: None,
            _device_poll: None,
            settings_open: false,
            github_token,
            gitlab_token,
            host_input,
            host_token,
            host_kind: ProviderKind::GitLab,
            settings_note: None,
            font_picker: None,
            font_filter,
            font_names: Vec::new(),
            font_show_all: false,
            font_scroll: UniformListScrollHandle::new(),
            ascii_scene: None,
            ascii_seq: 0,
            ascii_loading: false,
            ascii_failed: false,
            home_scroll: ScrollHandle::new(),
            tabs_scroll: ScrollHandle::new(),
            my_repos_scroll: ScrollHandle::new(),
            login_scroll: ScrollHandle::new(),
            settings_scroll: ScrollHandle::new(),
            ascii_seed: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0x42A1_5EED),
            update: UpdateState::Idle,
            update_hidden: false,
            last_title: String::new(),
            should_move: false,
            _subscriptions: subscriptions,
        };

        let restore = cx.global::<SettingsGlobal>().0.open_tabs.clone();
        for address in restore.iter().take(MAX_RESTORED_TABS) {
            let _ = app.open_repo_quiet(address, window, cx);
        }
        if !app.tabs.is_empty() {
            app.active = Some(0);
        }
        app.refresh_accounts(cx);
        app.load_next_ascii_scene(cx);
        app.start_update_loop(cx);
        let handle = app.url_input.focus_handle(cx);
        if app.tabs.is_empty() {
            handle.focus(window, cx);
        } else {
            app.focus_handle.focus(window, cx);
        }
        app
    }

    // ---- dynamic ASCII cinema ------------------------------------------------------------------

    fn load_next_ascii_scene(&mut self, cx: &mut Context<Self>) {
        // One fetch at a time: repeated clicks must not race each other.
        if self.ascii_loading {
            return;
        }
        self.ascii_loading = true;
        self.ascii_seed = self.ascii_seed.wrapping_add(1);
        let seed = self.ascii_seed;
        let http = Arc::clone(&self.http);
        run_async(
            cx,
            move || ascii_cinema::fetch_random_scene(&http, seed),
            |this, result, cx| {
                this.ascii_loading = false;
                this.ascii_failed = result.is_err();
                if let Ok(scene) = result {
                    this.ascii_seq = this.ascii_seq.wrapping_add(1);
                    this.ascii_scene = Some(Arc::new(scene));
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    // ---- accounts & private repositories -------------------------------------------------------

    /// Collects every `(host, kind, token)` pair currently configured via settings or env vars.
    fn configured_credentials(cx: &Context<Self>) -> Vec<(String, ProviderKind, String)> {
        let settings = cx.global::<SettingsGlobal>().0.clone();
        let mut out = Vec::new();
        if let Some(tok) = settings.token_for("github.com", ProviderKind::GitHub) {
            out.push(("github.com".to_string(), ProviderKind::GitHub, tok));
        }
        if let Some(tok) = settings.token_for("gitlab.com", ProviderKind::GitLab) {
            out.push(("gitlab.com".to_string(), ProviderKind::GitLab, tok));
        }
        for known in &settings.hosts {
            if let Some(tok) = settings.token_for(&known.host, known.kind) {
                out.push((known.host.clone(), known.kind, tok));
            }
        }
        out
    }

    /// Verifies every configured account and loads all accessible repositories (public & private).
    fn refresh_accounts(&mut self, cx: &mut Context<Self>) {
        let creds = Self::configured_credentials(cx);
        if creds.is_empty() {
            self.accounts.clear();
            self.my_repos.clear();
            self.accounts_loading = false;
            self.my_repos_loading = false;
            self.my_repos_error = None;
            cx.notify();
            return;
        }
        self.accounts_loading = true;
        self.my_repos_loading = true;
        self.my_repos_error = None;
        cx.notify();
        let http = self.http.clone();
        run_async(
            cx,
            move || {
                let mut profiles = Vec::new();
                let mut repos = Vec::new();
                let mut first_error: Option<String> = None;
                for (host, kind, token) in creds {
                    match auth::verify_account(&http, &host, kind, &token) {
                        Ok(profile) => {
                            profiles.push(profile);
                            // Fetch up to 2 pages (200 most recently updated repos including private).
                            let mut page = 1u32;
                            while page <= 2 {
                                match auth::list_user_repos(&http, &host, kind, &token, page) {
                                    Ok(result) => {
                                        repos.extend(result.items);
                                        match result.next_page {
                                            Some(next) if next > page => page = next,
                                            _ => break,
                                        }
                                    }
                                    Err(err) => {
                                        if first_error.is_none() {
                                            first_error = Some(err.to_string());
                                        }
                                        break;
                                    }
                                }
                            }
                        }
                        Err(err) => {
                            log::warn!("account verification failed for {host}: {err}");
                            if first_error.is_none() {
                                first_error = Some(format!("{host}: {err}"));
                            }
                        }
                    }
                }
                repos.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
                (profiles, repos, first_error)
            },
            |this, (profiles, repos, error), cx| {
                this.accounts = profiles;
                this.my_repos = repos;
                this.accounts_loading = false;
                this.my_repos_loading = false;
                this.my_repos_error = error;
                cx.notify();
            },
        );
    }

    /// Reconnects every open repository tab using the latest saved credentials so previously
    /// inaccessible private repos unlock immediately after signing in.
    fn reconnect_tabs(&self, cx: &mut Context<Self>) {
        self.http.clear_cache();
        let settings = cx.global::<SettingsGlobal>().0.clone();
        for tab in &self.tabs {
            let view = tab.view.clone();
            let http = self.http.clone();
            view.update(cx, |repo_view, cx| {
                let token = settings.token_for(&repo_view.repo.host, repo_view.repo.kind);
                repo_view.reconnect(token, http, cx);
            });
        }
    }

    fn open_login(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_open = false;
        self.login_open = true;
        self.login_error = None;
        self.login_note = None;
        self.login_device = None;
        self._device_poll = None;
        self.login_token_input
            .update(cx, |i, cx| i.set_text("", cx));
        let handle = self.login_token_input.focus_handle(cx);
        handle.focus(window, cx);
        cx.notify();
    }

    fn close_login(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.login_open = false;
        self.login_busy = false;
        self.login_device = None;
        self._device_poll = None;
        let active = self.active;
        self.select_tab(active, window, cx);
    }

    fn complete_sign_in(
        &mut self,
        host: String,
        kind: ProviderKind,
        token: String,
        profile: AccountProfile,
        cx: &mut Context<Self>,
    ) {
        let is_default_host = (kind == ProviderKind::GitHub && host == "github.com")
            || (kind == ProviderKind::GitLab && host == "gitlab.com");
        update_settings(cx, |s| {
            if !is_default_host {
                s.hosts.retain(|h| !h.host.eq_ignore_ascii_case(&host));
                s.hosts.push(KnownHost {
                    host: host.clone(),
                    kind,
                });
            }
            s.set_token(&host, &token);
        });
        self.login_busy = false;
        self.login_error = None;
        self.login_device = None;
        self._device_poll = None;
        self.login_token_input
            .update(cx, |i, cx| i.set_text("", cx));
        self.login_host_input.update(cx, |i, cx| i.set_text("", cx));
        self.login_note = Some(format!(
            "Signed in as {} on {}. Your private repositories are now available.",
            profile.display_handle(),
            profile.host
        ));
        self.reconnect_tabs(cx);
        self.refresh_accounts(cx);
        cx.notify();
    }

    fn submit_login_token(&mut self, cx: &mut Context<Self>) {
        if self.login_busy {
            return;
        }
        let kind = self.login_kind;
        let raw_host = self.login_host_input.read(cx).text();
        let host = auth::clean_host(&raw_host, kind);
        let token = self.login_token_input.read(cx).text().trim().to_string();
        if host.contains('/') || host.contains(' ') {
            self.login_error =
                Some("Host must be a bare hostname such as gitlab.example.org.".to_string());
            cx.notify();
            return;
        }
        if token.is_empty() {
            self.login_error = Some("Paste your personal access token to sign in.".to_string());
            cx.notify();
            return;
        }
        self.verify_and_sign_in(host, kind, token, cx);
    }

    fn verify_and_sign_in(
        &mut self,
        host: String,
        kind: ProviderKind,
        token: String,
        cx: &mut Context<Self>,
    ) {
        self.login_busy = true;
        self.login_error = None;
        self.login_note = None;
        cx.notify();
        let http = self.http.clone();
        let check_host = host.clone();
        let check_token = token.clone();
        run_async(
            cx,
            move || auth::verify_account(&http, &check_host, kind, &check_token),
            move |this, result, cx| match result {
                Ok(profile) => this.complete_sign_in(host, kind, token, profile, cx),
                Err(error) => {
                    this.login_busy = false;
                    this.login_error = Some(format!("Sign in failed: {error}"));
                    cx.notify();
                }
            },
        );
    }

    fn import_cli_login(&mut self, cx: &mut Context<Self>) {
        if self.login_busy {
            return;
        }
        let kind = self.login_kind;
        let host = auth::clean_host(&self.login_host_input.read(cx).text(), kind);
        self.login_busy = true;
        self.login_error = None;
        self.login_note = None;
        cx.notify();
        let http = self.http.clone();
        let check_host = host.clone();
        run_async(
            cx,
            move || -> Result<(String, AccountProfile), String> {
                let cli_name = if kind == ProviderKind::GitHub {
                    "gh"
                } else {
                    "glab"
                };
                let token = auth::detect_cli_token(kind, &check_host).ok_or_else(|| {
                    format!(
                        "No active `{cli_name}` session found for {check_host}. Use the browser button below to generate a token."
                    )
                })?;
                let profile = auth::verify_account(&http, &check_host, kind, &token)
                    .map_err(|e| format!("Token from `{cli_name}` could not be verified: {e}"))?;
                Ok((token, profile))
            },
            move |this, result, cx| match result {
                Ok((token, profile)) => this.complete_sign_in(host, kind, token, profile, cx),
                Err(message) => {
                    this.login_busy = false;
                    this.login_error = Some(message);
                    cx.notify();
                }
            },
        );
    }

    fn start_device_login(&mut self, client_id: String, cx: &mut Context<Self>) {
        if self.login_busy {
            return;
        }
        let host = auth::clean_host(&self.login_host_input.read(cx).text(), ProviderKind::GitHub);
        self.login_busy = true;
        self.login_error = None;
        self.login_note = None;
        cx.notify();
        let http = self.http.clone();
        let req_host = host.clone();
        let cid = client_id.clone();
        run_async(
            cx,
            move || auth::start_github_device_flow(&http, &req_host, &cid),
            move |this, result, cx| match result {
                Ok(code) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(code.user_code.clone()));
                    cx.open_url(&code.verification_uri);
                    this.login_busy = false;
                    this.login_device = Some(code.clone());
                    this.spawn_device_poll(host, client_id, code, cx);
                    cx.notify();
                }
                Err(err) => {
                    this.login_busy = false;
                    this.login_error = Some(format!("Could not start device login: {err}"));
                    cx.notify();
                }
            },
        );
    }

    fn spawn_device_poll(
        &mut self,
        host: String,
        client_id: String,
        code: DeviceCode,
        cx: &mut Context<Self>,
    ) {
        let http = self.http.clone();
        let mut interval = code.interval.max(5);
        let device_code = code.device_code;
        self._device_poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(interval))
                    .await;
                let h = http.clone();
                let poll_host = host.clone();
                let cid = client_id.clone();
                let dc = device_code.clone();
                let outcome = cx
                    .background_executor()
                    .spawn(async move { auth::poll_github_device_flow(&h, &poll_host, &cid, &dc) })
                    .await;
                let done = this
                    .update(cx, |this, cx| {
                        if !this.login_open {
                            return true;
                        }
                        match outcome {
                            Ok(DevicePoll::Pending) => false,
                            Ok(DevicePoll::SlowDown(next)) => {
                                interval = next.max(interval + 5);
                                false
                            }
                            Ok(DevicePoll::AccessToken(token)) => {
                                this.login_device = None;
                                this.verify_and_sign_in(
                                    host.clone(),
                                    ProviderKind::GitHub,
                                    token,
                                    cx,
                                );
                                true
                            }
                            Ok(DevicePoll::Expired) => {
                                this.login_device = None;
                                this.login_error =
                                    Some("Device code expired. Please try again.".to_string());
                                cx.notify();
                                true
                            }
                            Ok(DevicePoll::Denied) => {
                                this.login_device = None;
                                this.login_error = Some("Authorization was cancelled.".to_string());
                                cx.notify();
                                true
                            }
                            Ok(DevicePoll::Error(msg)) => {
                                this.login_device = None;
                                this.login_error = Some(msg);
                                cx.notify();
                                true
                            }
                            Err(err) => {
                                this.login_device = None;
                                this.login_error = Some(err.to_string());
                                cx.notify();
                                true
                            }
                        }
                    })
                    .unwrap_or(true);
                if done {
                    break;
                }
            }
        }));
    }

    fn sign_out_host(&mut self, host: String, cx: &mut Context<Self>) {
        update_settings(cx, |s| {
            s.tokens.remove(&host);
        });
        self.login_note = Some(format!("Signed out of {host}."));
        self.reconnect_tabs(cx);
        self.refresh_accounts(cx);
        cx.notify();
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
                self.reveal_active_tab();
                self.url_input.update(cx, |i, cx| i.set_text("", cx));
                self.persist_tabs(cx);
                self.focus_handle.focus(window, cx);
            }
            Err(message) => self.home_error = Some(message),
        }
        cx.notify();
    }

    /// Brings the active tab into view when the strip overflows (keyboard switching, new tabs).
    /// Applied at the next prepaint, so it also works for a tab that is not rendered yet.
    fn reveal_active_tab(&self) {
        self.tabs_scroll
            .scroll_to_item(self.active.map_or(0, |index| index + 1));
    }

    fn select_tab(&mut self, active: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.active = active;
        self.reveal_active_tab();
        match active {
            None => {
                let handle = self.url_input.focus_handle(cx);
                handle.focus(window, cx);
            }
            Some(_) => self.focus_handle.focus(window, cx),
        }
        cx.notify();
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

    // ---- updates -------------------------------------------------------------------------------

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

    // ---- settings ------------------------------------------------------------------------------

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.login_open = false;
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
        self.font_picker = None;
        let active = self.active;
        self.select_tab(active, window, cx);
    }

    fn save_settings(&mut self, cx: &mut Context<Self>) {
        let github = self.github_token.read(cx).text();
        let gitlab = self.gitlab_token.read(cx).text();
        let host = self.host_input.read(cx).text().trim().to_lowercase();
        let host_token = self.host_token.read(cx).text();
        let kind = self.host_kind;
        let mut note = String::from("Saved. Accounts and open repositories have been refreshed.");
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
            self.reconnect_tabs(cx);
            self.refresh_accounts(cx);
        }
        self.settings_note = Some(note);
        cx.notify();
    }

    // ---- rendering -----------------------------------------------------------------------------

    fn render_windows_controls(&self, window: &Window, t: &Theme) -> AnyElement {
        let hover_bg = t.toolbar_hover;
        let active_bg = t.selected_row;
        let text_color = t.text;
        let close_red: gpui::Hsla = Rgba {
            r: 232.0 / 255.0,
            g: 17.0 / 255.0,
            b: 32.0 / 255.0,
            a: 1.0,
        }
        .into();
        let caption_btn =
            |id: &'static str, glyph: &'static str, area: WindowControlArea, is_close: bool| {
                let mut el = div()
                    .id(id)
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .occlude()
                    .w(px(44.))
                    .h_full()
                    .font_family("Segoe Fluent Icons")
                    .text_size(px(10.))
                    .text_color(t.text_secondary)
                    .window_control_area(area)
                    .child(glyph);
                el = if is_close {
                    el.hover(move |s| s.bg(close_red).text_color(gpui::white()))
                        .active(move |s| s.bg(close_red.opacity(0.82)).text_color(gpui::white()))
                } else {
                    el.hover(move |s| s.bg(hover_bg).text_color(text_color))
                        .active(move |s| s.bg(active_bg).text_color(text_color))
                };
                el
            };
        let max_glyph = if window.is_maximized() {
            "\u{e923}"
        } else {
            "\u{e922}"
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .h_full()
            .ml(px(4.))
            .child(caption_btn(
                "win-min",
                "\u{e921}",
                WindowControlArea::Min,
                false,
            ))
            .child(caption_btn(
                "win-max",
                max_glyph,
                WindowControlArea::Max,
                false,
            ))
            .child(caption_btn(
                "win-close",
                "\u{e8bb}",
                WindowControlArea::Close,
                true,
            ))
            .into_any_element()
    }

    fn render_tab_bar(&self, t: &Theme, window: &Window, cx: &mut Context<Self>) -> AnyElement {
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
                .h(px(28.))
                .px(px(11.))
                .rounded(px(6.))
                .border_1()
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
                .bg(if active {
                    t.panel_raised
                } else {
                    transparent_black()
                })
                .when(active, |d| d.shadow_xs())
                .text_color(if active { t.text } else { t.text_secondary })
                .overflow_hidden()
                .when(!active, |d| {
                    d.hover(move |s| s.bg(hover_bg).text_color(text_color))
                })
        };
        let mut tabs_strip = div()
            .id("tabs-scroll")
            .flex()
            .flex_shrink(1.)
            .min_w(px(0.))
            .items_center()
            .gap(px(4.))
            .overflow_x_scroll()
            .track_scroll(&self.tabs_scroll);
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
                    .max_w(px(230.))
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
                            .child(file_icons::ui_icon("close", 11., t.text_secondary))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                this.close_tab(index, window, cx);
                            })),
                    ),
            );
        }

        // Account pill (signed in with real avatar photo, or crisp Sign in CTA).
        let account_button: AnyElement = if let Some(primary) = self.accounts.first() {
            let avatar_img = avatar_cache::get_or_fetch(primary.avatar_url.as_deref(), cx);
            let initials = primary.initials();
            let color = ui::author_color(&primary.login, t);
            let extra = self.accounts.len().saturating_sub(1);
            let label = if extra > 0 {
                format!("{} +{extra}", primary.display_handle())
            } else {
                primary.display_handle()
            };
            let tip = self
                .accounts
                .iter()
                .map(|a| format!("{} ({})", a.display_handle(), a.host))
                .collect::<Vec<_>>()
                .join(" · ");
            let hover_bg = t.panel_top;
            let active_bg = t.selected_row;
            div()
                .id("open-account")
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .h(px(28.))
                .pl(px(5.))
                .pr(px(10.))
                .rounded(px(6.))
                .border_1()
                .border_color(t.border)
                .bg(t.panel_raised)
                .shadow_xs()
                .cursor_pointer()
                .tooltip(ui::tooltip(format!("Connected: {tip}")))
                .hover(move |s| s.bg(hover_bg))
                .active(move |s| s.bg(active_bg))
                .on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| this.open_login(window, cx)),
                )
                .child(ui::user_avatar(avatar_img, initials, color, 18., t))
                .child(
                    div()
                        .max_w(px(130.))
                        .truncate()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text)
                        .child(label),
                )
                .into_any_element()
        } else {
            let accent_soft = t.accent_soft;
            let accent = t.accent;
            let text_accent = t.text_accent;
            div()
                .id("open-login")
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .h(px(28.))
                .px(px(11.))
                .rounded(px(6.))
                .border_1()
                .border_color(accent.opacity(0.42))
                .bg(accent_soft)
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(text_accent)
                .whitespace_nowrap()
                .cursor_pointer()
                .tooltip(ui::tooltip(
                    "Sign in with GitHub or GitLab to view your private repositories",
                ))
                .hover(move |s| s.bg(accent.opacity(0.28)))
                .active(move |s| s.bg(accent.opacity(0.38)))
                .on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| this.open_login(window, cx)),
                )
                .child(if self.accounts_loading {
                    "Connecting…"
                } else {
                    "Sign in"
                })
                .into_any_element()
        };

        let left_inset = if cfg!(target_os = "macos") && !window.is_fullscreen() {
            78.
        } else {
            10.
        };
        let right_inset = if cfg!(target_os = "windows") { 0. } else { 10. };
        let window_active = window.is_window_active();
        let new_tab_tip = format!("New tab ({})", crate::theme::shortcut("T"));
        let settings_tip = format!("Settings ({})", crate::theme::shortcut(","));
        let mut bar = div()
            .id("native-titlebar")
            .window_control_area(WindowControlArea::Drag)
            .flex()
            .flex_none()
            .items_center()
            .h(px(42.))
            .pl(px(left_inset))
            .pr(px(right_inset))
            .gap(px(6.))
            .overflow_hidden()
            .when(!window_active, |d| d.opacity(0.68))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .items_center()
                    .gap(px(4.))
                    .overflow_hidden()
                    .child(tabs_strip)
                    .child(
                        ui::ghost_button("tab-new", "", t)
                            .size(px(26.))
                            .px(px(0.))
                            .rounded(px(6.))
                            .tooltip(ui::tooltip(new_tab_tip))
                            .child(file_icons::ui_icon("plus", 13., t.text_secondary))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.select_tab(None, window, cx)
                            })),
                    )
                    .child(
                        div()
                            .id("titlebar-drag-spacer")
                            .flex_1()
                            .min_w(px(16.))
                            .h_full()
                            .window_control_area(WindowControlArea::Drag)
                            .on_mouse_down_out(cx.listener(|this, _, _, _| {
                                this.should_move = false;
                            }))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, _| {
                                    this.should_move = false;
                                }),
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, _| {
                                    this.should_move = true;
                                }),
                            )
                            .on_mouse_move(cx.listener(|this, _, window, _| {
                                if this.should_move {
                                    this.should_move = false;
                                    window.start_window_move();
                                }
                            }))
                            .on_click(|event: &ClickEvent, window, _| {
                                if event.click_count() == 2 {
                                    if cfg!(target_os = "macos") {
                                        window.titlebar_double_click();
                                    } else if !cfg!(target_os = "windows") {
                                        window.zoom_window();
                                    }
                                }
                            }),
                    ),
            )
            .child(account_button)
            .child(
                ui::ghost_button("open-settings", "Settings", t)
                    .h(px(28.))
                    .tooltip(ui::tooltip(settings_tip))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.open_settings(window, cx)
                    })),
            );
        if cfg!(target_os = "windows") && !window.is_fullscreen() {
            bar = bar.child(self.render_windows_controls(window, t));
        }
        bar.into_any_element()
    }

    fn render_status_bar(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let hover_bg = t.toolbar_hover;
        let text_color = t.text;
        let active_tab_title = self
            .active
            .and_then(|i| self.tabs.get(i))
            .map(|tab| tab.title.clone());
        let (dot_color, account_label) = if let Some(primary) = self.accounts.first() {
            let extra = self.accounts.len().saturating_sub(1);
            let label = if extra > 0 {
                format!("{} (+{extra})", primary.display_handle())
            } else {
                format!("{} · {}", primary.display_handle(), primary.host)
            };
            (t.success, label)
        } else if self.accounts_loading {
            (t.warning, "Connecting accounts…".to_string())
        } else {
            (t.text_disabled, "Public mode · Sign in".to_string())
        };
        let is_dark = t.is_dark;
        let theme_icon = if is_dark { "moon" } else { "sun" };
        let theme_label = if is_dark { "Dark" } else { "Light" };
        let find_key = crate::theme::shortcut("P");
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(px(26.))
            .px(px(12.))
            .border_t_1()
            .border_color(t.border_subtle)
            .text_size(px(11.))
            .text_color(t.text_secondary)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .min_w(px(0.))
                    .overflow_hidden()
                    .child(
                        div()
                            .id("status-account")
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(6.))
                            .px(px(6.))
                            .h(px(20.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_bg).text_color(text_color))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.open_login(window, cx)
                            }))
                            .child(div().size(px(7.)).rounded_full().bg(dot_color))
                            .child(account_label),
                    )
                    .when_some(active_tab_title, |d, title| {
                        d.child(div().text_color(t.text_disabled).child("·")).child(
                            div()
                                .min_w(px(0.))
                                .truncate()
                                .text_color(t.text_secondary)
                                .child(title),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .when(self.active.is_some(), |d| {
                        d.child(
                            div()
                                .id("status-find")
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .px(px(6.))
                                .h(px(20.))
                                .rounded(px(6.))
                                .cursor_pointer()
                                .hover(move |s| s.bg(hover_bg).text_color(text_color))
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    if let Some(view) = this.active_view() {
                                        view.update(cx, |v, cx| v.open_finder(window, cx));
                                    }
                                }))
                                .child("Find file")
                                .child(ui::kbd(find_key.clone(), t)),
                        )
                    })
                    .child(
                        div()
                            .id("status-theme")
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .px(px(7.))
                            .h(px(20.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .tooltip(ui::tooltip("Switch between Dark and Light appearance"))
                            .hover(move |s| s.bg(hover_bg).text_color(text_color))
                            .on_click(cx.listener(move |_this, _: &ClickEvent, _window, cx| {
                                let next = if is_dark {
                                    ThemeChoice::Light
                                } else {
                                    ThemeChoice::Dark
                                };
                                update_settings(cx, |s| s.theme = next);
                                apply_theme(cx);
                                cx.refresh_windows();
                            }))
                            .child(file_icons::ui_icon(theme_icon, 12., t.text_secondary))
                            .child(theme_label),
                    )
                    .child(
                        div()
                            .text_color(t.text_disabled)
                            .child(concat!("v", env!("CARGO_PKG_VERSION"))),
                    ),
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
            .mx(px(8.))
            .mb(px(8.))
            .h(px(36.))
            .px(px(14.))
            .rounded(px(8.))
            .border_1()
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
            .h(px(34.))
            .px(px(10.))
            .rounded(px(8.))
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
                        .size(px(22.))
                        .rounded(px(5.))
                        .text_size(px(13.))
                        .text_color(t.text_disabled)
                        .tooltip(ui::tooltip(tooltip_text))
                        .hover(move |s| s.bg(danger.opacity(0.18)).text_color(danger))
                        .active(move |s| s.bg(danger.opacity(0.28)).text_color(danger))
                        .child(file_icons::ui_icon("close", 11., t.text_disabled))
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

    fn render_my_repos_section(&self, t: &Theme, cx: &Context<Self>) -> AnyElement {
        let now = util::now_epoch();
        let needle = self.my_repos_filter.read(cx).text().trim().to_lowercase();
        let total = self.my_repos.len();
        let private_count = self.my_repos.iter().filter(|r| r.is_private).count();
        let public_count = total.saturating_sub(private_count);

        let filtered: Vec<&AccountRepo> = self
            .my_repos
            .iter()
            .filter(|repo| match self.my_repos_visibility {
                RepoVisibility::All => true,
                RepoVisibility::Private => repo.is_private,
                RepoVisibility::Public => !repo.is_private,
            })
            .filter(|repo| {
                needle.is_empty()
                    || repo.full_name.to_lowercase().contains(&needle)
                    || repo.description.to_lowercase().contains(&needle)
                    || repo
                        .language
                        .as_deref()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&needle)
            })
            .collect();

        let vis_segment = |id: &'static str, label: String, mode: RepoVisibility| {
            let active = self.my_repos_visibility == mode;
            let hover_bg = t.toolbar_hover;
            let active_bg = t.selected_row;
            let text = t.text;
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .h(px(22.))
                .px(px(9.))
                .rounded(px(5.))
                .bg(if active {
                    t.panel_raised
                } else {
                    transparent_black()
                })
                .when(active, |d| d.shadow_xs())
                .text_size(px(11.))
                .font_weight(if active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if active { t.text } else { t.text_secondary })
                .whitespace_nowrap()
                .cursor_pointer()
                .when(!active, |d| {
                    d.hover(move |s| s.bg(hover_bg).text_color(text))
                        .active(move |s| s.bg(active_bg))
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                    this.my_repos_visibility = mode;
                    cx.notify();
                }))
                .child(label)
        };

        let mut rows_col = div().flex().flex_col().w_full().gap(px(2.));

        if self.my_repos_loading && self.my_repos.is_empty() {
            rows_col = rows_col.child(
                div()
                    .flex_none()
                    .w_full()
                    .py(px(20.))
                    .text_center()
                    .text_size(px(12.))
                    .text_color(t.text_secondary)
                    .child("Loading your repositories…"),
            );
        } else if filtered.is_empty() {
            rows_col = rows_col.child(
                div()
                    .flex_none()
                    .w_full()
                    .py(px(20.))
                    .text_center()
                    .text_size(px(12.))
                    .text_color(t.text_secondary)
                    .child(if total == 0 {
                        "No repositories found for this account."
                    } else {
                        "No repositories match your filter."
                    }),
            );
        } else {
            for (ix, repo) in filtered.iter().enumerate() {
                let url = repo.web_url.clone();
                let hover = t.hover_row;
                let selected = t.selected_row;
                let provider_icon = match repo.kind {
                    ProviderKind::GitHub => {
                        file_icons::ui_icon("github", 14., t.text_secondary).into_any_element()
                    }
                    ProviderKind::GitLab => {
                        file_icons::render_svg("gitlab", px(14.), t.text_secondary)
                            .into_any_element()
                    }
                };
                let provider_tip = match repo.kind {
                    ProviderKind::GitHub => "GitHub repository",
                    ProviderKind::GitLab => "GitLab repository",
                };
                rows_col = rows_col.child(
                    div()
                        .id(("my-repo", ix))
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(10.))
                        .w_full()
                        .h(px(44.))
                        .min_h(px(44.))
                        .px(px(10.))
                        .rounded(px(6.))
                        .overflow_hidden()
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .active(move |s| s.bg(selected))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.open_repo(&url, window, cx)
                        }))
                        .child(
                            div()
                                .id(("my-repo-host", ix))
                                .flex()
                                .flex_none()
                                .items_center()
                                .justify_center()
                                .size(px(20.))
                                .tooltip(ui::tooltip(provider_tip))
                                .child(provider_icon),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(12.))
                                        .line_height(px(16.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(t.text)
                                        .child(repo.full_name.clone()),
                                )
                                .when(!repo.description.trim().is_empty(), |d| {
                                    d.child(
                                        div()
                                            .truncate()
                                            .text_size(px(11.))
                                            .line_height(px(15.))
                                            .text_color(t.text_secondary)
                                            .child(repo.description.clone()),
                                    )
                                }),
                        )
                        .when(repo.is_private, |d| {
                            d.child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .gap(px(4.))
                                    .px(px(6.))
                                    .h(px(20.))
                                    .rounded(px(5.))
                                    .bg(t.panel_raised)
                                    .border_1()
                                    .border_color(t.border_subtle)
                                    .text_size(px(10.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(t.text_secondary)
                                    .child(file_icons::ui_icon(
                                        "lock_outlined",
                                        10.,
                                        t.text_secondary,
                                    ))
                                    .child("Private"),
                            )
                        })
                        .when_some(repo.language.clone(), |d, lang| {
                            d.child(
                                div()
                                    .flex_none()
                                    .text_size(px(11.))
                                    .text_color(t.text_secondary)
                                    .child(lang),
                            )
                        })
                        .when_some(repo.updated_at, |d, ts| {
                            d.child(
                                div()
                                    .flex_none()
                                    .w(px(62.))
                                    .text_right()
                                    .text_size(px(11.))
                                    .text_color(t.text_disabled)
                                    .child(util::relative_time(now, ts)),
                            )
                        }),
                );
            }
        }
        let list = div()
            .relative()
            .w_full()
            .child(
                div()
                    .id("my-repos-list")
                    .w_full()
                    .max_h(px(360.))
                    .overflow_y_scroll()
                    .track_scroll(&self.my_repos_scroll)
                    .child(rows_col),
            )
            .child(scrollbar::vertical(
                "my-repos-scrollbar",
                &self.my_repos_scroll,
                t,
            ));

        div()
            .mt(px(22.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.text_secondary)
                            .child(format!(
                                "YOUR REPOSITORIES ({total} · {private_count} private)"
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(2.))
                                    .p(px(2.))
                                    .rounded(px(7.))
                                    .bg(t.panel_bg)
                                    .border_1()
                                    .border_color(t.border_subtle)
                                    .child(vis_segment(
                                        "vis-all",
                                        format!("All ({total})"),
                                        RepoVisibility::All,
                                    ))
                                    .child(vis_segment(
                                        "vis-priv",
                                        format!("Private ({private_count})"),
                                        RepoVisibility::Private,
                                    ))
                                    .child(vis_segment(
                                        "vis-pub",
                                        format!("Public ({public_count})"),
                                        RepoVisibility::Public,
                                    )),
                            )
                            .child(
                                ui::ghost_button("my-repos-refresh", "Refresh", t)
                                    .h(px(26.))
                                    .text_size(px(11.))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                                        this.http.clear_cache();
                                        this.refresh_accounts(cx);
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .p(px(8.))
                    .rounded(px(10.))
                    .bg(t.panel_bg)
                    .border_1()
                    .border_color(t.border)
                    .shadow_xs()
                    .child(self.my_repos_filter.clone())
                    .when_some(self.my_repos_error.clone(), |d, err| {
                        d.child(
                            div()
                                .px(px(10.))
                                .py(px(6.))
                                .rounded(px(8.))
                                .bg(t.danger.opacity(0.14))
                                .text_size(px(11.))
                                .text_color(t.danger)
                                .child(err),
                        )
                    })
                    .child(list),
            )
            .into_any_element()
    }

    /// "Next scene" control of the ASCII cinema banner (inert while a scene is being fetched).
    fn render_next_scene_button(&self, t: &Theme, cx: &Context<Self>) -> AnyElement {
        let loading = self.ascii_loading;
        let hover_bg = t.panel_top;
        let hover_fg = t.text;
        div()
            .id("ascii-next-scene")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(5.))
            .h(px(24.))
            .px(px(9.))
            .rounded(px(6.))
            .border_1()
            .border_color(t.border)
            .bg(t.panel_raised)
            .text_size(px(11.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(t.text_secondary)
            .child(file_icons::ui_icon("rotate_cw", 12., t.text_secondary))
            .child(if loading { "Loading…" } else { "Next scene" })
            .when(loading, |d| d.opacity(0.6))
            .when(!loading, |d| {
                d.cursor_pointer()
                    .tooltip(ui::tooltip(
                        "Load another iconic movie, series or anime ASCII scene",
                    ))
                    .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.load_next_ascii_scene(cx);
                    }))
            })
            .into_any_element()
    }

    fn render_home(&self, t: &Theme, window: &Window, cx: &Context<Self>) -> AnyElement {
        let settings = &cx.global::<SettingsGlobal>().0;
        // Width of the hero card's banner: home card (8px margins + 1px borders), content column
        // (max 740px, 28px side padding) and the hero card's own 1px borders.
        let banner_width =
            px(((f32::from(window.viewport_size().width) - 18.).min(740.) - 56. - 2.).max(0.));
        let advance_ratio = {
            let text_system = cx.text_system();
            text_system
                .ch_advance(
                    // The ASCII art always uses the platform monospace font (see ascii_birds).
                    text_system.resolve_font(&gpui::font(crate::theme::default_mono_font())),
                    px(100.),
                )
                .map(|advance| f32::from(advance) / 100.)
                .unwrap_or(0.6)
        };
        let card = || {
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .p(px(6.))
                .rounded(px(10.))
                .bg(t.panel_bg)
                .border_1()
                .border_color(t.border)
                .shadow_xs()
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
                .mt(px(22.))
                .mb(px(6.))
                .px(px(2.))
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.text_secondary)
                .child(label.to_string())
        };

        let signed_in = !self.accounts.is_empty();

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .mx(px(8.))
            .mb(px(8.))
            .rounded(px(10.))
            .border_1()
            .border_color(t.border)
            .bg(t.app_bg)
            .shadow_xs()
            .relative()
            .overflow_hidden()
            .child(
                div()
                    .id("home-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.home_scroll)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .w_full()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .w_full()
                                    .max_w(px(740.))
                                    .px(px(28.))
                                    .py(px(32.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .rounded(px(12.))
                                    .border_1()
                                    .border_color(t.border)
                                    .bg(t.panel_bg)
                                    .shadow_sm()
                                    .overflow_hidden()
                                    .child(ascii_birds::render_cinema_banner(
                                        ascii_birds::CinemaBanner {
                                            scene: self.ascii_scene.clone(),
                                            scene_seq: self.ascii_seq,
                                            loading: self.ascii_loading,
                                            failed: self.ascii_failed,
                                            width: banner_width,
                                            advance_ratio,
                                        },
                                        *t,
                                        self.render_next_scene_button(t, cx),
                                    ))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .p(px(20.))
                                            .rounded_b(px(11.))
                                            .bg(linear_gradient(
                                                160.,
                                                linear_color_stop(t.glow, 0.),
                                                linear_color_stop(t.panel_bg, 0.85),
                                            ))
                                            .child(
                                                div()
                                                    .text_size(px(24.))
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
                                                    .child("Explore any GitHub or GitLab repository — public or private — without cloning it."),
                                            )
                                            .child(
                                                div()
                                                    .mt(px(16.))
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(8.))
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w(px(0.))
                                                            .child(self.url_input.clone()),
                                                    )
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
                                                        .px(px(12.))
                                                        .py(px(8.))
                                                        .rounded(px(8.))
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
                                                    .mt(px(10.))
                                                    .text_size(px(11.))
                                                    .line_height(px(16.))
                                                    .text_color(t.text_disabled)
                                                    .child("Accepts web URLs (…/tree/branch/path, …/commit/sha, …/pull/1), git@ and ssh:// addresses, `git clone` lines and owner/name."),
                                            ),
                                    ),
                            )
                            .when(!signed_in, |d| {
                                d.child(
                                    div()
                                        .mt(px(16.))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(14.))
                                        .px(px(16.))
                                        .py(px(14.))
                                        .rounded(px(12.))
                                        .bg(t.panel_bg)
                                        .border_1()
                                        .border_color(t.accent.opacity(0.35))
                                        .shadow_xs()
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .flex_1()
                                                .min_w(px(0.))
                                                .gap(px(2.))
                                                .child(
                                                    div()
                                                        .text_size(px(13.))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(t.text)
                                                        .child("Sign in to browse your private repositories"),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .text_color(t.text_secondary)
                                                        .child("Connect GitHub or GitLab (including 1-click import from GitHub CLI) to list and open private repos."),
                                                ),
                                        )
                                        .child(
                                            ui::primary_button("home-signin", "Sign in", t)
                                                .on_click(cx.listener(
                                                    |this, _: &ClickEvent, window, cx| {
                                                        this.open_login(window, cx)
                                                    },
                                                )),
                                        ),
                                )
                            })
                            .when(signed_in, |d| {
                                d.child(self.render_my_repos_section(t, cx))
                            })
                            .when(!settings.favorites.is_empty(), |d| {
                                d.child(section("FAVORITES")).child(favorites)
                            })
                            .when(!settings.recent.is_empty(), |d| {
                                d.child(section("RECENT")).child(recent)
                            })
                            .child(section("TRY IT"))
                            .child(examples),
                            ),
                    ),
            )
            .child(scrollbar::vertical("home-scrollbar", &self.home_scroll, t))
            .into_any_element()
    }

    fn render_login_modal(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let kind = self.login_kind;
        let provider_name = if kind == ProviderKind::GitHub {
            "GitHub"
        } else {
            "GitLab"
        };
        let cli_label = if kind == ProviderKind::GitHub {
            "Continue with GitHub CLI (gh)"
        } else {
            "Continue with GitLab CLI (glab)"
        };
        let host_for_url = auth::clean_host(&self.login_host_input.read(cx).text(), kind);
        let create_url = auth::token_creation_url(&host_for_url, kind);
        let device_client_id = if kind == ProviderKind::GitHub {
            auth::github_device_client_id()
        } else {
            None
        };

        let mut connected_cards = div().flex().flex_col().gap(px(6.));
        for (ix, acc) in self.accounts.iter().enumerate() {
            let avatar_img = avatar_cache::get_or_fetch(acc.avatar_url.as_deref(), cx);
            let color = ui::author_color(&acc.login, t);
            let signout_host = acc.host.clone();
            connected_cards = connected_cards.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(10.))
                    .bg(t.panel_bg)
                    .border_1()
                    .border_color(t.border_subtle)
                    .overflow_hidden()
                    .child(ui::user_avatar(avatar_img, acc.initials(), color, 30., t))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(0.))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.text)
                                    .child(acc.name.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(t.text_secondary)
                                    .child(format!("{} · {}", acc.display_handle(), acc.host)),
                            ),
                    )
                    .child(ui::chip(acc.kind.label(), t.accent_soft, t.text_accent))
                    .child(
                        ui::danger_ghost_button(("acc-signout", ix), "Sign out", t).on_click(
                            cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                this.sign_out_host(signout_host.clone(), cx);
                            }),
                        ),
                    ),
            );
        }

        let body_inner = div()
            .flex()
            .flex_col()
            .w_full()
            .gap(px(14.))
            .p(px(18.))
            .when(!self.accounts.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.text_secondary)
                                .child("CONNECTED ACCOUNTS"),
                        )
                        .child(connected_cards),
                )
                .child(ui::separator_h(t))
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.text)
                            .child("Connect an account"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .child(
                                ui::toggle_button(
                                    "login-kind-gh",
                                    "GitHub",
                                    kind == ProviderKind::GitHub,
                                    t,
                                )
                                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                                    this.login_kind = ProviderKind::GitHub;
                                    this.login_error = None;
                                    this.login_device = None;
                                    this._device_poll = None;
                                    cx.notify();
                                })),
                            )
                            .child(
                                ui::toggle_button(
                                    "login-kind-gl",
                                    "GitLab",
                                    kind == ProviderKind::GitLab,
                                    t,
                                )
                                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                                    this.login_kind = ProviderKind::GitLab;
                                    this.login_error = None;
                                    this.login_device = None;
                                    this._device_poll = None;
                                    cx.notify();
                                })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(8.))
                            .child(ui::button("login-cli", cli_label, t).on_click(cx.listener(
                                |this, _: &ClickEvent, _window, cx| this.import_cli_login(cx),
                            )))
                            .when_some(device_client_id, |d, cid| {
                                d.child(
                                    ui::button("login-device", "Sign in with Browser Code", t)
                                        .on_click(cx.listener(
                                            move |this, _: &ClickEvent, _window, cx| {
                                                this.start_device_login(cid.clone(), cx);
                                            },
                                        )),
                                )
                            }),
                    )
                    .when_some(self.login_device.clone(), |d, code| {
                        let uri = code.verification_uri.clone();
                        let user_code = code.user_code.clone();
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .p(px(12.))
                                .rounded(px(10.))
                                .bg(t.accent_soft)
                                .border_1()
                                .border_color(t.accent.opacity(0.4))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(t.text)
                                        .child("Code copied to clipboard — enter it in your browser:"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .font_family(crate::theme::mono_font())
                                                .text_size(px(20.))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(t.text)
                                                .child(user_code),
                                        )
                                        .child(
                                            ui::button("login-device-open", "Open browser", t)
                                                .gap(px(5.))
                                                .child(file_icons::ui_icon(
                                                    "arrow_up_right",
                                                    12.,
                                                    t.text_normal,
                                                ))
                                                .on_click(cx.listener(
                                                    move |_this, _: &ClickEvent, _window, cx| {
                                                        cx.open_url(&uri);
                                                    },
                                                )),
                                        ),
                                ),
                        )
                    })
                    .child(
                        div()
                            .p(px(12.))
                            .rounded(px(10.))
                            .bg(t.panel_bg)
                            .border_1()
                            .border_color(t.border_subtle)
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.))
                                            .text_size(px(12.))
                                            .text_color(t.text_secondary)
                                            .child(format!(
                                                "Or authorize in your browser with pre-filled scopes ({provider_name}):"
                                            )),
                                    )
                                    .child(
                                        ui::button(
                                            "login-open-browser",
                                            format!("Open {provider_name}"),
                                            t,
                                        )
                                        .gap(px(5.))
                                        .child(file_icons::ui_icon(
                                            "arrow_up_right",
                                            12.,
                                            t.text_normal,
                                        ))
                                        .on_click(cx.listener(
                                            move |_this, _: &ClickEvent, _window, cx| {
                                                cx.open_url(&create_url);
                                            },
                                        )),
                                    ),
                            )
                            .child(self.login_host_input.clone())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.))
                                            .child(self.login_token_input.clone()),
                                    )
                                    .child(
                                        ui::primary_button(
                                            "login-submit",
                                            if self.login_busy {
                                                "Verifying…"
                                            } else {
                                                "Sign in"
                                            },
                                            t,
                                        )
                                        .on_click(cx.listener(
                                            |this, _: &ClickEvent, _window, cx| {
                                                this.submit_login_token(cx)
                                            },
                                        )),
                                    ),
                            ),
                    )
                    .when_some(self.login_error.clone(), |d, err| {
                        d.child(
                            div()
                                .px(px(12.))
                                .py(px(8.))
                                .rounded(px(8.))
                                .bg(t.danger.opacity(0.14))
                                .border_1()
                                .border_color(t.danger.opacity(0.35))
                                .text_size(px(12.))
                                .line_height(px(17.))
                                .text_color(t.danger)
                                .child(err),
                        )
                    })
                    .when_some(self.login_note.clone(), |d, note| {
                        d.child(
                            div()
                                .px(px(12.))
                                .py(px(8.))
                                .rounded(px(8.))
                                .bg(t.success.opacity(0.15))
                                .border_1()
                                .border_color(t.success.opacity(0.35))
                                .text_size(px(12.))
                                .line_height(px(17.))
                                .text_color(t.text)
                                .child(note),
                        )
                    }),
            );
        let body = scrollbar::frame(
            div()
                .id("login-body")
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .overflow_y_scroll()
                .track_scroll(&self.login_scroll)
                .child(body_inner),
            scrollbar::vertical("login-scrollbar", &self.login_scroll, t),
        );

        div()
            .id("login-overlay")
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
                cx.listener(|this, _, window, cx| this.close_login(window, cx)),
            )
            .child(
                div()
                    .id("login-box")
                    .flex()
                    .flex_col()
                    .w_full()
                    .max_w(px(580.))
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
                            .py(px(14.))
                            .border_b_1()
                            .border_color(t.border_subtle)
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.text)
                                    .child("Accounts & Private Repositories"),
                            )
                            .child(
                                ui::ghost_button("login-x", "", t)
                                    .size(px(26.))
                                    .px(px(0.))
                                    .rounded(px(6.))
                                    .tooltip(ui::tooltip("Close (Esc)"))
                                    .child(file_icons::ui_icon("close", 13., t.text_secondary))
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.close_login(window, cx)
                                    })),
                            ),
                    )
                    .child(body)
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .px(px(18.))
                            .py(px(12.))
                            .border_t_1()
                            .border_color(t.border_subtle)
                            .bg(t.panel_bg)
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(t.text_disabled)
                                    .child("Tokens are stored locally with 0600 permissions."),
                            )
                            .child(ui::button("login-done", "Done", t).on_click(cx.listener(
                                |this, _: &ClickEvent, window, cx| this.close_login(window, cx),
                            ))),
                    )
                    .with_animation(
                        "login-modal-enter",
                        Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint()),
                        |modal, delta| {
                            modal
                                .opacity(0.2 + 0.8 * delta)
                                .mt(px((1.0 - delta) * 12.0))
                        },
                    ),
            )
            .into_any_element()
    }

    // ---- font pickers ----------------------------------------------------------------------------

    /// Picker entries for `target`: `None` is "System default", then installed families matching
    /// the search (the code picker hides fonts that don't look monospace unless "All fonts").
    fn font_choices(&self, target: FontTarget, cx: &App) -> Vec<Option<String>> {
        let needle = self.font_filter.read(cx).text().trim().to_lowercase();
        let mut choices = Vec::new();
        if needle.is_empty() || "system default".contains(&needle) {
            choices.push(None);
        }
        choices.extend(
            self.font_names
                .iter()
                // Names starting with '.' are private system faces (e.g. `.AppleSystemUIFont`).
                .filter(|name| !name.starts_with('.'))
                .filter(|name| {
                    target == FontTarget::Ui
                        || self.font_show_all
                        || crate::theme::looks_monospace(name)
                })
                .filter(|name| needle.is_empty() || name.to_lowercase().contains(&needle))
                .map(|name| Some(name.clone())),
        );
        choices
    }

    fn pick_font(&mut self, target: FontTarget, family: Option<String>, cx: &mut Context<Self>) {
        // `update_settings` re-applies the fonts and redraws every window: the change is live.
        update_settings(cx, |s| match target {
            FontTarget::Ui => s.ui_font_family = family,
            FontTarget::Code => s.code_font_family = family,
        });
        self.font_picker = None;
        cx.notify();
    }

    fn toggle_font_picker(
        &mut self,
        target: FontTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.font_picker == Some(target) {
            self.font_picker = None;
        } else {
            if self.font_names.is_empty() {
                self.font_names = cx.text_system().all_font_names();
            }
            self.font_picker = Some(target);
            self.font_filter
                .update(cx, |input, cx| input.set_text("", cx));
            self.font_scroll.scroll_to_item(0, ScrollStrategy::Top);
            let handle = self.font_filter.focus_handle(cx);
            handle.focus(window, cx);
        }
        cx.notify();
    }

    /// Button showing the current family, rendered in that family; toggles the picker.
    fn font_button(&self, target: FontTarget, t: &Theme, cx: &Context<Self>) -> AnyElement {
        let settings = &cx.global::<SettingsGlobal>().0;
        let (chosen, default_family) = match target {
            FontTarget::Ui => (
                settings.ui_font_family.clone(),
                crate::theme::default_ui_font(),
            ),
            FontTarget::Code => (
                settings.code_font_family.clone(),
                crate::theme::default_mono_font(),
            ),
        };
        let preview: SharedString = chosen
            .clone()
            .map(SharedString::from)
            .unwrap_or(SharedString::new_static(default_family));
        let label = match (chosen, target) {
            (Some(family), _) => family,
            (None, FontTarget::Ui) => "System default".to_string(),
            (None, FontTarget::Code) => format!("System default ({default_family})"),
        };
        let open = self.font_picker == Some(target);
        let hover_bg = t.panel_top;
        div()
            .id(match target {
                FontTarget::Ui => "font-ui",
                FontTarget::Code => "font-code",
            })
            .flex()
            .items_center()
            .gap(px(8.))
            .w(px(260.))
            .h(px(30.))
            .px(px(10.))
            .rounded(px(6.))
            .border_1()
            .border_color(if open { t.accent } else { t.border })
            .bg(t.panel_bg)
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .tooltip(ui::tooltip("Choose a font"))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.toggle_font_picker(target, window, cx)
            }))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .font_family(preview)
                    .text_size(px(13.))
                    .text_color(t.text)
                    .child(label),
            )
            .child(file_icons::render_svg(
                if open { "chevron_up" } else { "chevron_down" },
                px(12.),
                t.text_secondary,
            ))
            .into_any_element()
    }

    /// Search field + virtualized list (only visible rows load their font for the preview).
    fn render_font_picker(&self, target: FontTarget, t: &Theme, cx: &Context<Self>) -> AnyElement {
        let count = self.font_choices(target, cx).len();
        let list: AnyElement = if count == 0 {
            div()
                .py(px(18.))
                .text_center()
                .text_size(px(12.))
                .text_color(t.text_secondary)
                .child("No fonts match.")
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .h(px(224.))
                .child(scrollbar::frame(
                    uniform_list("font-choices", count, cx.processor(Self::render_font_rows))
                        .track_scroll(&self.font_scroll)
                        .w_full()
                        .flex_1()
                        .min_h(px(0.)),
                    scrollbar::vertical("font-scrollbar", &self.font_scroll, t),
                ))
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .ml(px(152.))
            .p(px(8.))
            .rounded(px(8.))
            .bg(t.panel_bg)
            .border_1()
            .border_color(t.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().min_w(px(0.)).child(self.font_filter.clone()))
                    .when(target == FontTarget::Code, |d| {
                        d.child(
                            ui::toggle_button("font-all", "All fonts", self.font_show_all, t)
                                .tooltip(ui::tooltip("Also list fonts that don't look monospace"))
                                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                                    this.font_show_all = !this.font_show_all;
                                    this.font_scroll.scroll_to_item(0, ScrollStrategy::Top);
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(list)
            .into_any_element()
    }

    fn render_font_rows(
        &mut self,
        range: std::ops::Range<usize>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = *cx.global::<Theme>();
        let Some(target) = self.font_picker else {
            return Vec::new();
        };
        let current = {
            let settings = &cx.global::<SettingsGlobal>().0;
            match target {
                FontTarget::Ui => settings.ui_font_family.clone(),
                FontTarget::Code => settings.code_font_family.clone(),
            }
        };
        let default_family = match target {
            FontTarget::Ui => crate::theme::default_ui_font(),
            FontTarget::Code => crate::theme::default_mono_font(),
        };
        let choices = self.font_choices(target, cx);
        range
            .filter_map(|ix| {
                let choice = choices.get(ix)?.clone();
                let selected = choice == current;
                let preview: SharedString = choice
                    .clone()
                    .map(SharedString::from)
                    .unwrap_or(SharedString::new_static(default_family));
                let label = choice
                    .clone()
                    .unwrap_or_else(|| "System default".to_string());
                let hover_bg = t.hover_row;
                Some(
                    div()
                        .id(("font-choice", ix))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .w_full()
                        .h(px(30.))
                        .px(px(10.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .when(selected, |d| d.bg(t.selected_row))
                        .when(!selected, |d| d.hover(move |s| s.bg(hover_bg)))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            this.pick_font(target, choice.clone(), cx)
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .font_family(preview)
                                .text_size(px(13.))
                                .text_color(t.text)
                                .child(label),
                        )
                        .when(selected, |d| {
                            d.child(file_icons::ui_icon("check", 12., t.accent))
                        })
                        .into_any_element(),
                )
            })
            .collect()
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
                    .rounded(px(8.))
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
                            cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                let name = name.clone();
                                update_settings(cx, |s| {
                                    s.hosts.retain(|h| h.host != name);
                                    s.tokens.remove(&name);
                                });
                                this.refresh_accounts(cx);
                            }),
                        ),
                    ),
            );
        }
        let body_inner = div()
            .flex()
            .flex_col()
            .w_full()
            .gap(px(12.))
            .p(px(18.))
            .child(self.setting_row("Theme", t, theme_row))
            .child(self.setting_row(
                "Interface font",
                t,
                self.font_button(FontTarget::Ui, t, cx),
            ))
            .when(self.font_picker == Some(FontTarget::Ui), |d| {
                d.child(self.render_font_picker(FontTarget::Ui, t, cx))
            })
            .child(self.setting_row(
                "Code font",
                t,
                self.font_button(FontTarget::Code, t, cx),
            ))
            .when(self.font_picker == Some(FontTarget::Code), |d| {
                d.child(self.render_font_picker(FontTarget::Code, t, cx))
            })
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
                    .child("Optional. Needed for private repositories and higher API limits (GitHub: `repo` + `read:user`; GitLab: `read_api`). Stored locally in settings.json; GITHUB_TOKEN / GITLAB_TOKEN environment variables are also honored."),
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
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(px(8.))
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
        let body = scrollbar::frame(
            div()
                .id("settings-body")
                .flex_1()
                .w_full()
                .min_h(px(0.))
                .overflow_y_scroll()
                .track_scroll(&self.settings_scroll)
                .child(body_inner),
            scrollbar::vertical("settings-scrollbar", &self.settings_scroll, t),
        );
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
                            .py(px(14.))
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
                                ui::ghost_button("settings-x", "", t)
                                    .size(px(26.))
                                    .px(px(0.))
                                    .rounded(px(6.))
                                    .tooltip(ui::tooltip("Close (Esc)"))
                                    .child(file_icons::ui_icon("close", 13., t.text_secondary))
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
                                    .h(px(30.))
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.close_settings(window, cx)
                                    })),
                            )
                            .child(ui::primary_button("settings-save", "Save", t).on_click(
                                cx.listener(|this, _: &ClickEvent, _window, cx| {
                                    this.save_settings(cx)
                                }),
                            )),
                    )
                    .with_animation(
                        "settings-modal-enter",
                        Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint()),
                        |modal, delta| {
                            modal
                                .opacity(0.2 + 0.8 * delta)
                                .mt(px((1.0 - delta) * 12.0))
                        },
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
        let content = div()
            .flex()
            .flex_col()
            .flex_1()
            .w_full()
            .min_w(px(0.))
            .min_h(px(0.))
            .overflow_hidden()
            .child(match self.active_view() {
                Some(view) => div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .w_full()
                    .min_w(px(0.))
                    .min_h(px(0.))
                    .overflow_hidden()
                    .child(view)
                    .into_any_element(),
                None => self.render_home(&t, window, cx),
            })
            .into_any_element();
        div()
            .id("atlas-root")
            .key_context("AtlasApp")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key.as_str() == "escape" {
                    if this.login_open {
                        this.close_login(window, cx);
                    } else if this.settings_open {
                        this.close_settings(window, cx);
                    }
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
            .on_action(cx.listener(|this, _: &OpenLogin, window, cx| this.open_login(window, cx)))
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
            .overflow_hidden()
            .bg(t.window_bg)
            .font_family(crate::theme::ui_font())
            .text_color(t.text_normal)
            .text_size(px(13.))
            .child(self.render_tab_bar(&t, window, cx))
            .when_some(self.render_update_banner(&t, cx), |d, banner| {
                d.child(banner)
            })
            .child(content)
            .child(self.render_status_bar(&t, cx))
            .when(self.login_open, |d| {
                d.child(self.render_login_modal(&t, cx))
            })
            .when(self.settings_open, |d| {
                d.child(self.render_settings(&t, cx))
            })
    }
}
