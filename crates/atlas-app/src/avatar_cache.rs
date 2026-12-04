//! Asynchronous in-memory cache for remote user avatar images (GitHub / GitLab).

use std::collections::HashMap;
use std::sync::Arc;

use atlas_core::http::Http;
use atlas_core::model::Person;
use gpui::{App, BorrowAppContext, Global, Image, ImageFormat};

const MAX_CACHED_AVATARS: usize = 400;

enum AvatarState {
    Loading,
    Ready(Arc<Image>),
    Failed,
}

pub struct AvatarCache {
    http: Arc<Http>,
    entries: HashMap<String, AvatarState>,
}

impl Global for AvatarCache {}

impl AvatarCache {
    pub fn new(http: Arc<Http>) -> Self {
        AvatarCache {
            http,
            entries: HashMap::new(),
        }
    }
}

/// Resolves the best small avatar URL for a `Person` (GitHub/GitLab).
pub fn person_avatar_url(person: &Person, is_github: bool) -> Option<String> {
    if let Some(url) = person.avatar_url.as_deref().filter(|u| !u.is_empty()) {
        return Some(optimize_avatar_url(url));
    }
    if is_github && let Some(login) = person.login.as_deref().filter(|l| !l.is_empty()) {
        return Some(format!(
            "https://avatars.githubusercontent.com/{login}?s=64"
        ));
    }
    None
}

/// Appends a compact `s=64` hint for GitHub avatar URLs so images load fast and crisp at 2x DPI.
pub fn optimize_avatar_url(url: &str) -> String {
    if url.contains("avatars.githubusercontent.com")
        && !url.contains("s=")
        && !url.contains("size=")
    {
        let sep = if url.contains('?') { '&' } else { '?' };
        format!("{url}{sep}s=64")
    } else {
        url.to_string()
    }
}

/// Returns a decoded `Arc<Image>` if already cached, or kicks off a background download and
/// refreshes windows once ready.
pub fn get_or_fetch(url: Option<&str>, cx: &mut App) -> Option<Arc<Image>> {
    let url = url.filter(|u| u.starts_with("http://") || u.starts_with("https://"))?;
    let url = optimize_avatar_url(url);

    let (need_fetch, http) = {
        let cache = cx.try_global::<AvatarCache>()?;
        match cache.entries.get(&url) {
            Some(AvatarState::Ready(image)) => return Some(Arc::clone(image)),
            Some(AvatarState::Loading | AvatarState::Failed) => return None,
            None => (true, Arc::clone(&cache.http)),
        }
    };

    if !need_fetch {
        return None;
    }

    cx.update_global::<AvatarCache, _>(|cache, _| {
        if cache.entries.len() >= MAX_CACHED_AVATARS {
            cache.entries.clear();
        }
        cache.entries.insert(url.clone(), AvatarState::Loading);
    });

    let fetch_url = url.clone();
    cx.spawn(async move |cx| {
        let fetched = cx
            .background_executor()
            .spawn(async move {
                let response = http.get(&fetch_url, &[]).ok()?;
                if response.body.is_empty() || response.body.len() > 2 * 1024 * 1024 {
                    return None;
                }
                let format = detect_format(&response.body, response.header("content-type"))?;
                Some(Arc::new(Image::from_bytes(format, response.body)))
            })
            .await;

        let _ = cx.update(|cx| {
            if cx.has_global::<AvatarCache>() {
                cx.update_global::<AvatarCache, _>(|cache, _| {
                    let state = match fetched {
                        Some(image) => AvatarState::Ready(image),
                        None => AvatarState::Failed,
                    };
                    cache.entries.insert(url, state);
                });
                cx.refresh_windows();
            }
        });
    })
    .detach();

    None
}

fn detect_format(bytes: &[u8], content_type: Option<&str>) -> Option<ImageFormat> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some(ImageFormat::Png);
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some(ImageFormat::Jpeg);
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(ImageFormat::Webp);
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some(ImageFormat::Gif);
    }
    if bytes.starts_with(b"BM") {
        return Some(ImageFormat::Bmp);
    }
    match content_type.unwrap_or("").to_ascii_lowercase().as_str() {
        ct if ct.contains("png") => Some(ImageFormat::Png),
        ct if ct.contains("jpeg") || ct.contains("jpg") => Some(ImageFormat::Jpeg),
        ct if ct.contains("webp") => Some(ImageFormat::Webp),
        ct if ct.contains("gif") => Some(ImageFormat::Gif),
        _ => None,
    }
}
