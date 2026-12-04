//! GitHub (github.com and GitHub Enterprise Server) implementation over the REST API.

use std::sync::Arc;

use serde_json::Value;

use crate::error::{Error, Result};
use crate::http::{Http, Response};
use crate::model::*;
use crate::provider::{
    CommitQuery, Provider, b, finish_change, opt_s, parse_hex_color, s, sort_entries, time_of, u,
};
use crate::url::RepoRef;
use crate::util::{encode_component, encode_path};

const ACCEPT_JSON: &str = "application/vnd.github+json";
const ACCEPT_RAW: &str = "application/vnd.github.raw+json";
const MAX_FILE_PAGES: u32 = 10;

pub struct GitHub {
    repo: RepoRef,
    token: Option<String>,
    http: Arc<Http>,
    base: String,
}

impl GitHub {
    pub fn new(repo: RepoRef, token: Option<String>, http: Arc<Http>) -> Self {
        let base = format!("{}/repos/{}", repo.api_base(), repo.path);
        GitHub {
            repo,
            token,
            http,
            base,
        }
    }

    fn request(&self, url: &str, accept: &str) -> Result<Response> {
        let auth = self.token.as_ref().map(|t| format!("Bearer {t}"));
        let mut headers: Vec<(&str, &str)> =
            vec![("Accept", accept), ("X-GitHub-Api-Version", "2022-11-28")];
        if let Some(value) = &auth {
            headers.push(("Authorization", value.as_str()));
        }
        self.http.get(url, &headers)
    }

    fn json(&self, url: &str) -> Result<(Value, Response)> {
        let response = self.request(url, ACCEPT_JSON)?;
        let value = response.json()?;
        Ok((value, response))
    }

    fn page_url(&self, suffix: &str, page: u32) -> String {
        let joiner = if suffix.contains('?') { '&' } else { '?' };
        format!(
            "{}{suffix}{joiner}per_page=100&page={}",
            self.base,
            page.max(1)
        )
    }
}

fn person(side: &Value, user: &Value) -> Person {
    Person {
        name: s(side, "name"),
        email: opt_s(side, "email"),
        login: opt_s(user, "login"),
        avatar_url: opt_s(user, "avatar_url"),
    }
}

fn commit_from(value: &Value) -> Commit {
    let inner = &value["commit"];
    Commit {
        sha: s(value, "sha"),
        parents: value["parents"]
            .as_array()
            .map(|items| items.iter().map(|p| s(p, "sha")).collect())
            .unwrap_or_default(),
        message: s(inner, "message"),
        author: person(&inner["author"], &value["author"]),
        time: time_of(&inner["author"], "date"),
        committer: Some(person(&inner["committer"], &value["committer"])),
        web_url: opt_s(value, "html_url"),
    }
}

fn change_from(value: &Value) -> FileChange {
    let kind = ChangeKind::from_status(value["status"].as_str().unwrap_or("modified"));
    let patch = opt_s(value, "patch");
    let additions = u(value, "additions") as u32;
    let deletions = u(value, "deletions") as u32;
    let binary = patch.is_none()
        && additions == 0
        && deletions == 0
        && matches!(kind, ChangeKind::Added | ChangeKind::Modified);
    let mut change = FileChange {
        path: s(value, "filename"),
        old_path: opt_s(value, "previous_filename"),
        kind,
        additions,
        deletions,
        patch,
        binary,
    };
    finish_change(&mut change);
    change
}

fn labels_from(value: &Value) -> Vec<Label> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .map(|l| Label {
                    name: s(l, "name"),
                    color: opt_s(l, "color").and_then(|c| parse_hex_color(&c)),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn author_from(user: &Value) -> Person {
    Person {
        name: String::new(),
        email: None,
        login: opt_s(user, "login"),
        avatar_url: opt_s(user, "avatar_url"),
    }
}

fn state_param(filter: ItemFilter) -> &'static str {
    match filter {
        ItemFilter::Open => "open",
        ItemFilter::Closed => "closed",
        ItemFilter::All => "all",
    }
}

impl Provider for GitHub {
    fn repo_ref(&self) -> &RepoRef {
        &self.repo
    }

    fn has_token(&self) -> bool {
        self.token.is_some()
    }

    fn repo_info(&self) -> Result<RepoInfo> {
        let (v, _) = self.json(&self.base).map_err(|error| match error {
            Error::NotFound(_) => Error::NotFound(format!(
                "{} — repository not found, or it is private and needs an access token",
                self.repo.path
            )),
            other => other,
        })?;
        Ok(RepoInfo {
            full_name: s(&v, "full_name"),
            name: s(&v, "name"),
            description: s(&v, "description"),
            default_branch: s(&v, "default_branch"),
            is_private: b(&v, "private"),
            archived: b(&v, "archived"),
            stars: u(&v, "stargazers_count"),
            forks: u(&v, "forks_count"),
            open_issues: u(&v, "open_issues_count"),
            language: opt_s(&v, "language"),
            license: opt_s(&v["license"], "spdx_id").or_else(|| opt_s(&v["license"], "name")),
            web_url: s(&v, "html_url"),
            avatar_url: opt_s(&v["owner"], "avatar_url"),
            updated_at: Some(time_of(&v, "pushed_at")).filter(|t| *t > 0),
            topics: crate::provider::strings(&v["topics"]),
        })
    }

    fn branches(&self, page: u32) -> Result<Page<Branch>> {
        let (v, response) = self.json(&self.page_url("/branches", page))?;
        let items = v
            .as_array()
            .map(|list| {
                list.iter()
                    .map(|item| Branch {
                        name: s(item, "name"),
                        sha: s(&item["commit"], "sha"),
                        protected: b(item, "protected"),
                        is_default: false,
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(Page {
            items,
            next_page: response.next_page(),
        })
    }

    fn tags(&self, page: u32) -> Result<Page<Tag>> {
        let (v, response) = self.json(&self.page_url("/tags", page))?;
        let items = v
            .as_array()
            .map(|list| {
                list.iter()
                    .map(|item| Tag {
                        name: s(item, "name"),
                        sha: s(&item["commit"], "sha"),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(Page {
            items,
            next_page: response.next_page(),
        })
    }

    fn commits(&self, query: &CommitQuery) -> Result<Page<Commit>> {
        let mut suffix = String::from("/commits?");
        if !query.git_ref.is_empty() {
            suffix.push_str(&format!("sha={}&", encode_component(&query.git_ref)));
        }
        if let Some(path) = &query.path
            && !path.is_empty()
        {
            suffix.push_str(&format!("path={}&", encode_component(path)));
        }
        if let Some(author) = &query.author
            && !author.is_empty()
        {
            suffix.push_str(&format!("author={}&", encode_component(author)));
        }
        let per_page = query.per_page.clamp(1, 100);
        let url = format!(
            "{}{suffix}per_page={per_page}&page={}",
            self.base,
            query.page.max(1)
        );
        let (v, response) = self.json(&url)?;
        let items = v
            .as_array()
            .map(|list| list.iter().map(commit_from).collect())
            .unwrap_or_default();
        Ok(Page {
            items,
            next_page: response.next_page(),
        })
    }

    fn commit(&self, sha: &str) -> Result<CommitDetail> {
        let url = format!("{}/commits/{}", self.base, encode_component(sha));
        let (v, mut response) = self.json(&url)?;
        let commit = commit_from(&v);
        let mut files: Vec<FileChange> = v["files"]
            .as_array()
            .map(|list| list.iter().map(change_from).collect())
            .unwrap_or_default();
        let mut pages = 1;
        let mut truncated = false;
        while let Some(next) = response.next_page() {
            if pages >= MAX_FILE_PAGES {
                truncated = true;
                break;
            }
            let page_url = format!("{url}?page={next}");
            let (extra, next_response) = self.json(&page_url)?;
            if let Some(list) = extra["files"].as_array() {
                files.extend(list.iter().map(change_from));
            }
            response = next_response;
            pages += 1;
        }
        let additions = u(&v["stats"], "additions") as u32;
        let deletions = u(&v["stats"], "deletions") as u32;
        Ok(CommitDetail {
            commit,
            files,
            additions,
            deletions,
            truncated,
        })
    }

    fn list_dir(&self, git_ref: &str, path: &str) -> Result<Vec<TreeEntry>> {
        let mut url = format!("{}/contents", self.base);
        if !path.is_empty() {
            url.push('/');
            url.push_str(&encode_path(path));
        }
        if !git_ref.is_empty() {
            url.push_str(&format!("?ref={}", encode_component(git_ref)));
        }
        let (v, _) = self.json(&url)?;
        let Some(list) = v.as_array() else {
            return Err(Error::Invalid(format!("'{path}' is not a directory")));
        };
        let mut entries: Vec<TreeEntry> = list
            .iter()
            .map(|item| TreeEntry {
                path: s(item, "path"),
                kind: match item["type"].as_str().unwrap_or("file") {
                    "dir" => EntryKind::Dir,
                    "symlink" => EntryKind::Symlink,
                    "submodule" => EntryKind::Submodule,
                    _ => EntryKind::File,
                },
                size: item["size"].as_u64(),
                sha: s(item, "sha"),
            })
            .collect();
        sort_entries(&mut entries);
        Ok(entries)
    }

    fn tree(&self, git_ref: &str) -> Result<Tree> {
        let target = if git_ref.is_empty() { "HEAD" } else { git_ref };
        let url = format!(
            "{}/git/trees/{}?recursive=1",
            self.base,
            encode_component(target)
        );
        let (v, _) = self.json(&url)?;
        let entries = v["tree"]
            .as_array()
            .map(|list| {
                list.iter()
                    .map(|item| TreeEntry {
                        path: s(item, "path"),
                        kind: match (
                            item["type"].as_str().unwrap_or("blob"),
                            item["mode"].as_str(),
                        ) {
                            ("tree", _) => EntryKind::Dir,
                            ("commit", _) => EntryKind::Submodule,
                            (_, Some("120000")) => EntryKind::Symlink,
                            _ => EntryKind::File,
                        },
                        size: item["size"].as_u64(),
                        sha: s(item, "sha"),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(Tree {
            entries,
            truncated: b(&v, "truncated"),
        })
    }

    fn file(&self, git_ref: &str, path: &str) -> Result<FileContent> {
        let mut url = format!("{}/contents/{}", self.base, encode_path(path));
        if !git_ref.is_empty() {
            url.push_str(&format!("?ref={}", encode_component(git_ref)));
        }
        let response = self.request(&url, ACCEPT_RAW)?;
        let size = response.body.len() as u64;
        Ok(FileContent {
            bytes: response.body,
            size,
        })
    }

    fn compare(&self, base: &str, head: &str) -> Result<Compare> {
        let url = format!(
            "{}/compare/{}...{}",
            self.base,
            encode_component(base),
            encode_component(head)
        );
        let (v, _) = self.json(&url)?;
        Ok(Compare {
            ahead_by: u(&v, "ahead_by") as u32,
            behind_by: u(&v, "behind_by") as u32,
            commits: v["commits"]
                .as_array()
                .map(|list| list.iter().map(commit_from).collect())
                .unwrap_or_default(),
            files: v["files"]
                .as_array()
                .map(|list| list.iter().map(change_from).collect())
                .unwrap_or_default(),
        })
    }

    fn pulls(&self, filter: ItemFilter, page: u32) -> Result<Page<PullRequest>> {
        let suffix = format!("/pulls?state={}", state_param(filter));
        let (v, response) = self.json(&self.page_url(&suffix, page))?;
        let items = v
            .as_array()
            .map(|list| {
                list.iter()
                    .map(|item| {
                        let merged = item["merged_at"].as_str().is_some();
                        let state = if merged {
                            ItemState::Merged
                        } else if item["state"].as_str() == Some("closed") {
                            ItemState::Closed
                        } else {
                            ItemState::Open
                        };
                        PullRequest {
                            number: u(item, "number"),
                            title: s(item, "title"),
                            state,
                            draft: b(item, "draft"),
                            author: author_from(&item["user"]),
                            source_branch: s(&item["head"], "ref"),
                            target_branch: s(&item["base"], "ref"),
                            created_at: time_of(item, "created_at"),
                            updated_at: time_of(item, "updated_at"),
                            body: s(item, "body"),
                            web_url: s(item, "html_url"),
                            labels: labels_from(&item["labels"]),
                            comments: 0,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(Page {
            items,
            next_page: response.next_page(),
        })
    }

    fn pull_files(&self, number: u64) -> Result<Vec<FileChange>> {
        let mut files = Vec::new();
        let mut page = 1;
        loop {
            let suffix = format!("/pulls/{number}/files");
            let (v, response) = self.json(&self.page_url(&suffix, page))?;
            if let Some(list) = v.as_array() {
                files.extend(list.iter().map(change_from));
            }
            match response.next_page() {
                Some(next) if page < 30 => page = next,
                _ => break,
            }
        }
        Ok(files)
    }

    fn issues(&self, filter: ItemFilter, page: u32) -> Result<Page<Issue>> {
        let suffix = format!("/issues?state={}", state_param(filter));
        let (v, response) = self.json(&self.page_url(&suffix, page))?;
        let items = v
            .as_array()
            .map(|list| {
                list.iter()
                    // The issues endpoint also returns pull requests; skip those.
                    .filter(|item| item.get("pull_request").is_none())
                    .map(|item| Issue {
                        number: u(item, "number"),
                        title: s(item, "title"),
                        state: if item["state"].as_str() == Some("closed") {
                            ItemState::Closed
                        } else {
                            ItemState::Open
                        },
                        author: author_from(&item["user"]),
                        created_at: time_of(item, "created_at"),
                        updated_at: time_of(item, "updated_at"),
                        body: s(item, "body"),
                        web_url: s(item, "html_url"),
                        labels: labels_from(&item["labels"]),
                        comments: u(item, "comments") as u32,
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(Page {
            items,
            next_page: response.next_page(),
        })
    }

    fn rate_limit(&self) -> Option<RateLimit> {
        self.http.rate_limit(&self.repo.api_host())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_commit_payload() {
        let value = serde_json::json!({
            "sha": "abc",
            "html_url": "https://github.com/a/b/commit/abc",
            "parents": [{"sha": "p1"}, {"sha": "p2"}],
            "commit": {
                "message": "subject\n\nbody",
                "author": {"name": "Ada", "email": "ada@x.org", "date": "2000-03-01T00:00:00Z"},
                "committer": {"name": "GitHub", "email": "noreply@github.com", "date": "2000-03-01T00:00:01Z"}
            },
            "author": {"login": "ada", "avatar_url": "https://a/b.png"}
        });
        let commit = commit_from(&value);
        assert_eq!(commit.parents, vec!["p1".to_string(), "p2".to_string()]);
        assert_eq!(commit.summary(), "subject");
        assert_eq!(commit.author.login.as_deref(), Some("ada"));
        assert_eq!(commit.time, 951_868_800);
        assert!(commit.is_merge());
    }

    #[test]
    fn parses_file_change() {
        let value = serde_json::json!({
            "filename": "src/a.rs",
            "status": "renamed",
            "previous_filename": "src/b.rs",
            "additions": 0,
            "deletions": 0
        });
        let change = change_from(&value);
        assert_eq!(change.kind, ChangeKind::Renamed);
        assert_eq!(change.old_path.as_deref(), Some("src/b.rs"));
        assert!(!change.binary);

        let binary = change_from(&serde_json::json!({"filename": "x.png", "status": "added"}));
        assert!(binary.binary);

        let with_patch = change_from(
            &serde_json::json!({"filename": "x.rs", "status": "modified", "patch": "@@ -1 +1 @@\n-a\n+b"}),
        );
        assert_eq!((with_patch.additions, with_patch.deletions), (1, 1));
    }
}
