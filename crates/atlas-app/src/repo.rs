//! State and data loading of one open repository tab. Rendering lives in `repo_*.rs` files.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use atlas_core::diff::{self, DiffLine, LineKind, ParsedPatch};
use atlas_core::graph::{self, Graph};
use atlas_core::highlight::{self, Span};
use atlas_core::model::*;
use atlas_core::provider::{CommitQuery, Provider};
use atlas_core::settings::Settings;
use atlas_core::url::{ProviderKind, RepoRef, Target, split_ref_path};
use gpui::{
    AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, ScrollHandle, Subscription,
    UniformListScrollHandle, Window,
};

use crate::settings_global::SettingsGlobal;
use crate::task::run_async;
use crate::text_input::{InputEvent, TextInput};
use crate::theme::Theme;

/// Largest file we try to display (bytes); larger ones are cut at a line boundary.
const MAX_VIEW_BYTES: usize = 2_000_000;
const MAX_REF_PAGES: u32 = 10;
/// Results shown by the quick file finder. Rendering, keyboard navigation and submit must agree,
/// otherwise the selection can move past the last visible row.
pub const FINDER_RESULTS: usize = 50;

#[derive(Debug, Clone)]
pub enum Loadable<T> {
    Idle,
    Loading,
    Ready(T),
    Failed(String),
}

impl<T> Loadable<T> {
    pub fn is_loading(&self) -> bool {
        matches!(self, Loadable::Loading)
    }

    pub fn ready(&self) -> Option<&T> {
        match self {
            Loadable::Ready(value) => Some(value),
            _ => None,
        }
    }

    pub fn error(&self) -> Option<&str> {
        match self {
            Loadable::Failed(message) => Some(message.as_str()),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainTab {
    Graph,
    Files,
    Pulls,
    Issues,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefKind {
    Branch,
    Tag,
}

#[derive(Debug, Clone)]
pub struct RefLabel {
    pub name: String,
    pub kind: RefKind,
    pub is_default: bool,
}

#[derive(Debug, Clone, Default)]
pub struct LogState {
    pub commits: Vec<Commit>,
    pub next_page: Option<u32>,
    pub loading: bool,
    pub error: Option<String>,
}

/// What the right-hand detail panel shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Detail {
    Overview,
    Commit(String),
    Pull(u64),
    Issue(u64),
}

#[derive(Debug, Clone)]
pub struct FlatRow {
    pub path: String,
    pub name: String,
    pub depth: usize,
    pub kind: EntryKind,
    pub expanded: bool,
    pub loading: bool,
}

#[derive(Debug, Clone)]
pub struct OpenFile {
    pub path: String,
    pub size: u64,
    pub binary: bool,
    pub truncated: bool,
    pub language: String,
    pub lines: Vec<Vec<Span>>,
    /// Index of the widest line, used to size the horizontal scroll extent.
    pub widest: usize,
}

pub struct FilesState {
    pub dirs: HashMap<String, Loadable<Vec<TreeEntry>>>,
    pub expanded: HashSet<String>,
    pub flat: Vec<FlatRow>,
    pub selected: Option<String>,
    pub file: Loadable<OpenFile>,
    pub tree_scroll: UniformListScrollHandle,
    pub file_scroll: UniformListScrollHandle,
}

impl FilesState {
    fn new() -> Self {
        FilesState {
            dirs: HashMap::new(),
            expanded: HashSet::new(),
            flat: Vec::new(),
            selected: None,
            file: Loadable::Idle,
            tree_scroll: UniformListScrollHandle::new(),
            file_scroll: UniformListScrollHandle::new(),
        }
    }
}

pub struct ListState<T> {
    pub filter: ItemFilter,
    pub items: Vec<T>,
    pub next_page: Option<u32>,
    pub loading: bool,
    pub loaded: bool,
    pub error: Option<String>,
    pub scroll: UniformListScrollHandle,
}

impl<T> ListState<T> {
    fn new() -> Self {
        ListState {
            filter: ItemFilter::Open,
            items: Vec::new(),
            next_page: None,
            loading: false,
            loaded: false,
            error: None,
            scroll: UniformListScrollHandle::new(),
        }
    }
}

/// One line prepared for the diff list (either layout).
#[derive(Debug, Clone)]
pub struct DiffRow {
    pub header: Option<String>,
    pub left: Option<DiffCell>,
    pub right: Option<DiffCell>,
}

#[derive(Debug, Clone)]
pub struct DiffCell {
    pub kind: LineKind,
    pub number: Option<u32>,
    pub text: String,
    /// Syntax-highlighted runs covering `text` (Zed-style diff highlighting).
    pub spans: Vec<Span>,
    /// Byte range inside `text` that differs from the paired line.
    pub mark: Option<std::ops::Range<usize>>,
}

pub struct DiffState {
    pub title: String,
    pub change: FileChange,
    pub unified: Vec<DiffRow>,
    pub split: Vec<DiffRow>,
    pub dark: bool,
    pub scroll: UniformListScrollHandle,
    /// Longest line (in characters) of either side, used to size the horizontal scroll extent.
    pub widest_chars: usize,
}

pub struct RepoView {
    pub repo: RepoRef,
    pub provider: Arc<dyn Provider>,
    pub focus_handle: FocusHandle,
    pub info: Loadable<RepoInfo>,
    pub branches: Vec<Branch>,
    pub branches_state: Loadable<()>,
    pub tags: Vec<Tag>,
    /// Ref (branch/tag/sha) that Files, search and compare operate on.
    pub current_ref: String,
    pub tab: MainTab,
    pub detail: Detail,
    // commit graph
    pub graph_refs: Vec<String>,
    pub logs: HashMap<String, LogState>,
    pub commits: Vec<Commit>,
    pub graph: Graph,
    pub ref_labels: HashMap<String, Vec<RefLabel>>,
    pub visible: Vec<usize>,
    pub filter: String,
    pub selected_commit: Option<String>,
    pub commit_detail: Loadable<CommitDetail>,
    pub graph_scroll: UniformListScrollHandle,
    pub ref_scroll: UniformListScrollHandle,
    pub detail_scroll: ScrollHandle,
    pub finder_scroll: ScrollHandle,
    pub filter_input: Entity<TextInput>,
    pub ref_filter_input: Entity<TextInput>,
    // diff
    pub diff: Option<DiffState>,
    // files
    pub files: FilesState,
    pub tree: Loadable<Tree>,
    // reviews & issues
    pub pulls: ListState<PullRequest>,
    pub issues: ListState<Issue>,
    pub pull_files: Loadable<Vec<FileChange>>,
    pub notice: Option<String>,
    pub finder_open: bool,
    pub finder_input: Entity<TextInput>,
    pub finder_selected: usize,
    pub left_panel_open: bool,
    pub right_panel_open: bool,
    pub toast: Option<(usize, String, bool)>,
    toast_seq: usize,
    _toast_reset: Option<gpui::Task<()>>,
    pending_target: Option<Target>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<()> for RepoView {}

impl RepoView {
    pub fn new(
        repo: RepoRef,
        provider: Arc<dyn Provider>,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let filter_input = cx
            .new(|cx| TextInput::new("Filter commits (message, author, sha)", cx).clearable(true));
        let ref_filter_input =
            cx.new(|cx| TextInput::new("Filter branches & tags", cx).clearable(true));
        let finder_input = cx.new(|cx| TextInput::new("Go to file…", cx).clearable(true));
        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe_in(
            &finder_input,
            window,
            |this, _input, event: &InputEvent, window, cx| match event {
                InputEvent::Changed => {
                    this.finder_selected = 0;
                    this.finder_scroll.set_offset(gpui::Point::default());
                    cx.notify();
                }
                InputEvent::Cancel => this.close_finder(window, cx),
                InputEvent::Submit => this.finder_submit(window, cx),
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &filter_input,
            window,
            |this, _input, event: &InputEvent, _window, cx| {
                if *event == InputEvent::Changed {
                    this.apply_filter(cx);
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &ref_filter_input,
            window,
            |_this, _input, event: &InputEvent, _window, cx| {
                if *event == InputEvent::Changed {
                    cx.notify();
                }
            },
        ));
        let mut view = RepoView {
            repo,
            provider,
            focus_handle: cx.focus_handle(),
            info: Loadable::Loading,
            branches: Vec::new(),
            branches_state: Loadable::Loading,
            tags: Vec::new(),
            current_ref: String::new(),
            tab: MainTab::Graph,
            detail: Detail::Overview,
            graph_refs: Vec::new(),
            logs: HashMap::new(),
            commits: Vec::new(),
            graph: Graph::default(),
            ref_labels: HashMap::new(),
            visible: Vec::new(),
            filter: String::new(),
            selected_commit: None,
            commit_detail: Loadable::Idle,
            graph_scroll: UniformListScrollHandle::new(),
            ref_scroll: UniformListScrollHandle::new(),
            detail_scroll: ScrollHandle::new(),
            finder_scroll: ScrollHandle::new(),
            filter_input,
            ref_filter_input,
            diff: None,
            files: FilesState::new(),
            tree: Loadable::Idle,
            pulls: ListState::new(),
            issues: ListState::new(),
            pull_files: Loadable::Idle,
            notice: None,
            finder_open: false,
            finder_input,
            finder_selected: 0,
            left_panel_open: true,
            right_panel_open: true,
            toast: None,
            toast_seq: 0,
            _toast_reset: None,
            pending_target: Some(target),
            _subscriptions: subscriptions,
        };
        view.start(cx);
        view
    }

    pub fn show_toast(&mut self, message: impl Into<String>, error: bool, cx: &mut Context<Self>) {
        self.toast_seq += 1;
        let seq = self.toast_seq;
        self.toast = Some((seq, message.into(), error));
        self._toast_reset = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(2200))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.toast.as_ref().is_some_and(|(id, _, _)| *id == seq) {
                    this.toast = None;
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub fn title(&self) -> String {
        self.repo.display()
    }

    pub fn url(&self) -> String {
        self.repo.web_url()
    }

    pub fn reconnect(
        &mut self,
        token: Option<String>,
        http: Arc<atlas_core::http::Http>,
        cx: &mut Context<Self>,
    ) {
        self.provider = atlas_core::provider::connect(self.repo.clone(), token, http);
        self.start(cx);
    }

    pub fn is_gitlab(&self) -> bool {
        self.repo.kind == ProviderKind::GitLab
    }

    fn settings(cx: &Context<Self>) -> Settings {
        cx.global::<SettingsGlobal>().0.clone()
    }

    // ---- initial load --------------------------------------------------------------------------

    /// (Re)loads everything. Cached HTTP responses are reused through ETags.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        self.info = Loadable::Loading;
        self.branches_state = Loadable::Loading;
        self.branches.clear();
        self.tags.clear();
        self.logs.clear();
        self.commits.clear();
        self.graph = Graph::default();
        self.visible.clear();
        self.tree = Loadable::Idle;
        self.pulls = ListState::new();
        self.issues = ListState::new();
        self.notice = None;

        let provider = self.provider.clone();
        run_async(
            cx,
            move || provider.repo_info(),
            |this, result, cx| {
                match result {
                    Ok(info) => {
                        if this.current_ref.is_empty() {
                            this.current_ref = info.default_branch.clone();
                        }
                        if this.graph_refs.is_empty() && !info.default_branch.is_empty() {
                            this.graph_refs.push(info.default_branch.clone());
                        }
                        this.info = Loadable::Ready(info);
                        this.after_info(cx);
                    }
                    Err(error) => {
                        this.info = Loadable::Failed(error.to_string());
                        this.branches_state = Loadable::Idle;
                    }
                }
                cx.notify();
            },
        );
        self.load_ref_page(true, 1, cx);
        self.load_ref_page(false, 1, cx);
    }

    fn after_info(&mut self, cx: &mut Context<Self>) {
        self.reload_logs(cx);
        self.files.dirs.clear();
        self.files.expanded.clear();
        self.files.flat.clear();
        self.load_dir(String::new(), cx);
        self.apply_pending_target(cx);
    }

    fn apply_pending_target(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.pending_target.take() else {
            return;
        };
        let known: Vec<String> = self
            .branches
            .iter()
            .map(|b| b.name.clone())
            .chain(self.tags.iter().map(|t| t.name.clone()))
            .collect();
        match target {
            Target::Root => {}
            Target::Commit(sha) => self.select_commit(&sha, cx),
            Target::Tree(rest) => {
                let (git_ref, path) = split_ref_path(&rest, &known);
                self.set_ref(&git_ref, cx);
                self.tab = MainTab::Files;
                if !path.is_empty() {
                    self.reveal_path(&path, cx);
                }
            }
            Target::Blob(rest) => {
                let (git_ref, path) = split_ref_path(&rest, &known);
                self.set_ref(&git_ref, cx);
                self.tab = MainTab::Files;
                if !path.is_empty() {
                    self.reveal_path(&path, cx);
                    self.open_file(&path, cx);
                }
            }
            Target::Pull(number) => {
                self.tab = MainTab::Pulls;
                // A link may point at a closed / merged item: the default "Open" filter would
                // never list it, leaving the detail panel empty.
                self.pulls.filter = ItemFilter::All;
                self.load_pulls(true, cx);
                self.select_pull(number, cx);
            }
            Target::Issue(number) => {
                self.tab = MainTab::Issues;
                self.issues.filter = ItemFilter::All;
                self.load_issues(true, cx);
                self.detail = Detail::Issue(number);
            }
        }
    }

    fn load_ref_page(&mut self, branches: bool, page: u32, cx: &mut Context<Self>) {
        let provider = self.provider.clone();
        if branches {
            run_async(
                cx,
                move || provider.branches(page),
                move |this, result, cx| {
                    match result {
                        Ok(batch) => {
                            this.branches.extend(batch.items);
                            match batch.next_page {
                                Some(next) if next <= MAX_REF_PAGES => {
                                    this.load_ref_page(true, next, cx)
                                }
                                _ => this.finish_branches(cx),
                            }
                        }
                        Err(error) => {
                            this.branches_state = Loadable::Failed(error.to_string());
                        }
                    }
                    cx.notify();
                },
            );
        } else {
            run_async(
                cx,
                move || provider.tags(page),
                move |this, result, cx| {
                    if let Ok(batch) = result {
                        this.tags.extend(batch.items);
                        if let Some(next) = batch.next_page.filter(|n| *n <= MAX_REF_PAGES / 2) {
                            this.load_ref_page(false, next, cx);
                        }
                        this.rebuild_graph();
                    }
                    cx.notify();
                },
            );
        }
    }

    fn finish_branches(&mut self, cx: &mut Context<Self>) {
        let default_name = self
            .info
            .ready()
            .map(|i| i.default_branch.clone())
            .unwrap_or_default();
        for branch in &mut self.branches {
            branch.is_default = branch.name == default_name || branch.is_default;
        }
        self.branches.sort_by(|a, b| {
            b.is_default
                .cmp(&a.is_default)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        self.branches_state = Loadable::Ready(());
        self.rebuild_graph();
        cx.notify();
    }

    // ---- commit graph --------------------------------------------------------------------------

    fn log_keys(&self) -> Vec<String> {
        if self.is_gitlab() {
            vec!["*".to_string()]
        } else {
            self.graph_refs.clone()
        }
    }

    /// Loads the first page of every log that is shown in the graph.
    pub fn reload_logs(&mut self, cx: &mut Context<Self>) {
        self.logs.clear();
        for key in self.log_keys() {
            self.load_commits(&key, 1, cx);
        }
    }

    fn load_commits(&mut self, key: &str, page: u32, cx: &mut Context<Self>) {
        let provider = self.provider.clone();
        let per_page = Self::settings(cx).graph_page_size.clamp(20, 100);
        let all = key == "*";
        let git_ref = if all { String::new() } else { key.to_string() };
        let key_owned = key.to_string();
        self.logs.entry(key_owned.clone()).or_default().loading = true;
        run_async(
            cx,
            move || {
                let mut query = CommitQuery::new(&git_ref);
                query.page = page;
                query.per_page = per_page;
                query.all_refs = all;
                provider.commits(&query)
            },
            move |this, result, cx| {
                let log = this.logs.entry(key_owned).or_default();
                log.loading = false;
                match result {
                    Ok(batch) => {
                        log.commits.extend(batch.items);
                        log.next_page = batch.next_page;
                        log.error = None;
                    }
                    Err(error) => log.error = Some(error.to_string()),
                }
                this.rebuild_graph();
                cx.notify();
            },
        );
    }

    pub fn can_load_more_commits(&self) -> bool {
        self.logs
            .values()
            .any(|l| l.next_page.is_some() && !l.loading)
    }

    pub fn commits_loading(&self) -> bool {
        self.logs.values().any(|l| l.loading)
    }

    pub fn load_more_commits(&mut self, cx: &mut Context<Self>) {
        let pending: Vec<(String, u32)> = self
            .logs
            .iter()
            .filter(|(_, l)| !l.loading)
            .filter_map(|(k, l)| l.next_page.map(|p| (k.clone(), p)))
            .collect();
        for (key, page) in pending {
            self.load_commits(&key, page, cx);
        }
        cx.notify();
    }

    pub fn toggle_graph_ref(&mut self, name: &str, cx: &mut Context<Self>) {
        if self.is_gitlab() {
            return;
        }
        if let Some(position) = self.graph_refs.iter().position(|r| r == name) {
            if self.graph_refs.len() > 1 {
                self.graph_refs.remove(position);
                self.logs.remove(name);
            }
        } else {
            self.graph_refs.push(name.to_string());
            self.load_commits(name, 1, cx);
        }
        self.rebuild_graph();
        cx.notify();
    }

    /// Shows only `name` in the graph ("solo").
    pub fn solo_graph_ref(&mut self, name: &str, cx: &mut Context<Self>) {
        if self.is_gitlab() {
            return;
        }
        self.graph_refs = vec![name.to_string()];
        self.logs.retain(|key, _| key == name);
        if !self.logs.contains_key(name) {
            self.load_commits(name, 1, cx);
        }
        self.rebuild_graph();
        cx.notify();
    }

    pub fn rebuild_graph(&mut self) {
        let keys = self.log_keys();
        let logs: Vec<Vec<Commit>> = keys
            .iter()
            .filter_map(|key| self.logs.get(key))
            .map(|log| log.commits.clone())
            .collect();
        let ordered = graph::order_commits(logs);
        self.graph = graph::layout(&ordered);
        self.commits = ordered;

        let mut labels: HashMap<String, Vec<RefLabel>> = HashMap::new();
        for branch in &self.branches {
            labels
                .entry(branch.sha.clone())
                .or_default()
                .push(RefLabel {
                    name: branch.name.clone(),
                    kind: RefKind::Branch,
                    is_default: branch.is_default,
                });
        }
        for tag in &self.tags {
            labels.entry(tag.sha.clone()).or_default().push(RefLabel {
                name: tag.name.clone(),
                kind: RefKind::Tag,
                is_default: false,
            });
        }
        self.ref_labels = labels;
        self.recompute_visible();
    }

    pub fn apply_filter(&mut self, cx: &mut Context<Self>) {
        self.filter = self.filter_input.read(cx).text().trim().to_lowercase();
        self.recompute_visible();
    }

    fn recompute_visible(&mut self) {
        let owned = self.filter.clone();
        let needle = owned.as_str();
        if needle.is_empty() {
            self.visible = (0..self.commits.len()).collect();
            return;
        }
        self.visible = self
            .commits
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                c.message.to_lowercase().contains(needle)
                    || c.author.name.to_lowercase().contains(needle)
                    || c.author
                        .login
                        .as_deref()
                        .map(|l| l.to_lowercase().contains(needle))
                        .unwrap_or(false)
                    || c.sha.starts_with(needle)
            })
            .map(|(i, _)| i)
            .collect();
    }

    pub fn is_filtering(&self) -> bool {
        !self.filter.is_empty()
    }

    pub fn select_commit(&mut self, sha: &str, cx: &mut Context<Self>) {
        self.selected_commit = Some(sha.to_string());
        self.detail = Detail::Commit(sha.to_string());
        self.detail_scroll.set_offset(gpui::Point::default());
        self.right_panel_open = true;
        self.diff = None;
        self.commit_detail = Loadable::Loading;
        let provider = self.provider.clone();
        let wanted = sha.to_string();
        let key = sha.to_string();
        run_async(
            cx,
            move || provider.commit(&wanted),
            move |this, result, cx| {
                if this.selected_commit.as_deref() == Some(key.as_str()) {
                    this.commit_detail = match result {
                        Ok(detail) => Loadable::Ready(detail),
                        Err(error) => Loadable::Failed(error.to_string()),
                    };
                    cx.notify();
                }
            },
        );
        cx.notify();
    }

    /// Moves the graph selection by `delta` rows (negative = up) within the visible rows.
    pub fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.visible.is_empty() {
            return;
        }
        let current = self.selected_commit.as_ref().and_then(|sha| {
            self.visible
                .iter()
                .position(|ix| &self.commits[*ix].sha == sha)
        });
        let next = match current {
            Some(position) => (position as isize + delta).clamp(0, self.visible.len() as isize - 1),
            None => 0,
        } as usize;
        let sha = self.commits[self.visible[next]].sha.clone();
        self.graph_scroll
            .scroll_to_item(next, gpui::ScrollStrategy::Nearest);
        self.select_commit(&sha, cx);
    }

    // ---- refs ------------------------------------------------------------------------------------

    /// Switches the ref used by the Files view and quick search.
    pub fn set_ref(&mut self, name: &str, cx: &mut Context<Self>) {
        if name.is_empty() || name == self.current_ref {
            return;
        }
        self.current_ref = name.to_string();
        self.files = FilesState::new();
        self.tree = Loadable::Idle;
        self.load_dir(String::new(), cx);
        cx.notify();
    }

    // ---- diffs ----------------------------------------------------------------------------------

    pub fn open_diff(&mut self, change: FileChange, cx: &mut Context<Self>) {
        let title = match &change.old_path {
            Some(old) if old != &change.path => format!("{old} → {}", change.path),
            _ => change.path.clone(),
        };
        let dark = cx.global::<Theme>().is_dark;
        let parsed = change
            .patch
            .as_deref()
            .map(diff::parse_patch)
            .unwrap_or_default();
        let (unified, split) = build_diff_rows(&change.path, &parsed, dark);
        let widest_chars = widest_diff_chars(&unified);
        self.diff = Some(DiffState {
            title,
            change,
            unified,
            split,
            dark,
            scroll: UniformListScrollHandle::new(),
            widest_chars,
        });
        cx.notify();
    }

    /// Re-highlights the currently open diff when the user switches Dark / Light theme.
    pub fn sync_diff_theme(&mut self, dark: bool) {
        let Some(state) = &mut self.diff else {
            return;
        };
        if state.dark == dark {
            return;
        }
        let parsed = state
            .change
            .patch
            .as_deref()
            .map(diff::parse_patch)
            .unwrap_or_default();
        let (unified, split) = build_diff_rows(&state.change.path, &parsed, dark);
        state.unified = unified;
        state.split = split;
        state.dark = dark;
    }

    pub fn close_diff(&mut self, cx: &mut Context<Self>) {
        if self.diff.take().is_some() {
            cx.notify();
        }
    }

    // ---- files ----------------------------------------------------------------------------------

    pub fn load_dir(&mut self, path: String, cx: &mut Context<Self>) {
        if matches!(
            self.files.dirs.get(&path),
            Some(Loadable::Loading | Loadable::Ready(_))
        ) {
            return;
        }
        self.files.dirs.insert(path.clone(), Loadable::Loading);
        let provider = self.provider.clone();
        let git_ref = self.current_ref.clone();
        let wanted_ref = git_ref.clone();
        let dir = path.clone();
        run_async(
            cx,
            move || provider.list_dir(&git_ref, &dir),
            move |this, result, cx| {
                if this.current_ref != wanted_ref {
                    return;
                }
                this.files.dirs.insert(
                    path,
                    match result {
                        Ok(entries) => Loadable::Ready(entries),
                        Err(error) => Loadable::Failed(error.to_string()),
                    },
                );
                this.rebuild_flat();
                cx.notify();
            },
        );
    }

    pub fn rebuild_flat(&mut self) {
        let mut rows = Vec::new();
        self.flatten_dir("", 0, &mut rows);
        self.files.flat = rows;
    }

    fn flatten_dir(&self, path: &str, depth: usize, out: &mut Vec<FlatRow>) {
        match self.files.dirs.get(path) {
            Some(Loadable::Ready(entries)) => {
                for entry in entries {
                    let expanded = entry.is_dir() && self.files.expanded.contains(&entry.path);
                    let loading = expanded
                        && matches!(
                            self.files.dirs.get(&entry.path),
                            None | Some(Loadable::Loading)
                        );
                    out.push(FlatRow {
                        path: entry.path.clone(),
                        name: entry.name().to_string(),
                        depth,
                        kind: entry.kind,
                        expanded,
                        loading,
                    });
                    if expanded {
                        self.flatten_dir(&entry.path, depth + 1, out);
                    }
                }
            }
            Some(Loadable::Failed(message)) => out.push(FlatRow {
                path: path.to_string(),
                name: format!("Error: {message}"),
                depth,
                kind: EntryKind::File,
                expanded: false,
                loading: false,
            }),
            _ => {}
        }
    }

    pub fn toggle_dir(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.files.expanded.contains(path) {
            self.files.expanded.remove(path);
        } else {
            self.files.expanded.insert(path.to_string());
            self.load_dir(path.to_string(), cx);
        }
        self.rebuild_flat();
        cx.notify();
    }

    /// Expands every parent directory of `path` so the file becomes visible in the tree.
    pub fn reveal_path(&mut self, path: &str, cx: &mut Context<Self>) {
        let mut prefix = String::new();
        let parts: Vec<&str> = path.split('/').collect();
        for part in parts.iter().take(parts.len().saturating_sub(1)) {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(part);
            self.files.expanded.insert(prefix.clone());
            self.load_dir(prefix.clone(), cx);
        }
        self.rebuild_flat();
        self.files.selected = Some(path.to_string());
    }

    pub fn open_file(&mut self, path: &str, cx: &mut Context<Self>) {
        self.files.selected = Some(path.to_string());
        self.files.file = Loadable::Loading;
        self.files.file_scroll = UniformListScrollHandle::new();
        let provider = self.provider.clone();
        let git_ref = self.current_ref.clone();
        let file_path = path.to_string();
        let expected = path.to_string();
        let dark = cx.global::<Theme>().is_dark;
        run_async(
            cx,
            move || {
                provider
                    .file(&git_ref, &file_path)
                    .map(|content| build_open_file(&file_path, content, dark))
            },
            move |this, result, cx| {
                if this.files.selected.as_deref() == Some(expected.as_str()) {
                    this.files.file = match result {
                        Ok(file) => Loadable::Ready(file),
                        Err(error) => Loadable::Failed(error.to_string()),
                    };
                    cx.notify();
                }
            },
        );
        cx.notify();
    }

    /// Loads the recursive file listing (for the quick finder) once per ref.
    pub fn ensure_tree(&mut self, cx: &mut Context<Self>) {
        if matches!(self.tree, Loadable::Loading | Loadable::Ready(_)) {
            return;
        }
        self.tree = Loadable::Loading;
        let provider = self.provider.clone();
        let git_ref = self.current_ref.clone();
        let wanted = git_ref.clone();
        run_async(
            cx,
            move || provider.tree(&git_ref),
            move |this, result, cx| {
                if this.current_ref == wanted {
                    this.tree = match result {
                        Ok(tree) => Loadable::Ready(tree),
                        Err(error) => Loadable::Failed(error.to_string()),
                    };
                    cx.notify();
                }
            },
        );
    }

    // ---- quick file finder -------------------------------------------------------------------

    pub fn open_finder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finder_open = true;
        self.finder_selected = 0;
        self.finder_scroll.set_offset(gpui::Point::default());
        self.finder_input
            .update(cx, |input, cx| input.set_text("", cx));
        self.ensure_tree(cx);
        let handle = self.finder_input.focus_handle(cx);
        handle.focus(window, cx);
        cx.notify();
    }

    pub fn close_finder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.finder_open {
            self.finder_open = false;
            self.focus_handle.focus(window, cx);
            cx.notify();
        }
    }

    /// Best matches of the finder query among every file of the current ref.
    pub fn finder_results(&self, cx: &gpui::App, limit: usize) -> Vec<String> {
        let Some(tree) = self.tree.ready() else {
            return Vec::new();
        };
        let query = self.finder_input.read(cx).text();
        let files: Vec<&TreeEntry> = tree
            .entries
            .iter()
            .filter(|e| matches!(e.kind, EntryKind::File | EntryKind::Symlink))
            .collect();
        atlas_core::fuzzy::rank(&query, &files, |e| e.path.as_str(), limit)
            .into_iter()
            .map(|(index, _)| files[index].path.clone())
            .collect()
    }

    pub fn finder_move(&mut self, delta: isize, cx: &mut Context<Self>) {
        let count = self.finder_results(cx, FINDER_RESULTS).len() as isize;
        if count == 0 {
            return;
        }
        self.finder_selected = (self.finder_selected as isize + delta).clamp(0, count - 1) as usize;
        // Rows are direct children of the finder list, so the index maps to the child.
        self.finder_scroll.scroll_to_item(self.finder_selected);
        cx.notify();
    }

    pub fn finder_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let results = self.finder_results(cx, FINDER_RESULTS);
        if let Some(path) = results.get(self.finder_selected).cloned() {
            self.close_finder(window, cx);
            self.tab = MainTab::Files;
            self.reveal_path(&path, cx);
            self.open_file(&path, cx);
        }
    }

    // ---- pull requests & issues --------------------------------------------------------------------

    pub fn load_pulls(&mut self, reset: bool, cx: &mut Context<Self>) {
        if reset {
            self.pulls.items.clear();
            self.pulls.next_page = None;
            self.pulls.error = None;
        }
        if self.pulls.loading {
            return;
        }
        let page = if reset {
            1
        } else {
            self.pulls.next_page.unwrap_or(1)
        };
        self.pulls.loading = true;
        let provider = self.provider.clone();
        let filter = self.pulls.filter;
        run_async(
            cx,
            move || provider.pulls(filter, page),
            move |this, result, cx| {
                this.pulls.loading = false;
                this.pulls.loaded = true;
                match result {
                    Ok(batch) => {
                        this.pulls.items.extend(batch.items);
                        this.pulls.next_page = batch.next_page;
                    }
                    Err(error) => this.pulls.error = Some(error.to_string()),
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    pub fn load_issues(&mut self, reset: bool, cx: &mut Context<Self>) {
        if reset {
            self.issues.items.clear();
            self.issues.next_page = None;
            self.issues.error = None;
        }
        if self.issues.loading {
            return;
        }
        let page = if reset {
            1
        } else {
            self.issues.next_page.unwrap_or(1)
        };
        self.issues.loading = true;
        let provider = self.provider.clone();
        let filter = self.issues.filter;
        run_async(
            cx,
            move || provider.issues(filter, page),
            move |this, result, cx| {
                this.issues.loading = false;
                this.issues.loaded = true;
                match result {
                    Ok(batch) => {
                        this.issues.items.extend(batch.items);
                        this.issues.next_page = batch.next_page;
                    }
                    Err(error) => this.issues.error = Some(error.to_string()),
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    pub fn select_pull(&mut self, number: u64, cx: &mut Context<Self>) {
        self.detail = Detail::Pull(number);
        self.detail_scroll.set_offset(gpui::Point::default());
        self.right_panel_open = true;
        self.diff = None;
        self.pull_files = Loadable::Loading;
        let provider = self.provider.clone();
        run_async(
            cx,
            move || provider.pull_files(number),
            move |this, result, cx| {
                if this.detail == Detail::Pull(number) {
                    this.pull_files = match result {
                        Ok(files) => Loadable::Ready(files),
                        Err(error) => Loadable::Failed(error.to_string()),
                    };
                    cx.notify();
                }
            },
        );
        cx.notify();
    }

    pub fn set_tab(&mut self, tab: MainTab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.diff = None;
        match tab {
            MainTab::Pulls if !self.pulls.loaded && !self.pulls.loading => {
                self.load_pulls(true, cx)
            }
            MainTab::Issues if !self.issues.loaded && !self.issues.loading => {
                self.load_issues(true, cx)
            }
            _ => {}
        }
        cx.notify();
    }

    /// Re-fetches everything, bypassing nothing: ETag revalidation keeps this cheap.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.files = FilesState::new();
        self.selected_commit = None;
        self.commit_detail = Loadable::Idle;
        self.detail = Detail::Overview;
        self.diff = None;
        self.start(cx);
        cx.notify();
    }

    pub fn error_banner(&self) -> Option<String> {
        if let Some(message) = self.info.error() {
            return Some(message.to_string());
        }
        None
    }
}

// ---- helpers ---------------------------------------------------------------------------------------

fn build_open_file(path: &str, content: FileContent, dark: bool) -> OpenFile {
    let size = content.size;
    let language = highlight::language_name(path);
    if content.is_binary() {
        return OpenFile {
            path: path.to_string(),
            size,
            binary: true,
            truncated: false,
            language,
            lines: Vec::new(),
            widest: 0,
        };
    }
    let mut text = content.text();
    let mut truncated = false;
    if text.len() > MAX_VIEW_BYTES {
        let mut cut = MAX_VIEW_BYTES;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        let cut = text[..cut].rfind('\n').unwrap_or(cut);
        text.truncate(cut);
        truncated = true;
    }
    let lines = highlight::highlight(path, &text, dark);
    let widest = lines
        .iter()
        .enumerate()
        .max_by_key(|(_, spans)| spans.iter().map(|s| s.text.chars().count()).sum::<usize>())
        .map(|(index, _)| index)
        .unwrap_or(0);
    OpenFile {
        path: path.to_string(),
        size,
        binary: false,
        truncated,
        language,
        lines,
        widest,
    }
}

/// Character count of the longest code line in a diff (every cell appears in the unified rows).
fn widest_diff_chars(rows: &[DiffRow]) -> usize {
    rows.iter()
        .flat_map(|row| row.left.iter().chain(row.right.iter()))
        .map(|cell| cell.text.chars().count())
        .max()
        .unwrap_or(0)
}

fn cell(line: &DiffLine, number: Option<u32>, spans: Vec<Span>) -> DiffCell {
    DiffCell {
        kind: line.kind,
        number,
        text: line.text.replace('\t', "    "),
        spans,
        mark: None,
    }
}

/// Builds both presentations (unified and side-by-side) of a parsed patch, with syntax
/// highlighting for old/new code streams (Zed-style) and inline change marks for paired lines.
pub fn build_diff_rows(
    path: &str,
    parsed: &ParsedPatch,
    dark: bool,
) -> (Vec<DiffRow>, Vec<DiffRow>) {
    // Highlight the old (Context + Del) and new (Context + Add) streams independently so
    // multi-line comments and strings maintain proper syntax state across lines.
    let mut old_source = String::new();
    let mut new_source = String::new();
    for hunk in &parsed.hunks {
        for line in &hunk.lines {
            match line.kind {
                LineKind::Context => {
                    old_source.push_str(&line.text);
                    old_source.push('\n');
                    new_source.push_str(&line.text);
                    new_source.push('\n');
                }
                LineKind::Del => {
                    old_source.push_str(&line.text);
                    old_source.push('\n');
                }
                LineKind::Add => {
                    new_source.push_str(&line.text);
                    new_source.push('\n');
                }
                LineKind::Note => {}
            }
        }
    }
    let mut old_spans = highlight::highlight(path, &old_source, dark).into_iter();
    let mut new_spans = highlight::highlight(path, &new_source, dark).into_iter();

    let mut unified: Vec<DiffRow> = Vec::new();
    let mut split: Vec<DiffRow> = Vec::new();
    for hunk in &parsed.hunks {
        let header = DiffRow {
            header: Some(hunk.header.clone()),
            left: None,
            right: None,
        };
        unified.push(header.clone());
        split.push(header);
        let mut index = 0;
        while index < hunk.lines.len() {
            let line = &hunk.lines[index];
            match line.kind {
                LineKind::Context => {
                    let left = cell(line, line.old_no, old_spans.next().unwrap_or_default());
                    let right = cell(line, line.new_no, new_spans.next().unwrap_or_default());
                    unified.push(DiffRow {
                        header: None,
                        left: None,
                        right: Some(DiffCell {
                            number: line.new_no,
                            ..right.clone()
                        }),
                    });
                    split.push(DiffRow {
                        header: None,
                        left: Some(left),
                        right: Some(right),
                    });
                    index += 1;
                }
                LineKind::Note => {
                    let note = cell(line, None, Vec::new());
                    unified.push(DiffRow {
                        header: None,
                        left: None,
                        right: Some(note.clone()),
                    });
                    split.push(DiffRow {
                        header: None,
                        left: None,
                        right: Some(note),
                    });
                    index += 1;
                }
                LineKind::Del | LineKind::Add => {
                    let mut dels: Vec<DiffCell> = Vec::new();
                    let mut adds: Vec<DiffCell> = Vec::new();
                    while index < hunk.lines.len() && hunk.lines[index].kind == LineKind::Del {
                        let l = &hunk.lines[index];
                        dels.push(cell(l, l.old_no, old_spans.next().unwrap_or_default()));
                        index += 1;
                    }
                    while index < hunk.lines.len() && hunk.lines[index].kind == LineKind::Add {
                        let l = &hunk.lines[index];
                        adds.push(cell(l, l.new_no, new_spans.next().unwrap_or_default()));
                        index += 1;
                    }
                    for i in 0..dels.len().min(adds.len()) {
                        let (a, b) = diff::inline_diff(&dels[i].text, &adds[i].text);
                        let whole_a = a.start == 0 && a.end == dels[i].text.len();
                        let whole_b = b.start == 0 && b.end == adds[i].text.len();
                        if !(whole_a && whole_b) {
                            dels[i].mark = Some(a).filter(|r| !r.is_empty());
                            adds[i].mark = Some(b).filter(|r| !r.is_empty());
                        }
                    }
                    for d in &dels {
                        unified.push(DiffRow {
                            header: None,
                            left: Some(d.clone()),
                            right: None,
                        });
                    }
                    for a in &adds {
                        unified.push(DiffRow {
                            header: None,
                            left: None,
                            right: Some(a.clone()),
                        });
                    }
                    for i in 0..dels.len().max(adds.len()) {
                        split.push(DiffRow {
                            header: None,
                            left: dels.get(i).cloned(),
                            right: adds.get(i).cloned(),
                        });
                    }
                }
            }
        }
    }
    (unified, split)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATCH: &str = "@@ -1,3 +1,3 @@\n keep\n-let a = 1;\n+let a = 2;\n tail";

    #[test]
    fn unified_and_split_rows_have_expected_shape() {
        let parsed = diff::parse_patch(PATCH);
        let (unified, split) = build_diff_rows("demo.rs", &parsed, true);
        // header + context + del + add + context
        assert_eq!(unified.len(), 5);
        // header + context + paired change + context
        assert_eq!(split.len(), 4);
        let paired = &split[2];
        assert!(paired.left.as_ref().unwrap().mark.is_some());
        assert!(paired.right.as_ref().unwrap().mark.is_some());
        assert!(paired.left.as_ref().unwrap().spans.len() > 1);
        assert!(paired.right.as_ref().unwrap().spans.len() > 1);
        assert_eq!(unified[2].left.as_ref().unwrap().text, "let a = 1;");
        assert_eq!(unified[3].right.as_ref().unwrap().number, Some(2));
    }

    #[test]
    fn completely_different_lines_are_not_marked() {
        let parsed = diff::parse_patch("@@ -1 +1 @@\n-abc\n+xyz");
        let (_, split) = build_diff_rows("demo.txt", &parsed, true);
        assert!(split[1].left.as_ref().unwrap().mark.is_none());
    }

    #[test]
    fn open_file_detects_binary_and_widest_line() {
        let binary = build_open_file(
            "a.bin",
            FileContent {
                bytes: vec![0, 1, 2],
                size: 3,
            },
            true,
        );
        assert!(binary.binary);
        let text = build_open_file(
            "a.txt",
            FileContent {
                bytes: b"a\nlonger line\nb".to_vec(),
                size: 15,
            },
            true,
        );
        assert_eq!(text.lines.len(), 3);
        assert_eq!(text.widest, 1);
    }
}
