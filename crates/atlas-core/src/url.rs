//! Parsing of repository locations typed or pasted by the user.
//!
//! Accepted forms (GitHub and GitLab, including nested GitLab groups and self-hosted hosts):
//!
//! * `https://github.com/owner/name`, `github.com/owner/name`, `owner/name`
//! * `git@github.com:owner/name.git`, `ssh://git@gitlab.com/group/sub/name.git`
//! * browser URLs: `/tree/<ref>/<path>`, `/blob/<ref>/<path>`, `/commit/<sha>`,
//!   `/pull/<n>`, `/issues/<n>`, and GitLab's `/-/tree|blob|commit|merge_requests|issues/...`
//! * `git clone <url>` command lines and `repo-atlas://open?url=<url>` deep links

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::util;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProviderKind {
    GitHub,
    GitLab,
}

impl ProviderKind {
    pub fn label(self) -> &'static str {
        match self {
            ProviderKind::GitHub => "GitHub",
            ProviderKind::GitLab => "GitLab",
        }
    }

    /// Wording used for review requests on this provider.
    pub fn review_noun(self) -> &'static str {
        match self {
            ProviderKind::GitHub => "Pull requests",
            ProviderKind::GitLab => "Merge requests",
        }
    }
}

/// A host the user told us about (GitHub Enterprise, self-hosted GitLab).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownHost {
    pub host: String,
    pub kind: ProviderKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RepoRef {
    pub kind: ProviderKind,
    pub scheme: String,
    pub host: String,
    /// `owner/name` or `group/subgroup/name`.
    pub path: String,
}

impl RepoRef {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    pub fn owner(&self) -> &str {
        match self.path.rfind('/') {
            Some(index) => &self.path[..index],
            None => "",
        }
    }

    pub fn web_url(&self) -> String {
        format!("{}://{}/{}", self.scheme, self.host, self.path)
    }

    pub fn api_base(&self) -> String {
        match self.kind {
            ProviderKind::GitHub => {
                if self.host == "github.com" {
                    "https://api.github.com".to_string()
                } else {
                    format!("{}://{}/api/v3", self.scheme, self.host)
                }
            }
            ProviderKind::GitLab => format!("{}://{}/api/v4", self.scheme, self.host),
        }
    }

    /// Stable lowercase identifier used for caches and the recent list.
    pub fn key(&self) -> String {
        format!("{}/{}", self.host, self.path).to_lowercase()
    }

    /// Short label: `owner/name`, with the host prefix when it is not github.com / gitlab.com.
    pub fn display(&self) -> String {
        if self.host == "github.com" || self.host == "gitlab.com" {
            self.path.clone()
        } else {
            format!("{}/{}", self.host, self.path)
        }
    }

    /// Settings key used to look up an access token for this repository's host.
    pub fn token_host(&self) -> &str {
        &self.host
    }
}

/// What the URL pointed at inside the repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Root,
    /// `<ref>[/<path>]` — ambiguous when branch names contain `/`; resolve with [`split_ref_path`].
    Tree(String),
    Blob(String),
    Commit(String),
    Pull(u64),
    Issue(u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedUrl {
    pub repo: RepoRef,
    pub target: Target,
}

const UNSUPPORTED_HINT: &str = "Supported hosts: github.com, gitlab.com and self-hosted GitHub Enterprise / GitLab (add the host in Settings).";

/// Parses user input into a repository reference and an optional deep target.
pub fn parse(input: &str, known: &[KnownHost]) -> Result<ParsedUrl> {
    let mut text = input.trim().to_string();
    if text.is_empty() {
        return Err(Error::Invalid(
            "Enter a repository URL such as https://github.com/owner/name".to_string(),
        ));
    }
    if let Some(rest) = text.strip_prefix("git clone ") {
        text = rest.trim().to_string();
    }
    if let Some(unwrapped) = unwrap_deep_link(&text) {
        text = unwrapped;
    }
    // Take the first whitespace-separated token: handles pasted trailing text.
    if let Some(first) = text.split_whitespace().next() {
        text = first.to_string();
    }

    let (scheme, host, path) = split_location(&text)?;
    let host = host.to_lowercase();
    let host = host
        .strip_prefix("www.")
        .map(str::to_string)
        .unwrap_or(host);

    let kind = classify_host(&host, &path, known)?;
    match kind {
        ProviderKind::GitHub => parse_github(scheme, host, &path),
        ProviderKind::GitLab => parse_gitlab(scheme, host, &path),
    }
}

fn unwrap_deep_link(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let rest = lower.strip_prefix("repo-atlas:")?;
    let offset = text.len() - rest.len();
    let original_rest = &text[offset..];
    if let Some((_, query)) = original_rest.split_once('?') {
        for pair in query.split('&') {
            if let Some(value) = pair.strip_prefix("url=") {
                return Some(util::decode_component(value));
            }
        }
    }
    let trimmed = original_rest.trim_start_matches('/');
    Some(trimmed.to_string())
}

/// Splits input into `(scheme, host, path)`; the path has no leading slash and no query/fragment.
fn split_location(text: &str) -> Result<(String, String, String)> {
    // scp-like syntax: git@host:owner/name.git
    if let Some(rest) = text.strip_prefix("git@") {
        let (host, path) = rest
            .split_once(':')
            .ok_or_else(|| Error::Invalid(format!("Cannot understand '{text}'")))?;
        return Ok(("https".to_string(), host.to_string(), clean_path(path)));
    }
    if let Some((scheme, rest)) = text.split_once("://") {
        let scheme = scheme.to_ascii_lowercase();
        let (out_scheme, drop_port) = match scheme.as_str() {
            "http" => ("http", false),
            "https" => ("https", false),
            "ssh" | "git" | "git+ssh" | "ssh+git" => ("https", true),
            other => {
                return Err(Error::Invalid(format!(
                    "Unsupported URL scheme '{other}'. Use https:// or an SSH style address."
                )));
            }
        };
        let (authority, path) = match rest.split_once('/') {
            Some((a, p)) => (a, p),
            None => (rest, ""),
        };
        let authority = authority.rsplit('@').next().unwrap_or(authority);
        let host = if drop_port {
            authority.split(':').next().unwrap_or(authority)
        } else {
            authority
        };
        if host.is_empty() {
            return Err(Error::Invalid(format!("Missing host in '{text}'")));
        }
        return Ok((out_scheme.to_string(), host.to_string(), clean_path(path)));
    }
    // host/path without scheme, e.g. github.com/owner/name or gitlab.example.com/group/proj
    if let Some((first, rest)) = text.split_once('/') {
        if first.contains('.') || first.contains(':') || first == "localhost" {
            return Ok(("https".to_string(), first.to_string(), clean_path(rest)));
        }
        // owner/name shorthand → GitHub
        return Ok((
            "https".to_string(),
            "github.com".to_string(),
            clean_path(text),
        ));
    }
    Err(Error::Invalid(format!(
        "'{text}' is not a repository. Use owner/name or a full URL."
    )))
}

fn clean_path(path: &str) -> String {
    let path = path.split(['?', '#']).next().unwrap_or("");
    path.trim_matches('/').to_string()
}

fn classify_host(host: &str, path: &str, known: &[KnownHost]) -> Result<ProviderKind> {
    if let Some(found) = known.iter().find(|k| k.host.eq_ignore_ascii_case(host)) {
        return Ok(found.kind);
    }
    if host == "github.com" {
        return Ok(ProviderKind::GitHub);
    }
    if host == "gitlab.com" || host.starts_with("gitlab.") || path.split('/').any(|s| s == "-") {
        return Ok(ProviderKind::GitLab);
    }
    let name = match host {
        "bitbucket.org" => "Bitbucket",
        "dev.azure.com" => "Azure DevOps",
        "codeberg.org" => "Codeberg / Gitea",
        _ => "",
    };
    if name.is_empty() {
        Err(Error::Unsupported(format!(
            "Unknown host '{host}'. {UNSUPPORTED_HINT}"
        )))
    } else {
        Err(Error::Unsupported(format!(
            "{name} is not supported yet. {UNSUPPORTED_HINT}"
        )))
    }
}

fn valid_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg != "."
        && seg != ".."
        && seg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+' | '~'))
}

fn strip_git_suffix(name: &str) -> &str {
    name.strip_suffix(".git").unwrap_or(name)
}

fn segments(path: &str) -> Vec<String> {
    path.split('/')
        .filter(|s| !s.is_empty())
        .map(util::decode_component)
        .collect()
}

fn parse_github(scheme: String, host: String, path: &str) -> Result<ParsedUrl> {
    let segs = segments(path);
    if segs.len() < 2 {
        return Err(Error::Invalid(
            "A GitHub repository looks like github.com/owner/name".to_string(),
        ));
    }
    let owner = segs[0].clone();
    let name = strip_git_suffix(&segs[1]).to_string();
    if !valid_segment(&owner) || !valid_segment(&name) {
        return Err(Error::Invalid(format!(
            "Invalid repository path '{owner}/{name}'"
        )));
    }
    let repo = RepoRef {
        kind: ProviderKind::GitHub,
        scheme,
        host,
        path: format!("{owner}/{name}"),
    };
    let target = parse_tail(&segs[2..], false);
    Ok(ParsedUrl { repo, target })
}

fn parse_gitlab(scheme: String, host: String, path: &str) -> Result<ParsedUrl> {
    let segs = segments(path);
    let split_at = segs.iter().position(|s| s == "-");
    let (project, tail): (&[String], &[String]) = match split_at {
        Some(index) => (&segs[..index], &segs[index + 1..]),
        None => (&segs[..], &segs[segs.len()..]),
    };
    if project.len() < 2 {
        return Err(Error::Invalid(
            "A GitLab project looks like gitlab.com/group/name".to_string(),
        ));
    }
    let mut parts: Vec<String> = project.to_vec();
    if let Some(last) = parts.last_mut() {
        *last = strip_git_suffix(last).to_string();
    }
    if !parts.iter().all(|p| valid_segment(p)) {
        return Err(Error::Invalid(format!(
            "Invalid project path '{}'",
            parts.join("/")
        )));
    }
    let repo = RepoRef {
        kind: ProviderKind::GitLab,
        scheme,
        host,
        path: parts.join("/"),
    };
    let target = parse_tail(tail, true);
    Ok(ParsedUrl { repo, target })
}

fn parse_tail(tail: &[String], gitlab: bool) -> Target {
    let Some(first) = tail.first() else {
        return Target::Root;
    };
    let rest = tail[1..].join("/");
    match first.as_str() {
        "tree" | "commits" if !rest.is_empty() => Target::Tree(rest),
        "blob" | "blame" | "raw" if !rest.is_empty() => Target::Blob(rest),
        "tags" if gitlab && !rest.is_empty() => Target::Tree(rest),
        "releases" if tail.len() >= 3 && tail[1] == "tag" => Target::Tree(tail[2..].join("/")),
        "commit" if !rest.is_empty() => Target::Commit(clean_sha(&tail[1])),
        "pull" if !rest.is_empty() => number(&tail[1]).map(Target::Pull).unwrap_or(Target::Root),
        "merge_requests" if gitlab && !rest.is_empty() => {
            number(&tail[1]).map(Target::Pull).unwrap_or(Target::Root)
        }
        "issues" if !rest.is_empty() => number(&tail[1]).map(Target::Issue).unwrap_or(Target::Root),
        _ => Target::Root,
    }
}

fn number(text: &str) -> Option<u64> {
    text.parse::<u64>().ok()
}

fn clean_sha(text: &str) -> String {
    text.trim_end_matches(".patch")
        .trim_end_matches(".diff")
        .to_string()
}

/// Splits `<ref>/<path>` using the known branch and tag names to resolve ambiguity.
///
/// The longest ref that is a whole-segment prefix of `rest` wins; otherwise the first
/// segment is assumed to be the ref.
pub fn split_ref_path(rest: &str, refs: &[String]) -> (String, String) {
    let mut best: Option<&String> = None;
    for candidate in refs {
        let matches = rest == candidate
            || (rest.len() > candidate.len()
                && rest.starts_with(candidate.as_str())
                && rest.as_bytes()[candidate.len()] == b'/');
        if matches && best.map(|b| candidate.len() > b.len()).unwrap_or(true) {
            best = Some(candidate);
        }
    }
    if let Some(found) = best {
        let remainder = rest[found.len()..].trim_start_matches('/');
        return (found.clone(), remainder.to_string());
    }
    match rest.split_once('/') {
        Some((first, remainder)) => (first.to_string(), remainder.to_string()),
        None => (rest.to_string(), String::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(input: &str) -> ParsedUrl {
        parse(input, &[]).unwrap_or_else(|e| panic!("{input}: {e}"))
    }

    #[test]
    fn github_forms() {
        for input in [
            "https://github.com/rust-lang/rust",
            "http://github.com/rust-lang/rust.git",
            "github.com/rust-lang/rust/",
            "www.github.com/rust-lang/rust",
            "git@github.com:rust-lang/rust.git",
            "ssh://git@github.com:22/rust-lang/rust.git",
            "rust-lang/rust",
            "git clone https://github.com/rust-lang/rust.git",
            "repo-atlas://open?url=https%3A%2F%2Fgithub.com%2Frust-lang%2Frust",
        ] {
            let parsed = ok(input);
            assert_eq!(parsed.repo.kind, ProviderKind::GitHub, "{input}");
            assert_eq!(parsed.repo.path, "rust-lang/rust", "{input}");
            assert_eq!(parsed.repo.host, "github.com", "{input}");
            assert_eq!(parsed.target, Target::Root, "{input}");
        }
        assert_eq!(ok("http://github.com/a/b").repo.scheme, "http");
    }

    #[test]
    fn github_targets() {
        assert_eq!(
            ok("https://github.com/a/b/tree/feature/x/src").target,
            Target::Tree("feature/x/src".to_string())
        );
        assert_eq!(
            ok("https://github.com/a/b/blob/main/README.md#L10").target,
            Target::Blob("main/README.md".to_string())
        );
        assert_eq!(
            ok("https://github.com/a/b/commit/abc123.patch").target,
            Target::Commit("abc123".to_string())
        );
        assert_eq!(
            ok("https://github.com/a/b/pull/42/files").target,
            Target::Pull(42)
        );
        assert_eq!(
            ok("https://github.com/a/b/issues/7").target,
            Target::Issue(7)
        );
        assert_eq!(ok("https://github.com/a/b/pulls").target, Target::Root);
        assert_eq!(
            ok("https://github.com/a/b/releases/tag/v1.0").target,
            Target::Tree("v1.0".to_string())
        );
    }

    #[test]
    fn gitlab_forms() {
        let parsed = ok("https://gitlab.com/group/sub/project.git");
        assert_eq!(parsed.repo.kind, ProviderKind::GitLab);
        assert_eq!(parsed.repo.path, "group/sub/project");
        assert_eq!(parsed.repo.owner(), "group/sub");
        assert_eq!(parsed.repo.name(), "project");
        assert_eq!(parsed.repo.api_base(), "https://gitlab.com/api/v4");

        let parsed = ok("https://gitlab.com/group/sub/project/-/tree/main/src/lib");
        assert_eq!(parsed.repo.path, "group/sub/project");
        assert_eq!(parsed.target, Target::Tree("main/src/lib".to_string()));
        assert_eq!(
            ok("https://gitlab.com/g/p/-/merge_requests/12").target,
            Target::Pull(12)
        );
        assert_eq!(
            ok("https://gitlab.com/g/p/-/issues/3").target,
            Target::Issue(3)
        );
        assert_eq!(
            ok("git@gitlab.com:g/p.git").repo.web_url(),
            "https://gitlab.com/g/p"
        );
    }

    #[test]
    fn self_hosted_hosts() {
        let known = [
            KnownHost {
                host: "code.example.org".to_string(),
                kind: ProviderKind::GitLab,
            },
            KnownHost {
                host: "ghe.example.org".to_string(),
                kind: ProviderKind::GitHub,
            },
        ];
        let gl = parse("https://code.example.org/team/app", &known).unwrap();
        assert_eq!(gl.repo.kind, ProviderKind::GitLab);
        let gh = parse("https://ghe.example.org/team/app", &known).unwrap();
        assert_eq!(gh.repo.api_base(), "https://ghe.example.org/api/v3");
        assert_eq!(gh.repo.display(), "ghe.example.org/team/app");
        assert!(parse("https://code.unknown.org/team/app", &[]).is_err());
        assert!(parse("https://bitbucket.org/team/app", &[]).is_err());
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse("", &[]).is_err());
        assert!(parse("justoneword", &[]).is_err());
        assert!(parse("https://github.com/onlyowner", &[]).is_err());
        assert!(parse("ftp://github.com/a/b", &[]).is_err());
        assert!(parse("https://github.com/a/../b", &[]).is_err());
    }

    #[test]
    fn ref_path_resolution() {
        let refs = [
            "main".to_string(),
            "feature/x".to_string(),
            "feature".to_string(),
        ];
        assert_eq!(
            split_ref_path("feature/x/src/a.rs", &refs),
            ("feature/x".to_string(), "src/a.rs".to_string())
        );
        assert_eq!(
            split_ref_path("main", &refs),
            ("main".to_string(), String::new())
        );
        assert_eq!(
            split_ref_path("v1.0/docs", &refs),
            ("v1.0".to_string(), "docs".to_string())
        );
        assert_eq!(
            split_ref_path("mainline/x", &refs),
            ("mainline".to_string(), "x".to_string())
        );
    }
}
