//! Dynamic dense colored ASCII cinema engine fed by live public APIs of iconic
//! movies, TV series, and anime scenes.
//!
//! Fetches real animated GIFs (keyless) from:
//! - Internet Archive (`archive.org`) — iconic films, movie trailers, classic TV series & anime
//! - `nekos.best` — curated animated anime scene cuts with exact anime titles
//! - `otakugifs.xyz` — animated anime reaction/action cuts
//!
//! Each GIF is decoded into RGBA frames, aspect-cropped to a dense widescreen grid
//! (`96 × 20`), auto-contrast stretched per frame, mapped to a dense 69-character
//! luminance ramp, and run-length color-encoded (`0xRRGGBB`) for 60fps rendering.

use std::io::Cursor;
use std::ops::Range;

use image::codecs::gif::GifDecoder;
use image::{AnimationDecoder, RgbaImage};
use serde_json::Value;

use crate::error::{Error, Result};
use crate::http::Http;

pub const COLS: usize = 96;
pub const ROWS: usize = 20;
const MAX_FRAMES: usize = 36;
const MAX_GIF_BYTES: u64 = 4 * 1024 * 1024;
const MAX_JSON_BYTES: u64 = 512 * 1024;

/// Dense 69-level ASCII luminance ramp from darkest (`' '`) to brightest (`'@'`).
const DENSE_RAMP: &[u8] = b" .'`^\",:;Il!i><~+_-?][}{1)(|/tfjrxnuvczXYUJCLQ0OZmwqpdbkhao*#MW&8%B@$";

/// Curated iconic Movies, TV Series, and Anime queries on Internet Archive (`mediatype:movies`).
const ARCHIVE_QUERIES: &[(&str, &str)] = &[
    ("title:\"The Matrix\" AND mediatype:movies", "The Matrix"),
    (
        "title:\"Blade Runner\" AND mediatype:movies",
        "Blade Runner",
    ),
    ("title:\"Star Wars\" AND mediatype:movies", "Star Wars"),
    (
        "title:\"Breaking Bad\" AND mediatype:movies",
        "Breaking Bad",
    ),
    (
        "title:\"Cowboy Bebop\" AND mediatype:movies",
        "Cowboy Bebop",
    ),
    ("title:\"Metropolis\" AND mediatype:movies", "Metropolis"),
    ("title:\"Terminator\" AND mediatype:movies", "Terminator"),
    ("title:\"Dune\" AND mediatype:movies", "Dune"),
    (
        "title:\"Lord of the Rings\" AND mediatype:movies",
        "Lord of the Rings",
    ),
    ("title:\"Batman\" AND mediatype:movies", "Batman"),
    ("title:\"Godzilla\" AND mediatype:movies", "Godzilla"),
    (
        "title:\"Jurassic Park\" AND mediatype:movies",
        "Jurassic Park",
    ),
    (
        "title:\"Back to the Future\" AND mediatype:movies",
        "Back to the Future",
    ),
    (
        "title:\"Spirited Away\" AND mediatype:movies",
        "Spirited Away",
    ),
    (
        "title:\"Ghost in the Shell\" AND mediatype:movies",
        "Ghost in the Shell",
    ),
    ("title:\"Akira\" AND mediatype:movies", "Akira"),
    ("title:\"Nosferatu\" AND mediatype:movies", "Nosferatu"),
    (
        "title:\"Flash Gordon\" AND mediatype:movies",
        "Flash Gordon",
    ),
    ("collection:movie_trailers", "Cinema Trailers"),
    ("collection:classic_tv", "Classic TV"),
    ("collection:feature_films", "Classic Cinema"),
    ("collection:SciFi_Horror", "Sci-Fi Cinema"),
];

/// Safe, dynamic animated anime categories on `nekos.best`.
const NEKOS_CATEGORIES: &[&str] = &[
    "dance", "kick", "shoot", "run", "stare", "smile", "think", "laugh", "wave", "lurk", "nod",
    "smug", "wink", "sip", "clap", "yeet", "highfive", "bored", "sleep", "facepalm", "shrug",
    "thumbsup", "happy", "punch",
];

/// Safe, dynamic animated anime reactions on `otakugifs.xyz`.
const OTAKU_REACTIONS: &[&str] = &[
    "cool",
    "dance",
    "evillaugh",
    "headbang",
    "punch",
    "run",
    "smug",
    "stare",
    "think",
    "wink",
    "celebrate",
    "cheers",
    "clap",
    "laugh",
    "mad",
    "shrug",
    "yes",
    "wave",
    "thumbsup",
    "happy",
];

/// One dense ASCII line with run-length merged `0xRRGGBB` color spans.
#[derive(Debug, Clone)]
pub struct AsciiLine {
    pub text: String,
    pub spans: Vec<(Range<usize>, u32)>,
}

/// One decoded animation frame.
#[derive(Debug, Clone)]
pub struct AsciiFrame {
    pub lines: Vec<AsciiLine>,
    pub delay_ms: u32,
}

/// A complete dense ASCII animation loaded from a live API.
#[derive(Debug, Clone)]
pub struct AsciiScene {
    pub title: String,
    pub category: &'static str,
    pub source: &'static str,
    pub frames: Vec<AsciiFrame>,
}

impl AsciiScene {
    /// Total loop duration in milliseconds (clamped to keep playback smooth).
    pub fn total_duration_ms(&self) -> u64 {
        let sum: u64 = self.frames.iter().map(|f| u64::from(f.delay_ms)).sum();
        sum.clamp(900, 14_000)
    }

    /// Frame index corresponding to a normalized animation progress `delta` in `[0.0, 1.0]`.
    pub fn frame_at(&self, delta: f32) -> &AsciiFrame {
        let total: u64 = self
            .frames
            .iter()
            .map(|f| u64::from(f.delay_ms))
            .sum::<u64>()
            .max(1);
        let target = ((delta.clamp(0.0, 0.9999) as f64) * (total as f64)) as u64;
        let mut acc = 0u64;
        for frame in &self.frames {
            acc += u64::from(frame.delay_ms);
            if target < acc {
                return frame;
            }
        }
        self.frames.last().expect("scene has at least one frame")
    }
}

/// Deterministic fast mixer (splitmix64) so consecutive seeds jump across completely different APIs & scenes.
fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn url_encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => {
                out.push_str(&format!("%{:02X}", b));
            }
        }
    }
    out
}

fn url_encode_path_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                out.push(b as char);
            }
            _ => {
                out.push_str(&format!("%{:02X}", b));
            }
        }
    }
    out
}

/// Fetches a fresh random iconic Movie, TV Series, or Anime GIF from live public APIs
/// and converts it into a dense full-color ASCII animation.
pub fn fetch_random_scene(http: &Http, seed: u64) -> Result<AsciiScene> {
    let r = mix(seed);
    // Rotate across all 3 live APIs: ~45% Movies/Series (archive.org), ~40% Anime (nekos.best), ~15% Anime (otakugifs)
    let order: [u8; 3] = match r % 20 {
        0..=8 => [0, 1, 2],
        9..=16 => [1, 0, 2],
        _ => [2, 1, 0],
    };
    let mut last_err = Error::Invalid("No ASCII cinema source succeeded".to_string());
    for (attempt, provider) in order.iter().enumerate() {
        let s = mix(r ^ ((attempt as u64 + 1) * 0x517C_C1B7_2722_0A95));
        let res = match provider {
            0 => fetch_archive_cinema(http, s),
            1 => fetch_nekos_anime(http, s),
            _ => fetch_otaku_anime(http, s),
        };
        match res {
            Ok(scene) => return Ok(scene),
            Err(err) => last_err = err,
        }
    }
    Err(last_err)
}

fn fetch_nekos_anime(http: &Http, seed: u64) -> Result<AsciiScene> {
    let cat = NEKOS_CATEGORIES[(seed as usize) % NEKOS_CATEGORIES.len()];
    let url = format!("https://nekos.best/api/v2/{cat}?amount=5");
    let resp =
        http.get_uncached_limited(&url, &[("Accept", "application/json")], MAX_JSON_BYTES)?;
    let json = resp.json()?;
    let results = json
        .get("results")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .ok_or_else(|| Error::Invalid("nekos.best returned no results".to_string()))?;
    let picked = &results[(mix(seed) as usize) % results.len()];
    let gif_url = picked
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Invalid("nekos.best item missing url".to_string()))?;
    let title = picked
        .get("anime_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Anime Scene")
        .to_string();
    let gif = http.get_uncached_limited(gif_url, &[], MAX_GIF_BYTES)?;
    decode_gif_to_ascii(&gif.body, title, "ANIME", "nekos.best")
}

fn fetch_otaku_anime(http: &Http, seed: u64) -> Result<AsciiScene> {
    let reaction = OTAKU_REACTIONS[(seed as usize) % OTAKU_REACTIONS.len()];
    let url = format!("https://api.otakugifs.xyz/gif?reaction={reaction}");
    let resp =
        http.get_uncached_limited(&url, &[("Accept", "application/json")], MAX_JSON_BYTES)?;
    let json = resp.json()?;
    let gif_url = json
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Invalid("otakugifs returned no url".to_string()))?;
    let mut chars = reaction.chars();
    let label = match chars.next() {
        Some(first) => format!("Anime · {}{}", first.to_uppercase(), chars.as_str()),
        None => "Anime Scene".to_string(),
    };
    let gif = http.get_uncached_limited(gif_url, &[], MAX_GIF_BYTES)?;
    decode_gif_to_ascii(&gif.body, label, "ANIME", "otakugifs.xyz")
}

fn fetch_archive_cinema(http: &Http, seed: u64) -> Result<AsciiScene> {
    let (base_q, fallback_title) = ARCHIVE_QUERIES[(seed as usize) % ARCHIVE_QUERIES.len()];
    let full_q = format!("{base_q} AND format:\"Animated GIF\"");
    let search_url = format!(
        "https://archive.org/advancedsearch.php?q={}&fl[]=identifier,title&sort[]=downloads+desc&rows=12&output=json",
        url_encode_query(&full_q)
    );
    let resp = http.get_uncached_limited(
        &search_url,
        &[("Accept", "application/json")],
        MAX_JSON_BYTES,
    )?;
    let json = resp.json()?;
    let docs = json
        .pointer("/response/docs")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .ok_or_else(|| Error::Invalid("archive.org returned no cinema matches".to_string()))?;

    let start = (mix(seed) as usize) % docs.len();
    for offset in 0..docs.len().min(3) {
        let doc = &docs[(start + offset) % docs.len()];
        let Some(identifier) = doc.get("identifier").and_then(Value::as_str) else {
            continue;
        };
        let raw_title = doc
            .get("title")
            .and_then(|v| {
                v.as_str()
                    .or_else(|| v.as_array().and_then(|a| a.first()).and_then(Value::as_str))
            })
            .unwrap_or(fallback_title);
        let title = clean_cinema_title(raw_title, fallback_title);

        let files_url = format!(
            "https://archive.org/metadata/{}/files",
            url_encode_path_segment(identifier)
        );
        let Ok(files_resp) = http.get_uncached_limited(
            &files_url,
            &[("Accept", "application/json")],
            MAX_JSON_BYTES,
        ) else {
            continue;
        };
        let Ok(files_json) = files_resp.json() else {
            continue;
        };
        let Some(files) = files_json.get("result").and_then(Value::as_array) else {
            continue;
        };

        // Prefer a real Animated GIF between 15 KB and 3.5 MB.
        let best_gif = files
            .iter()
            .filter_map(|f| {
                let name = f.get("name").and_then(Value::as_str)?;
                if !name.to_ascii_lowercase().ends_with(".gif") {
                    return None;
                }
                let size: u64 = f
                    .get("size")
                    .and_then(|s| {
                        s.as_str()
                            .and_then(|t| t.parse().ok())
                            .or_else(|| s.as_u64())
                    })
                    .unwrap_or(100_000);
                if !(12_000..=3_600_000).contains(&size) {
                    return None;
                }
                Some((name, size))
            })
            .min_by_key(|(_, size)| size.abs_diff(450_000));

        let Some((gif_name, _)) = best_gif else {
            continue;
        };
        let download_url = format!(
            "https://archive.org/download/{}/{}",
            url_encode_path_segment(identifier),
            url_encode_path_segment(gif_name)
        );
        if let Ok(gif_resp) = http.get_uncached_limited(&download_url, &[], MAX_GIF_BYTES)
            && let Ok(scene) = decode_gif_to_ascii(&gif_resp.body, title, "CINEMA", "archive.org")
        {
            return Ok(scene);
        }
    }
    Err(Error::Invalid(
        "No decodable animated GIF found in archive.org results".to_string(),
    ))
}

fn clean_cinema_title(raw: &str, fallback: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return fallback.to_string();
    }
    let clean: String = trimmed.chars().take(48).collect();
    if trimmed.chars().count() > 48 {
        format!("{}…", clean.trim_end())
    } else {
        clean
    }
}

/// Decodes raw animated GIF bytes into a dense `COLS × ROWS` colored [`AsciiScene`].
pub fn decode_gif_to_ascii(
    bytes: &[u8],
    title: String,
    category: &'static str,
    source: &'static str,
) -> Result<AsciiScene> {
    let decoder = GifDecoder::new(Cursor::new(bytes))
        .map_err(|e| Error::Invalid(format!("invalid GIF header: {e}")))?;
    let raw_frames = decoder
        .into_frames()
        .collect_frames()
        .map_err(|e| Error::Invalid(format!("invalid GIF frames: {e}")))?;
    if raw_frames.len() < 2 {
        return Err(Error::Invalid("GIF has fewer than 2 frames".to_string()));
    }

    let step = raw_frames.len().div_ceil(MAX_FRAMES).max(1);
    let mut frames = Vec::with_capacity(raw_frames.len().min(MAX_FRAMES));
    for (idx, frame) in raw_frames.into_iter().enumerate() {
        if idx % step != 0 {
            continue;
        }
        let (num, den) = frame.delay().numer_denom_ms();
        let base_ms = if den == 0 { 80 } else { num / den };
        let delay_ms = (base_ms.max(40) * step as u32).clamp(45, 180);
        let lines = image_to_dense_ascii(frame.buffer());
        frames.push(AsciiFrame { lines, delay_ms });
    }
    if frames.len() < 2 {
        return Err(Error::Invalid("Not enough sampled GIF frames".to_string()));
    }

    Ok(AsciiScene {
        title,
        category,
        source,
        frames,
    })
}

/// Converts a single RGBA frame into `ROWS` dense, auto-contrasted, run-length colored ASCII lines.
fn image_to_dense_ascii(img: &RgbaImage) -> Vec<AsciiLine> {
    let w = img.width().max(1) as f32;
    let h = img.height().max(1) as f32;

    // Monospace glyph aspect ratio (~0.56 width/height) -> compute widescreen center-crop.
    let target_aspect = (COLS as f32 * 0.56) / (ROWS as f32);
    let src_aspect = w / h;
    let (crop_x, crop_y, crop_w, crop_h) = if src_aspect > target_aspect {
        let new_w = h * target_aspect;
        ((w - new_w) * 0.5, 0.0, new_w, h)
    } else {
        let new_h = w / target_aspect;
        (0.0, (h - new_h) * 0.5, w, new_h)
    };

    // Pass 1: 2x2 supersampled RGB + luminance per cell.
    let total = COLS * ROWS;
    let mut cells = Vec::with_capacity(total);
    let mut lums = Vec::with_capacity(total);
    let cell_w = crop_w / COLS as f32;
    let cell_h = crop_h / ROWS as f32;
    let max_x = img.width().saturating_sub(1);
    let max_y = img.height().saturating_sub(1);

    for row in 0..ROWS {
        for col in 0..COLS {
            let mut r_sum = 0.0f32;
            let mut g_sum = 0.0f32;
            let mut b_sum = 0.0f32;
            for sy in [0.25f32, 0.75] {
                for sx in [0.25f32, 0.75] {
                    let px = ((crop_x + (col as f32 + sx) * cell_w) as u32).min(max_x);
                    let py = ((crop_y + (row as f32 + sy) * cell_h) as u32).min(max_y);
                    let p = img.get_pixel(px, py).0;
                    let a = p[3] as f32 / 255.0;
                    r_sum += p[0] as f32 * a;
                    g_sum += p[1] as f32 * a;
                    b_sum += p[2] as f32 * a;
                }
            }
            let r = (r_sum * 0.25).clamp(0.0, 255.0);
            let g = (g_sum * 0.25).clamp(0.0, 255.0);
            let b = (b_sum * 0.25).clamp(0.0, 255.0);
            let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            cells.push((r, g, b, lum));
            lums.push(lum);
        }
    }

    // Adaptive percentile contrast stretching (4th .. 96th) for sharp, dense cinema detail.
    lums.sort_by(|a, b| a.total_cmp(b));
    let lo = lums[(total as f32 * 0.04) as usize];
    let hi = lums[((total as f32 * 0.96) as usize).min(total - 1)];
    let range = (hi - lo).max(32.0);
    let ramp_max = (DENSE_RAMP.len() - 1) as f32;

    // Pass 2: build dense ASCII strings + run-length merged RGB color spans.
    let mut lines = Vec::with_capacity(ROWS);
    for row in 0..ROWS {
        let mut text = String::with_capacity(COLS);
        let mut spans: Vec<(Range<usize>, u32)> = Vec::new();
        for col in 0..COLS {
            let (r, g, b, lum) = cells[row * COLS + col];
            let norm = ((lum - lo) / range).clamp(0.0, 1.0);
            // Slight gamma lift so mid-tones stay dense & expressive.
            let shaped = norm.powf(0.88);
            let idx = (shaped * ramp_max).round() as usize;
            let ch = DENSE_RAMP[idx.min(DENSE_RAMP.len() - 1)] as char;
            text.push(ch);

            if ch != ' ' {
                // Mild saturation boost + 4-bit quantization so adjacent pixels merge cleanly.
                let gray = lum;
                let sat = 1.22;
                let rq = ((gray + (r - gray) * sat).clamp(24.0, 255.0) as u8) & 0xF0;
                let gq = ((gray + (g - gray) * sat).clamp(24.0, 255.0) as u8) & 0xF0;
                let bq = ((gray + (b - gray) * sat).clamp(24.0, 255.0) as u8) & 0xF0;
                let rgb = (u32::from(rq) << 16) | (u32::from(gq) << 8) | u32::from(bq);
                if let Some((last_range, last_rgb)) = spans.last_mut()
                    && *last_rgb == rgb
                    && last_range.end == col
                {
                    last_range.end = col + 1;
                } else {
                    spans.push((col..col + 1, rgb));
                }
            }
        }
        lines.push(AsciiLine { text, spans });
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::gif::GifEncoder;
    use image::{Delay, Frame, Rgba};

    #[test]
    fn decodes_synthetic_animated_gif_into_dense_colored_ascii() {
        let mut bytes = Vec::new();
        {
            let mut encoder = GifEncoder::new(&mut bytes);
            for f in 0..4u8 {
                let mut img = RgbaImage::new(64, 32);
                for y in 0..32 {
                    for x in 0..64 {
                        let r = ((x as u16 * 4 + f as u16 * 40) % 256) as u8;
                        let g = ((y as u16 * 8) % 256) as u8;
                        let b = 180u8.wrapping_sub(f * 30);
                        img.put_pixel(x, y, Rgba([r, g, b, 255]));
                    }
                }
                let frame = Frame::from_parts(img, 0, 0, Delay::from_numer_denom_ms(75, 1));
                encoder.encode_frame(frame).unwrap();
            }
        }

        let scene = decode_gif_to_ascii(&bytes, "Test Film".to_string(), "CINEMA", "test").unwrap();
        assert_eq!(scene.frames.len(), 4);
        for frame in &scene.frames {
            assert_eq!(frame.lines.len(), ROWS);
            assert!(frame.lines.iter().all(|l| l.text.len() == COLS));
            let non_space: usize = frame
                .lines
                .iter()
                .map(|l| l.text.bytes().filter(|&b| b != b' ').count())
                .sum();
            assert!(
                non_space > (COLS * ROWS) / 2,
                "expected dense ASCII frame, got only {non_space} glyphs"
            );
            assert!(frame.lines.iter().any(|l| !l.spans.is_empty()));
        }
        let _ = scene.frame_at(0.5);
    }

    #[test]
    fn mixer_produces_distinct_values_for_consecutive_seeds() {
        let a = mix(1);
        let b = mix(2);
        let c = mix(3);
        assert_ne!(a, b);
        assert_ne!(b, c);
        assert_ne!(a, c);
    }
}
