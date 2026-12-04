//! GitLab (gitlab.com and self-managed) implementation over REST API v4.

use std::sync::Arc;

use serde_json::Value;

use crate::error::{Error, Result};
use crate::http::{Http, Response};
use crate::model::*;
use crate::provider::{
    CommitQuery, Provider, b, finish_change, opt_s, s, sort_entries, strings, time_of, u,
};
use crate::url::RepoRef;
use crate::util::{encode_component, parse_iso8601};

const MAX_PAGES: u32 = 100;
const MAX_DIFF_PAGES: u32 = 30;

pub struct GitLab {
    repo: RepoRef,
    token: Option<String>,
    http: Arc<Http>,
    /// `<api>/projects/<url-encoded path>`
    base: String,
}

impl GitLab {
    pub fn new(repo: RepoRef, token: Option<String>, http: Arc<Http>) -> Self {
        let base = format!(
            "{}/projects/{}",
            repo.api_base(),
            encode_component(&repo.path)
        );
        GitLab {
            repo,
            token,
            http,
            base,
        }
    }

    fn request(&self, url: &str) -> Result<Response> {
        let mut headers: Vec<(&str, &str)> = vec![("Accept", "application/json")];
        if let Some(token) = &self.token {
            headers.push(("PRIVATE-TOKEN", token.as_str()));
        }
        self.http.get(url, &headers)
    }

    fn json(&self, url: &str) -> Result<(Value, Response)> {
        let response = self.request(url)?;
        let value = response.json()?;
        Ok((value, response))
    }

    fn paged(&self, suffix: &str, page: u32) -> String {
        let joiner = if suffix.contains('?') { '&' } else { '?' };
        format!(
            "{}{suffix}{joiner}per_page=100&page={}",
            self.base,
            page.max(1)
        )
    }

    /// Follows `X-Next-Page` and collects every JSON array item.
    fn collect_pages(&self, suffix: &str, max_pages: u32) -> Result<(Vec<Value>, bool)> {
        let mut out = Vec::new();
        let mut page = 1;
        let mut truncated = false;
        loop {
            let (value, response) = self.json(&self.paged(suffix, page))?;
            if let Some(list) = value.as_array() {
                out.extend(list.iter().cloned());
            }
            match response.next_page() {
                Some(next) if page < max_pages => page = next,
                Some(_) => {
                    truncated = true;
                    break;
                }
                None => break,
            }
        }
        Ok((out, truncated))
    }
}

fn person(name: &str, email: &str) -> Person {
    Person {
        name: name.to_string(),
        email: Some(email.to_string()).filter(|e| !e.is_empty()),
        login: None,
        avatar_url: None,
    }
}

fn commit_from(value: &Value) -> Commit {
    let author_date = s(value, "authored_date");
    let time = parse_iso8601(&author_date)
        .or_else(|| parse_iso8601(&s(value, "created_at")))
        .unwrap_or(0);
    let message = {
        let full = s(value, "message");
        if full.is_empty() {
            s(value, "title")
        } else {
            full
        }
    };
    Commit {
        sha: s(value, "id"),
        parents: strings(&value["parent_ids"]),
        message,
        author: person(&s(value, "author_name"), &s(value, "author_email")),
        time,
        committer: Some(person(
            &s(value, "committer_name"),
            &s(value, "committer_email"),
        )),
        web_url: opt_s(value, "web_url"),
    }
}

fn change_from(value: &Value) -> FileChange {
    let new_path = s(value, "new_path");
    let old_path = s(value, "old_path");
    let kind = if b(value, "new_file") {
        ChangeKind::Added
    } else if b(value, "deleted_file") {
        ChangeKind::Deleted
    } else if b(value, "renamed_file") {
        ChangeKind::Renamed
    } else {
        ChangeKind::Modified
    };
    let patch = opt_s(value, "diff");
    let binary = patch.is_none()
        && !b(value, "too_large")
        && matches!(kind, ChangeKind::Added | ChangeKind::Modified);
    let mut change = FileChange {
        path: if new_path.is_empty() {
            old_path.clone()
        } else {
            new_path.clone()
        },
        old_path: if old_path != new_path && !old_path.is_empty() {
            Some(old_path)
        } else {
            None
        },
        kind,
        additions: 0,
        deletions: 0,
        patch,
        binary,
    };
    finish_change(&mut change);
    change
}

fn labels_from(value: &Value) -> Vec<Label> {
    strings(value)
        .into_iter()
        .map(|name| Label { name, color: None })
        .collect()
}

fn author_from(user: &Value) -> Person {
    Person {
        name: s(user, "name"),
        email: None,
        login: opt_s(user, "username"),
        avatar_url: opt_s(user, "avatar_url"),
    }
}

fn state_param(filter: ItemFilter) -> &'static str {
    match filter {
        ItemFilter::Open => "opened",
        ItemFilter::Closed => "closed",
        ItemFilter::All => "all",
    }
}

fn item_state(state: &str) -> ItemState {
    match state {
        "merged" => ItemState::Merged,
        "closed" | "locked" => ItemState::Closed,
        _ => ItemState::Open,
    }
}

fn entries_from(list: &[Value]) -> Vec<TreeEntry> {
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
            size: None,
            sha: s(item, "id"),
        })
        .collect()
}

impl Provider for GitLab {
    fn repo_ref(&self) -> &RepoRef {
        &self.repo
    }

    fn has_token(&self) -> bool {
        self.token.is_some()
    }

    fn repo_info(&self) -> Result<RepoInfo> {
        let (v, _) = self.json(&self.base).map_err(|error| match error {
            Error::NotFound(_) => Error::NotFound(format!(
                "{} — project not found, or it is private and needs an access token",
                self.repo.path
            )),
            other => other,
        })?;
        Ok(RepoInfo {
            full_name: s(&v, "path_with_namespace"),
            name: s(&v, "name"),
            description: s(&v, "description"),
            default_branch: s(&v, "default_branch"),
            is_private: v["visibility"].as_str().unwrap_or("public") != "public",
            archived: b(&v, "archived"),
            stars: u(&v, "star_count"),
            forks: u(&v, "forks_count"),
            open_issues: u(&v, "open_issues_count"),
            language: None,
            license: opt_s(&v["license"], "nickname").or_else(|| opt_s(&v["license"], "name")),
            web_url: s(&v, "web_url"),
            avatar_url: opt_s(&v, "avatar_url"),
            updated_at: Some(time_of(&v, "last_activity_at")).filter(|t| *t > 0),
            topics: strings(&v["topics"]),
        })
    }

    fn branches(&self, page: u32) -> Result<Page<Branch>> {
        let (v, response) = self.json(&self.paged("/repository/branches", page))?;
        let items = v
            .as_array()
            .map(|list| {
                list.iter()
                    .map(|item| Branch {
                        name: s(item, "name"),
                        sha: s(&item["commit"], "id"),
                        protected: b(item, "protected"),
                        is_default: b(item, "default"),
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
        let (v, response) = self.json(&self.paged("/repository/tags", page))?;
        let items = v
            .as_array()
            .map(|list| {
                list.iter()
                    .map(|item| Tag {
                        name: s(item, "name"),
                        sha: s(&item["commit"], "id"),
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
        let mut suffix = String::from("/repository/commits?");
        if query.all_refs {
            suffix.push_str("all=true&");
        } else if !query.git_ref.is_empty() {
            suffix.push_str(&format!("ref_name={}&", encode_component(&query.git_ref)));
        }
        if let Some(path) = &query.path
            && !path.is_empty()
        {
            suffix.push_str(&format!("path={}&", encode_component(path)));
        }
        let per_page = query.per_page.clamp(1, 100);
        let url = format!(
            "{}{suffix}per_page={per_page}&page={}",
            self.base,
            query.page.max(1)
        );
        let (v, response) = self.json(&url)?;
        let mut items: Vec<Commit> = v
            .as_array()
            .map(|list| list.iter().map(commit_from).collect())
            .unwrap_or_default();
        if let Some(author) = &query.author {
            let needle = author.to_lowercase();
            items.retain(|c| {
                c.author.name.to_lowercase().contains(&needle)
                    || c.author
                        .email
                        .as_deref()
                        .map(|e| e.to_lowercase().contains(&needle))
                        .unwrap_or(false)
            });
        }
        Ok(Page {
            items,
            next_page: response.next_page(),
        })
    }

    fn commit(&self, sha: &str) -> Result<CommitDetail> {
        let id = encode_component(sha);
        let (v, _) = self.json(&format!("{}/repository/commits/{id}", self.base))?;
        let commit = commit_from(&v);
        let suffix = format!("/repository/commits/{id}/diff");
        let (diffs, truncated) = self.collect_pages(&suffix, MAX_DIFF_PAGES)?;
        let files: Vec<FileChange> = diffs.iter().map(change_from).collect();
        let additions: u32 = files.iter().map(|f| f.additions).sum();
        let deletions: u32 = files.iter().map(|f| f.deletions).sum();
        Ok(CommitDetail {
            commit,
            files,
            additions,
            deletions,
            truncated,
        })
    }

    fn list_dir(&self, git_ref: &str, path: &str) -> Result<Vec<TreeEntry>> {
        let mut suffix = String::from("/repository/tree?");
        if !path.is_empty() {
            suffix.push_str(&format!("path={}&", encode_component(path)));
        }
        if !git_ref.is_empty() {
            suffix.push_str(&format!("ref={}&", encode_component(git_ref)));
        }
        let (list, _) = self.collect_pages(suffix.trim_end_matches('&'), MAX_PAGES)?;
        let mut entries = entries_from(&list);
        sort_entries(&mut entries);
        Ok(entries)
    }

    fn tree(&self, git_ref: &str) -> Result<Tree> {
        let mut suffix = String::from("/repository/tree?recursive=true&");
        if !git_ref.is_empty() {
            suffix.push_str(&format!("ref={}&", encode_component(git_ref)));
        }
        let (list, truncated) = self.collect_pages(suffix.trim_end_matches('&'), MAX_PAGES)?;
        Ok(Tree {
            entries: entries_from(&list),
            truncated,
        })
    }

    fn file(&self, git_ref: &str, path: &str) -> Result<FileContent> {
        let mut url = format!(
            "{}/repository/files/{}/raw",
            self.base,
            encode_component(path)
        );
        let reference = if git_ref.is_empty() { "HEAD" } else { git_ref };
        url.push_str(&format!("?ref={}", encode_component(reference)));
        let response = self.request(&url)?;
        let size = response.body.len() as u64;
        Ok(FileContent {
            bytes: response.body,
            size,
        })
    }

    fn compare(&self, base: &str, head: &str) -> Result<Compare> {
        let url = format!(
            "{}/repository/compare?from={}&to={}",
            self.base,
            encode_component(base),
            encode_component(head)
        );
        let (v, _) = self.json(&url)?;
        let commits: Vec<Commit> = v["commits"]
            .as_array()
            .map(|list| list.iter().map(commit_from).collect())
            .unwrap_or_default();
        Ok(Compare {
            ahead_by: commits.len() as u32,
            behind_by: 0,
            commits,
            files: v["diffs"]
                .as_array()
                .map(|list| list.iter().map(change_from).collect())
                .unwrap_or_default(),
        })
    }

    fn pulls(&self, filter: ItemFilter, page: u32) -> Result<Page<PullRequest>> {
        let suffix = format!("/merge_requests?state={}", state_param(filter));
        let (v, response) = self.json(&self.paged(&suffix, page))?;
        let items = v
            .as_array()
            .map(|list| {
                list.iter()
                    .map(|item| PullRequest {
                        number: u(item, "iid"),
                        title: s(item, "title"),
                        state: item_state(item["state"].as_str().unwrap_or("opened")),
                        draft: b(item, "draft") || b(item, "work_in_progress"),
                        author: author_from(&item["author"]),
                        source_branch: s(item, "source_branch"),
                        target_branch: s(item, "target_branch"),
                        created_at: time_of(item, "created_at"),
                        updated_at: time_of(item, "updated_at"),
                        body: s(item, "description"),
                        web_url: s(item, "web_url"),
                        labels: labels_from(&item["labels"]),
                        comments: u(item, "user_notes_count") as u32,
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
        let suffix = format!("/merge_requests/{number}/diffs");
        match self.collect_pages(&suffix, MAX_DIFF_PAGES) {
            Ok((list, _)) => Ok(list.iter().map(change_from).collect()),
            Err(Error::NotFound(_)) => {
                // Older GitLab versions only expose the non-paginated /changes endpoint.
                let url = format!("{}/merge_requests/{number}/changes", self.base);
                let (v, _) = self.json(&url)?;
                Ok(v["changes"]
                    .as_array()
                    .map(|list| list.iter().map(change_from).collect())
                    .unwrap_or_default())
            }
            Err(other) => Err(other),
        }
    }

    fn issues(&self, filter: ItemFilter, page: u32) -> Result<Page<Issue>> {
        let suffix = format!("/issues?state={}", state_param(filter));
        let (v, response) = self.json(&self.paged(&suffix, page))?;
        let items = v
            .as_array()
            .map(|list| {
                list.iter()
                    .map(|item| Issue {
                        number: u(item, "iid"),
                        title: s(item, "title"),
                        state: item_state(item["state"].as_str().unwrap_or("opened")),
                        author: author_from(&item["author"]),
                        created_at: time_of(item, "created_at"),
                        updated_at: time_of(item, "updated_at"),
                        body: s(item, "description"),
                        web_url: s(item, "web_url"),
                        labels: labels_from(&item["labels"]),
                        comments: u(item, "user_notes_count") as u32,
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
            "id": "abc",
            "parent_ids": ["p1"],
            "title": "subject",
            "message": "subject\n\nbody\n",
            "author_name": "Ada",
            "author_email": "ada@x.org",
            "authored_date": "2000-03-01T01:00:00.000+01:00",
            "committer_name": "Ada",
            "committer_email": "ada@x.org",
            "web_url": "https://gitlab.com/g/p/-/commit/abc"
        });
        let commit = commit_from(&value);
        assert_eq!(commit.sha, "abc");
        assert_eq!(commit.parents, vec!["p1".to_string()]);
        assert_eq!(commit.time, 951_868_800);
        assert_eq!(commit.author.name, "Ada");
    }

    #[test]
    fn parses_diff_entries() {
        let value = serde_json::json!({
            "old_path": "a.rs", "new_path": "b.rs", "renamed_file": true,
            "new_file": false, "deleted_file": false, "diff": "@@ -1 +1 @@\n-x\n+y\n"
        });
        let change = change_from(&value);
        assert_eq!(change.kind, ChangeKind::Renamed);
        assert_eq!(change.path, "b.rs");
        assert_eq!(change.old_path.as_deref(), Some("a.rs"));
        assert_eq!((change.additions, change.deletions), (1, 1));

        let binary = change_from(&serde_json::json!({
            "old_path": "i.png", "new_path": "i.png", "new_file": true, "diff": ""
        }));
        assert!(binary.binary);
    }

    #[test]
    fn tree_entries_map_types() {
        let list = [
            serde_json::json!({"id": "1", "type": "tree", "path": "src", "mode": "040000"}),
            serde_json::json!({"id": "2", "type": "blob", "path": "link", "mode": "120000"}),
            serde_json::json!({"id": "3", "type": "commit", "path": "sub", "mode": "160000"}),
            serde_json::json!({"id": "4", "type": "blob", "path": "a.txt", "mode": "100644"}),
        ];
        let kinds: Vec<EntryKind> = entries_from(&list).iter().map(|e| e.kind).collect();
        assert_eq!(
            kinds,
            vec![
                EntryKind::Dir,
                EntryKind::Symlink,
                EntryKind::Submodule,
                EntryKind::File
            ]
        );
    }
}
