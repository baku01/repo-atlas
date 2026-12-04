//! Account authentication, verification, and user repository listing (including private repos)
//! for GitHub, GitHub Enterprise, GitLab, and self-managed GitLab.

use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Error, Result};
use crate::http::Http;
use crate::model::Page;
use crate::provider::{b, opt_s, s, time_of, u};
use crate::url::ProviderKind;

/// Verified signed-in account on a Git host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountProfile {
    pub host: String,
    pub kind: ProviderKind,
    pub login: String,
    pub name: String,
    pub avatar_url: Option<String>,
    pub web_url: String,
}

impl AccountProfile {
    pub fn display_handle(&self) -> String {
        if self.login.is_empty() {
            self.name.clone()
        } else {
            format!("@{}", self.login)
        }
    }

    pub fn initials(&self) -> String {
        let source = if !self.name.is_empty() {
            self.name.as_str()
        } else {
            self.login.as_str()
        };
        let mut out = String::new();
        for word in source.split_whitespace().take(2) {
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

/// Repository visible to an authenticated account (public or private).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountRepo {
    pub host: String,
    pub kind: ProviderKind,
    pub full_name: String,
    pub description: String,
    pub web_url: String,
    pub is_private: bool,
    pub archived: bool,
    pub language: Option<String>,
    pub stars: u64,
    pub updated_at: Option<i64>,
}

/// GitHub OAuth Device Flow challenge returned by `/login/device/code`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

/// Result of one poll against `/login/oauth/access_token`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DevicePoll {
    Pending,
    SlowDown(u64),
    AccessToken(String),
    Expired,
    Denied,
    Error(String),
}

/// Optional GitHub OAuth App client ID injected at build time (`ATLAS_GITHUB_CLIENT_ID`)
/// or via runtime environment variable.
pub fn github_device_client_id() -> Option<String> {
    if let Some(built) = option_env!("ATLAS_GITHUB_CLIENT_ID")
        && !built.trim().is_empty()
    {
        return Some(built.trim().to_string());
    }
    std::env::var("ATLAS_GITHUB_CLIENT_ID")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// Pre-filled browser URL where the user can generate a read-only personal access token
/// in one click.
pub fn token_creation_url(host: &str, kind: ProviderKind) -> String {
    let host = clean_host(host, kind);
    match kind {
        ProviderKind::GitHub => format!(
            "https://{host}/settings/tokens/new?description=Repo+Atlas&scopes=repo,read:user"
        ),
        ProviderKind::GitLab => format!(
            "https://{host}/-/user_settings/personal_access_tokens?name=Repo+Atlas&scopes=read_api,read_user"
        ),
    }
}

/// Normalizes a user-entered host name, falling back to `github.com` / `gitlab.com`.
pub fn clean_host(host: &str, kind: ProviderKind) -> String {
    let trimmed = host
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_ascii_lowercase();
    if trimmed.is_empty() {
        match kind {
            ProviderKind::GitHub => "github.com".to_string(),
            ProviderKind::GitLab => "gitlab.com".to_string(),
        }
    } else {
        trimmed
    }
}

fn api_base(host: &str, kind: ProviderKind) -> String {
    match kind {
        ProviderKind::GitHub if host.eq_ignore_ascii_case("github.com") => {
            "https://api.github.com".to_string()
        }
        ProviderKind::GitHub => format!("https://{host}/api/v3"),
        ProviderKind::GitLab => format!("https://{host}/api/v4"),
    }
}

/// Checks whether the local `gh` or `glab` CLI already has an authenticated token for `host`.
pub fn detect_cli_token(kind: ProviderKind, host: &str) -> Option<String> {
    let host = clean_host(host, kind);
    let output = match kind {
        ProviderKind::GitHub => Command::new("gh")
            .args(["auth", "token", "--hostname", &host])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output()
            .ok()?,
        ProviderKind::GitLab => Command::new("glab")
            .args(["config", "get", "token", "--host", &host])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output()
            .ok()?,
    };
    if !output.status.success() {
        return None;
    }
    let token = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if token.is_empty() || token == "null" {
        None
    } else {
        Some(token)
    }
}

/// Verifies `token` against the provider API and returns the authenticated user profile.
pub fn verify_account(
    http: &Http,
    host: &str,
    kind: ProviderKind,
    token: &str,
) -> Result<AccountProfile> {
    let host = clean_host(host, kind);
    let token = token.trim();
    if token.is_empty() {
        return Err(Error::Unauthorized("Token cannot be empty.".to_string()));
    }
    let base = api_base(&host, kind);
    match kind {
        ProviderKind::GitHub => {
            let auth = format!("Bearer {token}");
            let headers = [
                ("Accept", "application/vnd.github+json"),
                ("X-GitHub-Api-Version", "2022-11-28"),
                ("Authorization", auth.as_str()),
            ];
            let response = http.get(&format!("{base}/user"), &headers)?;
            let value = response.json()?;
            parse_github_profile(&value, &host)
        }
        ProviderKind::GitLab => {
            let headers = [("Accept", "application/json"), ("PRIVATE-TOKEN", token)];
            let response = match http.get(&format!("{base}/user"), &headers) {
                Ok(resp) => resp,
                Err(Error::Unauthorized(_)) => {
                    let auth = format!("Bearer {token}");
                    let bearer = [
                        ("Accept", "application/json"),
                        ("Authorization", auth.as_str()),
                    ];
                    http.get(&format!("{base}/user"), &bearer)?
                }
                Err(err) => return Err(err),
            };
            let value = response.json()?;
            parse_gitlab_profile(&value, &host)
        }
    }
}

/// Lists repositories (both public and private) accessible to the authenticated account.
pub fn list_user_repos(
    http: &Http,
    host: &str,
    kind: ProviderKind,
    token: &str,
    page: u32,
) -> Result<Page<AccountRepo>> {
    let host = clean_host(host, kind);
    let token = token.trim();
    let page = page.max(1);
    let base = api_base(&host, kind);
    match kind {
        ProviderKind::GitHub => {
            let auth = format!("Bearer {token}");
            let headers = [
                ("Accept", "application/vnd.github+json"),
                ("X-GitHub-Api-Version", "2022-11-28"),
                ("Authorization", auth.as_str()),
            ];
            let url = format!(
                "{base}/user/repos?affiliation=owner,collaborator,organization_member&sort=updated&direction=desc&per_page=100&page={page}"
            );
            let response = http.get(&url, &headers)?;
            let next_page = response.next_page();
            let value = response.json()?;
            Ok(Page {
                items: parse_github_repos(&value, &host),
                next_page,
            })
        }
        ProviderKind::GitLab => {
            let url = format!(
                "{base}/projects?membership=true&order_by=last_activity_at&sort=desc&per_page=100&page={page}"
            );
            let headers = [("Accept", "application/json"), ("PRIVATE-TOKEN", token)];
            let response = match http.get(&url, &headers) {
                Ok(resp) => resp,
                Err(Error::Unauthorized(_)) => {
                    let auth = format!("Bearer {token}");
                    let bearer = [
                        ("Accept", "application/json"),
                        ("Authorization", auth.as_str()),
                    ];
                    http.get(&url, &bearer)?
                }
                Err(err) => return Err(err),
            };
            let next_page = response.next_page();
            let value = response.json()?;
            Ok(Page {
                items: parse_gitlab_repos(&value, &host),
                next_page,
            })
        }
    }
}

/// Starts a GitHub OAuth Device Flow session (`repo read:user`).
pub fn start_github_device_flow(http: &Http, host: &str, client_id: &str) -> Result<DeviceCode> {
    let host = clean_host(host, ProviderKind::GitHub);
    let url = format!("https://{host}/login/device/code");
    let response = http.post_form(
        &url,
        &[("Accept", "application/json")],
        &[("client_id", client_id), ("scope", "repo read:user")],
    )?;
    let value = response.json()?;
    parse_device_code(&value)
}

/// Polls GitHub once to check if the user finished authorizing the device code.
pub fn poll_github_device_flow(
    http: &Http,
    host: &str,
    client_id: &str,
    device_code: &str,
) -> Result<DevicePoll> {
    let host = clean_host(host, ProviderKind::GitHub);
    let url = format!("https://{host}/login/oauth/access_token");
    let response = http.post_form(
        &url,
        &[("Accept", "application/json")],
        &[
            ("client_id", client_id),
            ("device_code", device_code),
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ],
    )?;
    let value = response.json()?;
    Ok(parse_device_poll(&value))
}

fn parse_github_profile(value: &Value, host: &str) -> Result<AccountProfile> {
    let login = s(value, "login");
    if login.is_empty() {
        return Err(Error::Unauthorized(
            "Could not verify GitHub account for this token.".to_string(),
        ));
    }
    Ok(AccountProfile {
        host: host.to_string(),
        kind: ProviderKind::GitHub,
        login: login.clone(),
        name: opt_s(value, "name").unwrap_or_else(|| login.clone()),
        avatar_url: opt_s(value, "avatar_url"),
        web_url: opt_s(value, "html_url").unwrap_or_else(|| format!("https://{host}/{login}")),
    })
}

fn parse_gitlab_profile(value: &Value, host: &str) -> Result<AccountProfile> {
    let login = s(value, "username");
    if login.is_empty() {
        return Err(Error::Unauthorized(
            "Could not verify GitLab account for this token.".to_string(),
        ));
    }
    Ok(AccountProfile {
        host: host.to_string(),
        kind: ProviderKind::GitLab,
        login: login.clone(),
        name: opt_s(value, "name").unwrap_or_else(|| login.clone()),
        avatar_url: opt_s(value, "avatar_url"),
        web_url: opt_s(value, "web_url").unwrap_or_else(|| format!("https://{host}/{login}")),
    })
}

fn parse_github_repos(value: &Value, host: &str) -> Vec<AccountRepo> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let full_name = s(item, "full_name");
                    if full_name.is_empty() {
                        return None;
                    }
                    let updated = time_of(item, "pushed_at").max(time_of(item, "updated_at"));
                    Some(AccountRepo {
                        host: host.to_string(),
                        kind: ProviderKind::GitHub,
                        full_name: full_name.clone(),
                        description: s(item, "description"),
                        web_url: opt_s(item, "html_url")
                            .unwrap_or_else(|| format!("https://{host}/{full_name}")),
                        is_private: b(item, "private"),
                        archived: b(item, "archived"),
                        language: opt_s(item, "language"),
                        stars: u(item, "stargazers_count"),
                        updated_at: (updated > 0).then_some(updated),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_gitlab_repos(value: &Value, host: &str) -> Vec<AccountRepo> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let full_name = s(item, "path_with_namespace");
                    if full_name.is_empty() {
                        return None;
                    }
                    let visibility = s(item, "visibility");
                    let updated = time_of(item, "last_activity_at");
                    Some(AccountRepo {
                        host: host.to_string(),
                        kind: ProviderKind::GitLab,
                        full_name: full_name.clone(),
                        description: s(item, "description"),
                        web_url: opt_s(item, "web_url")
                            .unwrap_or_else(|| format!("https://{host}/{full_name}")),
                        is_private: visibility != "public",
                        archived: b(item, "archived"),
                        language: None,
                        stars: u(item, "star_count"),
                        updated_at: (updated > 0).then_some(updated),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_device_code(value: &Value) -> Result<DeviceCode> {
    let device_code = s(value, "device_code");
    let user_code = s(value, "user_code");
    let verification_uri = s(value, "verification_uri");
    if device_code.is_empty() || user_code.is_empty() || verification_uri.is_empty() {
        let detail = opt_s(value, "error_description")
            .or_else(|| opt_s(value, "error"))
            .unwrap_or_else(|| "invalid device code response".to_string());
        return Err(Error::Invalid(detail));
    }
    Ok(DeviceCode {
        device_code,
        user_code,
        verification_uri,
        expires_in: u(value, "expires_in").max(60),
        interval: u(value, "interval").max(5),
    })
}

fn parse_device_poll(value: &Value) -> DevicePoll {
    if let Some(token) = opt_s(value, "access_token") {
        return DevicePoll::AccessToken(token);
    }
    match s(value, "error").as_str() {
        "authorization_pending" => DevicePoll::Pending,
        "slow_down" => DevicePoll::SlowDown(u(value, "interval").max(10)),
        "expired_token" => DevicePoll::Expired,
        "access_denied" => DevicePoll::Denied,
        other => {
            let desc = opt_s(value, "error_description").unwrap_or_else(|| other.to_string());
            DevicePoll::Error(desc)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_github_profile_and_repos() {
        let profile = parse_github_profile(
            &serde_json::json!({
                "login": "octocat",
                "name": "The Octocat",
                "html_url": "https://github.com/octocat"
            }),
            "github.com",
        )
        .unwrap();
        assert_eq!(profile.display_handle(), "@octocat");
        assert_eq!(profile.initials(), "TO");

        let repos = parse_github_repos(
            &serde_json::json!([
                {
                    "full_name": "octocat/secret-repo",
                    "description": "Internal tool",
                    "html_url": "https://github.com/octocat/secret-repo",
                    "private": true,
                    "archived": false,
                    "language": "Rust",
                    "stargazers_count": 7,
                    "pushed_at": "2026-12-01T10:00:00Z"
                }
            ]),
            "github.com",
        );
        assert_eq!(repos.len(), 1);
        assert!(repos[0].is_private);
        assert_eq!(repos[0].language.as_deref(), Some("Rust"));
    }

    #[test]
    fn parses_gitlab_profile_and_repos() {
        let profile = parse_gitlab_profile(
            &serde_json::json!({
                "username": "tanuki",
                "name": "GitLab Tanuki",
                "web_url": "https://gitlab.com/tanuki"
            }),
            "gitlab.com",
        )
        .unwrap();
        assert_eq!(profile.login, "tanuki");

        let repos = parse_gitlab_repos(
            &serde_json::json!([
                {
                    "path_with_namespace": "team/private-api",
                    "description": "Private service",
                    "web_url": "https://gitlab.com/team/private-api",
                    "visibility": "private",
                    "archived": false,
                    "star_count": 3,
                    "last_activity_at": "2026-12-02T12:00:00Z"
                },
                {
                    "path_with_namespace": "team/public-docs",
                    "visibility": "public"
                }
            ]),
            "gitlab.com",
        );
        assert_eq!(repos.len(), 2);
        assert!(repos[0].is_private);
        assert!(!repos[1].is_private);
    }

    #[test]
    fn token_urls_and_device_poll() {
        assert_eq!(
            token_creation_url("", ProviderKind::GitHub),
            "https://github.com/settings/tokens/new?description=Repo+Atlas&scopes=repo,read:user"
        );
        assert_eq!(
            token_creation_url("https://gitlab.example.org/", ProviderKind::GitLab),
            "https://gitlab.example.org/-/user_settings/personal_access_tokens?name=Repo+Atlas&scopes=read_api,read_user"
        );
        assert_eq!(
            parse_device_poll(&serde_json::json!({"error": "authorization_pending"})),
            DevicePoll::Pending
        );
        assert_eq!(
            parse_device_poll(&serde_json::json!({"access_token": "gho_123"})),
            DevicePoll::AccessToken("gho_123".to_string())
        );
    }
}
