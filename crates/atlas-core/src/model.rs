//! Provider-neutral data model.

use serde::{Deserialize, Serialize};

use crate::util;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RepoInfo {
    pub full_name: String,
    pub name: String,
    pub description: String,
    pub default_branch: String,
    pub is_private: bool,
    pub archived: bool,
    pub stars: u64,
    pub forks: u64,
    pub open_issues: u64,
    pub language: Option<String>,
    pub license: Option<String>,
    pub web_url: String,
    pub avatar_url: Option<String>,
    pub updated_at: Option<i64>,
    pub topics: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Branch {
    pub name: String,
    pub sha: String,
    pub protected: bool,
    pub is_default: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Tag {
    pub name: String,
    pub sha: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Person {
    pub name: String,
    pub email: Option<String>,
    pub login: Option<String>,
    pub avatar_url: Option<String>,
}

impl Person {
    /// Name to display: the real name when known, otherwise the login.
    pub fn display(&self) -> &str {
        if !self.name.is_empty() {
            &self.name
        } else {
            self.login.as_deref().unwrap_or("unknown")
        }
    }

    /// Up to two initials used for avatar placeholders.
    pub fn initials(&self) -> String {
        let mut out = String::new();
        for word in self.display().split_whitespace().take(2) {
            if let Some(c) = word.chars().next() {
                out.extend(c.to_uppercase());
            }
        }
        if out.is_empty() {
            out.push('?');
        }
        out
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Commit {
    pub sha: String,
    pub parents: Vec<String>,
    pub message: String,
    pub author: Person,
    /// Author date, Unix seconds.
    pub time: i64,
    pub committer: Option<Person>,
    pub web_url: Option<String>,
}

impl Commit {
    pub fn summary(&self) -> &str {
        util::first_line(&self.message)
    }

    /// Message without the summary line and the blank line following it.
    pub fn body(&self) -> &str {
        match self.message.split_once('\n') {
            Some((_, rest)) => rest.trim_matches(['\n', '\r']),
            None => "",
        }
    }

    pub fn is_merge(&self) -> bool {
        self.parents.len() > 1
    }

    pub fn short_sha(&self) -> &str {
        util::short_sha(&self.sha)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EntryKind {
    File,
    Dir,
    Symlink,
    Submodule,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeEntry {
    /// Full path from the repository root, using `/`.
    pub path: String,
    pub kind: EntryKind,
    pub size: Option<u64>,
    pub sha: String,
}

impl TreeEntry {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    pub fn is_dir(&self) -> bool {
        self.kind == EntryKind::Dir
    }
}

#[derive(Debug, Clone, Default)]
pub struct Tree {
    pub entries: Vec<TreeEntry>,
    /// True when the provider truncated the listing (very large repositories).
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    TypeChanged,
}

impl ChangeKind {
    /// Single letter badge (`A`, `M`, `D`, `R`, ...).
    pub fn letter(self) -> &'static str {
        match self {
            ChangeKind::Added => "A",
            ChangeKind::Modified => "M",
            ChangeKind::Deleted => "D",
            ChangeKind::Renamed => "R",
            ChangeKind::Copied => "C",
            ChangeKind::TypeChanged => "T",
        }
    }

    pub fn from_status(status: &str) -> ChangeKind {
        match status {
            "added" | "new" => ChangeKind::Added,
            "removed" | "deleted" => ChangeKind::Deleted,
            "renamed" => ChangeKind::Renamed,
            "copied" => ChangeKind::Copied,
            "changed" | "typechange" => ChangeKind::TypeChanged,
            _ => ChangeKind::Modified,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    pub path: String,
    pub old_path: Option<String>,
    pub kind: ChangeKind,
    pub additions: u32,
    pub deletions: u32,
    /// Unified diff body (hunks only); `None` for binary or oversized files.
    pub patch: Option<String>,
    pub binary: bool,
}

#[derive(Debug, Clone)]
pub struct CommitDetail {
    pub commit: Commit,
    pub files: Vec<FileChange>,
    pub additions: u32,
    pub deletions: u32,
    /// True when the provider capped the list of files.
    pub truncated: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Compare {
    pub ahead_by: u32,
    pub behind_by: u32,
    pub commits: Vec<Commit>,
    pub files: Vec<FileChange>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemState {
    Open,
    Closed,
    Merged,
}

impl ItemState {
    pub fn label(self) -> &'static str {
        match self {
            ItemState::Open => "Open",
            ItemState::Closed => "Closed",
            ItemState::Merged => "Merged",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ItemFilter {
    #[default]
    Open,
    Closed,
    All,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Label {
    pub name: String,
    pub color: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequest {
    pub number: u64,
    pub title: String,
    pub state: ItemState,
    pub draft: bool,
    pub author: Person,
    pub source_branch: String,
    pub target_branch: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub body: String,
    pub web_url: String,
    pub labels: Vec<Label>,
    pub comments: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    pub number: u64,
    pub title: String,
    pub state: ItemState,
    pub author: Person,
    pub created_at: i64,
    pub updated_at: i64,
    pub body: String,
    pub web_url: String,
    pub labels: Vec<Label>,
    pub comments: u32,
}

#[derive(Debug, Clone, Default)]
pub struct FileContent {
    pub bytes: Vec<u8>,
    pub size: u64,
}

impl FileContent {
    /// Heuristic identical to git's: a NUL byte in the first 8000 bytes means binary.
    pub fn is_binary(&self) -> bool {
        let head = &self.bytes[..self.bytes.len().min(8000)];
        head.contains(&0)
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }
}

/// One page of a paginated collection.
#[derive(Debug, Clone)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next_page: Option<u32>,
}

impl<T> Default for Page<T> {
    fn default() -> Self {
        Page {
            items: Vec::new(),
            next_page: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RateLimit {
    pub limit: u32,
    pub remaining: u32,
    /// Unix seconds at which the quota resets.
    pub reset: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commit_message_split() {
        let commit = Commit {
            message: "feat: add thing\n\nlong body\nmore".to_string(),
            ..Default::default()
        };
        assert_eq!(commit.summary(), "feat: add thing");
        assert_eq!(commit.body(), "long body\nmore");
        let single = Commit {
            message: "only".to_string(),
            ..Default::default()
        };
        assert_eq!(single.body(), "");
    }

    #[test]
    fn person_initials() {
        let p = Person {
            name: "ada lovelace".to_string(),
            ..Default::default()
        };
        assert_eq!(p.initials(), "AL");
        assert_eq!(Person::default().initials(), "U");
    }

    #[test]
    fn binary_detection() {
        let bin = FileContent {
            bytes: vec![1, 2, 0, 3],
            size: 4,
        };
        assert!(bin.is_binary());
        let txt = FileContent {
            bytes: b"hello".to_vec(),
            size: 5,
        };
        assert!(!txt.is_binary());
    }
}
