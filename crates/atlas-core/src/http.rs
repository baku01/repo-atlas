//! Blocking HTTP client with conditional-request caching, retries, pagination helpers
//! and rate-limit tracking. Designed to be called from a background executor.

use std::collections::HashMap;
use std::io::Read;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use crate::error::{Error, Result};
use crate::model::RateLimit;

const MAX_BODY_BYTES: u64 = 128 * 1024 * 1024;
const CACHE_LIMIT_BYTES: usize = 48 * 1024 * 1024;
const MAX_RETRIES: u32 = 2;

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    /// Header names are lower-cased.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        let wanted = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(key, _)| *key == wanted)
            .map(|(_, value)| value.as_str())
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn json(&self) -> Result<serde_json::Value> {
        serde_json::from_slice(&self.body).map_err(Error::from)
    }

    /// Next page number from GitLab's `x-next-page` or a `Link: <...>; rel="next"` header.
    pub fn next_page(&self) -> Option<u32> {
        if let Some(value) = self.header("x-next-page")
            && let Ok(number) = value.trim().parse::<u32>()
        {
            return Some(number);
        }
        let url = self.next_link()?;
        page_from_url(&url)
    }

    /// URL of the `rel="next"` entry of the `Link` header, if any.
    pub fn next_link(&self) -> Option<String> {
        let link = self.header("link")?;
        for part in link.split(',') {
            if part.contains("rel=\"next\"") {
                let start = part.find('<')?;
                let end = part.find('>')?;
                if end > start {
                    return Some(part[start + 1..end].to_string());
                }
            }
        }
        None
    }
}

/// Extracts the `page` query parameter (not `per_page`) from a URL.
pub fn page_from_url(url: &str) -> Option<u32> {
    let query = url.split_once('?')?.1;
    for pair in query.split('&') {
        if let Some(value) = pair.strip_prefix("page=") {
            return value.parse::<u32>().ok();
        }
    }
    None
}

fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    rest.split('/').next().unwrap_or("").to_string()
}

struct CacheEntry {
    etag: String,
    headers: Vec<(String, String)>,
    body: Arc<Vec<u8>>,
}

#[derive(Default)]
struct Cache {
    map: HashMap<String, CacheEntry>,
    bytes: usize,
}

pub struct Http {
    agent: ureq::Agent,
    cache: Mutex<Cache>,
    rates: Mutex<HashMap<String, RateLimit>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Http {
    pub fn new(user_agent: &str) -> Self {
        let agent = ureq::AgentBuilder::new()
            .user_agent(user_agent)
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(45))
            .timeout_write(Duration::from_secs(30))
            .redirects(5)
            .build();
        Http {
            agent,
            cache: Mutex::new(Cache::default()),
            rates: Mutex::new(HashMap::new()),
        }
    }

    /// Last rate-limit information seen for `host`.
    pub fn rate_limit(&self, host: &str) -> Option<RateLimit> {
        lock(&self.rates).get(host).copied()
    }

    /// Drops every cached response (used by "Refresh").
    pub fn clear_cache(&self) {
        let mut cache = lock(&self.cache);
        cache.map.clear();
        cache.bytes = 0;
    }

    /// Uncached GET with an explicit maximum response byte limit (used for dynamic media / GIFs).
    pub fn get_uncached_limited(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        max_bytes: u64,
    ) -> Result<Response> {
        let mut request = self.agent.get(url);
        for (name, value) in headers {
            request = request.set(name, value);
        }
        match request.call() {
            Ok(response) => {
                let status = response.status();
                let headers = collect_headers(&response);
                let mut body = Vec::new();
                response
                    .into_reader()
                    .take(max_bytes.min(MAX_BODY_BYTES))
                    .read_to_end(&mut body)
                    .map_err(|e| Error::Network(e.to_string()))?;
                Ok(Response {
                    status,
                    headers,
                    body,
                })
            }
            Err(ureq::Error::Status(code, response)) => {
                Err(self.map_status_error(code, response, url))
            }
            Err(ureq::Error::Transport(transport)) => Err(Error::Network(transport.to_string())),
        }
    }

    /// POST with `application/x-www-form-urlencoded` body (used by OAuth device flow).
    pub fn post_form(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        form: &[(&str, &str)],
    ) -> Result<Response> {
        let mut request = self.agent.post(url);
        for (name, value) in headers {
            request = request.set(name, value);
        }
        match request.send_form(form) {
            Ok(response) => self.read_uncached(response),
            Err(ureq::Error::Status(code, response)) => {
                Err(self.map_status_error(code, response, url))
            }
            Err(ureq::Error::Transport(transport)) => Err(Error::Network(transport.to_string())),
        }
    }

    fn read_uncached(&self, response: ureq::Response) -> Result<Response> {
        let status = response.status();
        let headers = collect_headers(&response);
        let mut body = Vec::new();
        response
            .into_reader()
            .take(MAX_BODY_BYTES)
            .read_to_end(&mut body)
            .map_err(|e| Error::Network(e.to_string()))?;
        Ok(Response {
            status,
            headers,
            body,
        })
    }

    /// GET with retries on transient failures. Conditional requests (`ETag`) are used when
    /// a cached copy exists, which is free of charge against GitHub's rate limit.
    pub fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Response> {
        let mut attempt = 0;
        loop {
            match self.get_once(url, headers) {
                Err(error) if attempt < MAX_RETRIES && is_transient(&error) => {
                    attempt += 1;
                    std::thread::sleep(Duration::from_millis(350 * u64::from(attempt)));
                }
                other => return other,
            }
        }
    }

    fn get_once(&self, url: &str, headers: &[(&str, &str)]) -> Result<Response> {
        let key = cache_key(url, headers);
        let cached = {
            let cache = lock(&self.cache);
            cache
                .map
                .get(&key)
                .map(|e| (e.etag.clone(), e.headers.clone(), Arc::clone(&e.body)))
        };
        let mut request = self.agent.get(url);
        for (name, value) in headers {
            request = request.set(name, value);
        }
        if let Some((etag, _, _)) = &cached {
            request = request.set("If-None-Match", etag);
        }
        match request.call() {
            Ok(response) => {
                if response.status() == 304
                    && let Some((_, cached_headers, body)) = cached
                {
                    return Ok(Response {
                        status: 200,
                        headers: cached_headers,
                        body: (*body).clone(),
                    });
                }
                self.finish(response, key)
            }
            Err(ureq::Error::Status(code, response)) => {
                if code == 304
                    && let Some((_, cached_headers, body)) = cached
                {
                    return Ok(Response {
                        status: 200,
                        headers: cached_headers,
                        body: (*body).clone(),
                    });
                }
                Err(self.map_status_error(code, response, url))
            }
            Err(ureq::Error::Transport(transport)) => Err(Error::Network(transport.to_string())),
        }
    }

    fn finish(&self, response: ureq::Response, key: String) -> Result<Response> {
        let status = response.status();
        let headers = collect_headers(&response);
        let mut body = Vec::new();
        response
            .into_reader()
            .take(MAX_BODY_BYTES)
            .read_to_end(&mut body)
            .map_err(|e| Error::Network(e.to_string()))?;
        let result = Response {
            status,
            headers,
            body,
        };
        self.record_rate_limit(&result, &key);
        if let Some(etag) = result.header("etag") {
            let mut cache = lock(&self.cache);
            if cache.bytes + result.body.len() > CACHE_LIMIT_BYTES {
                cache.map.clear();
                cache.bytes = 0;
            }
            if result.body.len() < CACHE_LIMIT_BYTES / 4 {
                cache.bytes += result.body.len();
                let replaced = cache.map.insert(
                    key,
                    CacheEntry {
                        etag: etag.to_string(),
                        headers: result.headers.clone(),
                        body: Arc::new(result.body.clone()),
                    },
                );
                if let Some(old) = replaced {
                    cache.bytes = cache.bytes.saturating_sub(old.body.len());
                }
            }
        }
        Ok(result)
    }

    fn record_rate_limit(&self, response: &Response, key: &str) {
        let remaining = response
            .header("x-ratelimit-remaining")
            .or_else(|| response.header("ratelimit-remaining"))
            .and_then(|v| v.trim().parse::<u32>().ok());
        let limit = response
            .header("x-ratelimit-limit")
            .or_else(|| response.header("ratelimit-limit"))
            .and_then(|v| v.trim().parse::<u32>().ok());
        let reset = response
            .header("x-ratelimit-reset")
            .or_else(|| response.header("ratelimit-reset"))
            .and_then(|v| v.trim().parse::<i64>().ok());
        if let (Some(remaining), Some(limit)) = (remaining, limit) {
            let url = key.split('|').next().unwrap_or("");
            lock(&self.rates).insert(
                host_of(url),
                RateLimit {
                    limit,
                    remaining,
                    reset: reset.unwrap_or(0),
                },
            );
        }
    }

    fn map_status_error(&self, code: u16, response: ureq::Response, url: &str) -> Error {
        let headers = collect_headers(&response);
        let mut body = String::new();
        let _ = response
            .into_reader()
            .take(64 * 1024)
            .read_to_string(&mut body);
        let message = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| {
                v.get("message")
                    .and_then(|m| m.as_str())
                    .or_else(|| v.get("error").and_then(|m| m.as_str()))
                    .map(str::to_string)
            })
            .unwrap_or_else(|| body.chars().take(200).collect());
        let header = |name: &str| find_header(&headers, name);
        let exhausted = header("x-ratelimit-remaining") == Some("0")
            || header("ratelimit-remaining") == Some("0")
            || header("retry-after").is_some()
            || message.to_lowercase().contains("rate limit");
        match code {
            401 => Error::Unauthorized(message),
            403 | 429 if exhausted || code == 429 => {
                let reset = header("x-ratelimit-reset")
                    .or_else(|| header("ratelimit-reset"))
                    .and_then(|v| v.parse::<i64>().ok());
                let detail = match reset {
                    Some(epoch) => format!(
                        "resets in {} min",
                        ((epoch - crate::util::now_epoch()).max(0) + 59) / 60
                    ),
                    None => "try again later".to_string(),
                };
                Error::RateLimited(detail)
            }
            403 => Error::Unauthorized(message),
            404 | 410 => Error::NotFound(path_of(url)),
            _ => Error::Server {
                status: code,
                message,
            },
        }
    }
}

fn find_header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.as_str() == name)
        .map(|(_, value)| value.as_str())
}

fn path_of(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    match rest.split_once('/') {
        Some((_, path)) => format!("/{}", path.split('?').next().unwrap_or(path)),
        None => rest.to_string(),
    }
}

fn collect_headers(response: &ureq::Response) -> Vec<(String, String)> {
    response
        .headers_names()
        .into_iter()
        .filter_map(|name| {
            response
                .header(&name)
                .map(|value| (name.to_ascii_lowercase(), value.to_string()))
        })
        .collect()
}

fn cache_key(url: &str, headers: &[(&str, &str)]) -> String {
    let mut key = String::from(url);
    for (name, value) in headers {
        key.push('|');
        key.push_str(name);
        key.push(':');
        key.push_str(value);
    }
    key
}

fn is_transient(error: &Error) -> bool {
    match error {
        Error::Network(_) => true,
        Error::Server { status, .. } => matches!(*status, 500 | 502 | 503 | 504),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn response_with(headers: &[(&str, &str)]) -> Response {
        Response {
            status: 200,
            headers: headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            body: Vec::new(),
        }
    }

    #[test]
    fn link_header_pagination() {
        let r = response_with(&[(
            "link",
            "<https://api.github.com/repositories/1/branches?per_page=100&page=3>; rel=\"next\", <https://api.github.com/repositories/1/branches?per_page=100&page=9>; rel=\"last\"",
        )]);
        assert_eq!(r.next_page(), Some(3));
        assert!(r.next_link().unwrap().contains("page=3"));
        let none = response_with(&[("link", "<https://x/?page=1>; rel=\"prev\"")]);
        assert_eq!(none.next_page(), None);
    }

    #[test]
    fn gitlab_next_page_header() {
        assert_eq!(response_with(&[("x-next-page", "4")]).next_page(), Some(4));
        assert_eq!(response_with(&[("x-next-page", "")]).next_page(), None);
    }

    #[test]
    fn per_page_is_not_page() {
        assert_eq!(page_from_url("https://h/x?per_page=100"), None);
        assert_eq!(page_from_url("https://h/x?per_page=100&page=2"), Some(2));
    }

    #[test]
    fn helpers() {
        assert_eq!(
            host_of("https://api.github.com/repos/a/b"),
            "api.github.com"
        );
        assert_eq!(path_of("https://h.com/a/b?x=1"), "/a/b");
        assert!(is_transient(&Error::Network("x".into())));
        assert!(!is_transient(&Error::NotFound("x".into())));
    }
}
