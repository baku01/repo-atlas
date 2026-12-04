//! The `Provider` abstraction implemented once per hosting service, plus shared JSON helpers.

use std::sync::Arc;

use serde_json::Value;

use crate::error::Result;
use crate::http::Http;
use crate::model::*;
use crate::url::{ProviderKind, RepoRef};

/// Parameters of a commit-log request.
#[derive(Debug, Clone, Default)]
pub struct CommitQuery {
    /// Branch, tag or commit to start from. Empty means the default branch.
    pub git_ref: String,
    /// Restrict to commits touching this path.
    pub path: Option<String>,
    /// Restrict to a given author (login on GitHub, name/e-mail on GitLab).
    pub author: Option<String>,
    /// Ask for commits of every branch (GitLab only; ignored by GitHub).
    pub all_refs: bool,
    /// 1-based page number.
    pub page: u32,
    pub per_page: u32,
}

impl CommitQuery {
    pub fn new(git_ref: &str) -> Self {
        CommitQuery {
            git_ref: git_ref.to_string(),
            page: 1,
            per_page: 100,
            ..Default::default()
        }
    }
}

/// Read-only access to one remote repository. All methods block; call them from a
/// background thread.
pub trait Provider: Send + Sync {
    fn repo_ref(&self) -> &RepoRef;
    fn has_token(&self) -> bool;
    fn repo_info(&self) -> Result<RepoInfo>;
    fn branches(&self, page: u32) -> Result<Page<Branch>>;
    fn tags(&self, page: u32) -> Result<Page<Tag>>;
    fn commits(&self, query: &CommitQuery) -> Result<Page<Commit>>;
    fn commit(&self, sha: &str) -> Result<CommitDetail>;
    /// Entries of one directory (`path` empty for the root).
    fn list_dir(&self, git_ref: &str, path: &str) -> Result<Vec<TreeEntry>>;
    /// Every entry of the repository at `git_ref` (for the quick file finder).
    fn tree(&self, git_ref: &str) -> Result<Tree>;
    fn file(&self, git_ref: &str, path: &str) -> Result<FileContent>;
    fn compare(&self, base: &str, head: &str) -> Result<Compare>;
    fn pulls(&self, filter: ItemFilter, page: u32) -> Result<Page<PullRequest>>;
    fn pull_files(&self, number: u64) -> Result<Vec<FileChange>>;
    fn issues(&self, filter: ItemFilter, page: u32) -> Result<Page<Issue>>;
    fn rate_limit(&self) -> Option<RateLimit>;
}

/// Creates the provider matching `repo.kind`.
pub fn connect(repo: RepoRef, token: Option<String>, http: Arc<Http>) -> Arc<dyn Provider> {
    let token = token.filter(|t| !t.trim().is_empty());
    match repo.kind {
        ProviderKind::GitHub => Arc::new(crate::github::GitHub::new(repo, token, http)),
        ProviderKind::GitLab => Arc::new(crate::gitlab::GitLab::new(repo, token, http)),
    }
}

impl RepoRef {
    pub fn commit_url(&self, sha: &str) -> String {
        match self.kind {
            ProviderKind::GitHub => format!("{}/commit/{sha}", self.web_url()),
            ProviderKind::GitLab => format!("{}/-/commit/{sha}", self.web_url()),
        }
    }

    pub fn blob_url(&self, git_ref: &str, path: &str) -> String {
        let git_ref = crate::util::encode_path(git_ref);
        let path = crate::util::encode_path(path);
        match self.kind {
            ProviderKind::GitHub => format!("{}/blob/{git_ref}/{path}", self.web_url()),
            ProviderKind::GitLab => format!("{}/-/blob/{git_ref}/{path}", self.web_url()),
        }
    }

    pub fn tree_url(&self, git_ref: &str) -> String {
        let git_ref = crate::util::encode_path(git_ref);
        match self.kind {
            ProviderKind::GitHub => format!("{}/tree/{git_ref}", self.web_url()),
            ProviderKind::GitLab => format!("{}/-/tree/{git_ref}", self.web_url()),
        }
    }

    pub fn pull_url(&self, number: u64) -> String {
        match self.kind {
            ProviderKind::GitHub => format!("{}/pull/{number}", self.web_url()),
            ProviderKind::GitLab => format!("{}/-/merge_requests/{number}", self.web_url()),
        }
    }

    pub fn issue_url(&self, number: u64) -> String {
        match self.kind {
            ProviderKind::GitHub => format!("{}/issues/{number}", self.web_url()),
            ProviderKind::GitLab => format!("{}/-/issues/{number}", self.web_url()),
        }
    }

    /// `host[:port]` of the API endpoint, the key used for rate-limit lookups.
    pub fn api_host(&self) -> String {
        let base = self.api_base();
        let rest = base.split_once("://").map(|(_, r)| r).unwrap_or(&base);
        rest.split('/').next().unwrap_or("").to_string()
    }
}

// ---- JSON helpers shared by the provider implementations -------------------------------------

pub(crate) fn s(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or("").to_string()
}

pub(crate) fn opt_s(value: &Value, key: &str) -> Option<String> {
    value[key]
        .as_str()
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

pub(crate) fn u(value: &Value, key: &str) -> u64 {
    value[key].as_u64().unwrap_or(0)
}

pub(crate) fn b(value: &Value, key: &str) -> bool {
    value[key].as_bool().unwrap_or(false)
}

pub(crate) fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn parse_hex_color(text: &str) -> Option<u32> {
    u32::from_str_radix(text.trim_start_matches('#'), 16).ok()
}

pub(crate) fn time_of(value: &Value, key: &str) -> i64 {
    value[key]
        .as_str()
        .and_then(crate::util::parse_iso8601)
        .unwrap_or(0)
}

/// Directories first, then case-insensitive alphabetical order.
pub fn sort_entries(entries: &mut [TreeEntry]) {
    entries.sort_by(|a, b| {
        b.is_dir()
            .cmp(&a.is_dir())
            .then_with(|| a.path.to_lowercase().cmp(&b.path.to_lowercase()))
    });
}

/// Fills in the line statistics of a change from its patch when the API did not provide them.
pub(crate) fn finish_change(change: &mut FileChange) {
    if let Some(patch) = &change.patch {
        let (additions, deletions) = crate::diff::count_changes(patch);
        if change.additions == 0 && change.deletions == 0 {
            change.additions = additions;
            change.deletions = deletions;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_helpers_tolerate_missing_fields() {
        let value: Value = serde_json::json!({"a": "x", "n": 5, "t": true, "list": ["p", 1, "q"]});
        assert_eq!(s(&value, "a"), "x");
        assert_eq!(s(&value, "missing"), "");
        assert_eq!(opt_s(&value, "missing"), None);
        assert_eq!(u(&value, "n"), 5);
        assert!(b(&value, "t"));
        assert_eq!(
            strings(&value["list"]),
            vec!["p".to_string(), "q".to_string()]
        );
        assert_eq!(s(&value["a"]["deep"]["deeper"], "x"), "");
        assert_eq!(parse_hex_color("ff8800"), Some(0xff8800));
    }

    #[test]
    fn entries_sorted_dirs_first() {
        let entry = |path: &str, kind| TreeEntry {
            path: path.to_string(),
            kind,
            size: None,
            sha: String::new(),
        };
        let mut entries = [
            entry("b.txt", EntryKind::File),
            entry("Zdir", EntryKind::Dir),
            entry("a.txt", EntryKind::File),
            entry("adir", EntryKind::Dir),
        ];
        sort_entries(&mut entries);
        let order: Vec<&str> = entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(order, vec!["adir", "Zdir", "a.txt", "b.txt"]);
    }

    #[test]
    fn urls_by_provider() {
        let repo = RepoRef {
            kind: ProviderKind::GitLab,
            scheme: "https".to_string(),
            host: "gitlab.com".to_string(),
            path: "g/p".to_string(),
        };
        assert_eq!(
            repo.commit_url("abc"),
            "https://gitlab.com/g/p/-/commit/abc"
        );
        assert_eq!(repo.api_host(), "gitlab.com");
        let gh = RepoRef {
            kind: ProviderKind::GitHub,
            scheme: "https".to_string(),
            host: "github.com".to_string(),
            path: "a/b".to_string(),
        };
        assert_eq!(gh.api_host(), "api.github.com");
        assert_eq!(
            gh.blob_url("feat/x", "a b.rs"),
            "https://github.com/a/b/blob/feat/x/a%20b.rs"
        );
    }
}
