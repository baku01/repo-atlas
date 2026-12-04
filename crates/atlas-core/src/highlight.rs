//! Syntax highlighting for the file viewer and diffs (pure Rust, `fancy-regex` backend).

use std::sync::OnceLock;

use syntect::easy::HighlightLines;
use syntect::highlighting::{FontStyle, Theme, ThemeSet};
use syntect::parsing::{SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

/// Files with more lines than this are highlighted only up to this limit.
pub const MAX_HIGHLIGHT_LINES: usize = 6000;
/// Longer lines are not tokenized (minified bundles would stall the parser).
pub const MAX_HIGHLIGHT_LINE_LEN: usize = 1500;

/// A run of text with one style. `color == None` means "use the default text color".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    /// `0xRRGGBB`
    pub color: Option<u32>,
    pub bold: bool,
    pub italic: bool,
}

struct Engine {
    syntaxes: SyntaxSet,
    dark: Theme,
    light: Theme,
}

fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let themes = ThemeSet::load_defaults();
        let dark = themes
            .themes
            .get("base16-ocean.dark")
            .or_else(|| themes.themes.values().next())
            .cloned()
            .unwrap_or_default();
        let light = themes
            .themes
            .get("InspiredGitHub")
            .or_else(|| themes.themes.values().next())
            .cloned()
            .unwrap_or_default();
        Engine {
            syntaxes: two_face::syntax::extra_newlines(),
            dark,
            light,
        }
    })
}

fn find_syntax<'a>(set: &'a SyntaxSet, path: &str, first_line: &str) -> &'a SyntaxReference {
    let file = path.rsplit('/').next().unwrap_or(path);
    if let Some((_, extension)) = file.rsplit_once('.')
        && let Some(found) = set.find_syntax_by_extension(extension)
    {
        return found;
    }
    if let Some(found) = set.find_syntax_by_extension(file) {
        return found;
    }
    if let Some(found) = set.find_syntax_by_token(file) {
        return found;
    }
    if !first_line.trim().is_empty()
        && let Some(found) = set.find_syntax_by_first_line(first_line)
    {
        return found;
    }
    set.find_syntax_plain_text()
}

/// Human readable language name for a path (`Rust`, `Plain Text`, ...).
pub fn language_name(path: &str) -> String {
    let engine = engine();
    find_syntax(&engine.syntaxes, path, "").name.clone()
}

fn clean(text: &str) -> String {
    text.trim_end_matches(['\n', '\r']).replace('\t', "    ")
}

fn plain_line(line: &str) -> Vec<Span> {
    let text = clean(line);
    if text.is_empty() {
        return Vec::new();
    }
    vec![Span {
        text,
        color: None,
        bold: false,
        italic: false,
    }]
}

/// Highlights `text`, returning one `Vec<Span>` per line (without line terminators).
pub fn highlight(path: &str, text: &str, dark: bool) -> Vec<Vec<Span>> {
    let engine = engine();
    let first_line = text.lines().next().unwrap_or("");
    let syntax = find_syntax(&engine.syntaxes, path, first_line);
    let theme = if dark { &engine.dark } else { &engine.light };
    let mut highlighter = HighlightLines::new(syntax, theme);
    let mut out: Vec<Vec<Span>> = Vec::new();
    for (index, line) in LinesWithEndings::from(text).enumerate() {
        if index >= MAX_HIGHLIGHT_LINES || line.len() > MAX_HIGHLIGHT_LINE_LEN {
            out.push(plain_line(line));
            continue;
        }
        match highlighter.highlight_line(line, &engine.syntaxes) {
            Ok(ranges) => {
                let mut spans = Vec::with_capacity(ranges.len());
                for (style, piece) in ranges {
                    let piece = clean(piece);
                    if piece.is_empty() {
                        continue;
                    }
                    let c = style.foreground;
                    spans.push(Span {
                        text: piece,
                        color: Some(
                            (u32::from(c.r) << 16) | (u32::from(c.g) << 8) | u32::from(c.b),
                        ),
                        bold: style.font_style.bits() & FontStyle::BOLD.bits() != 0,
                        italic: style.font_style.bits() & FontStyle::ITALIC.bits() != 0,
                    });
                }
                out.push(spans);
            }
            Err(_) => out.push(plain_line(line)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_languages() {
        assert_eq!(language_name("src/main.rs"), "Rust");
        assert_eq!(language_name("README.md"), "Markdown");
        assert_eq!(language_name("no_extension_file_xyz"), "Plain Text");
    }

    #[test]
    fn highlights_rust_into_multiple_spans() {
        let lines = highlight("a.rs", "fn main() {\n    let x = 1;\n}\n", true);
        assert_eq!(lines.len(), 3);
        assert!(
            lines[0].len() > 1,
            "keywords and punctuation get their own spans"
        );
        let joined: String = lines[1].iter().map(|s| s.text.as_str()).collect();
        assert_eq!(joined, "    let x = 1;");
    }

    #[test]
    fn plain_text_has_no_color() {
        let lines = highlight("notes.unknownext", "hello\n\nworld", false);
        assert_eq!(lines.len(), 3);
        assert!(lines[1].is_empty());
    }

    #[test]
    fn long_lines_skip_tokenizing() {
        let long = "a".repeat(MAX_HIGHLIGHT_LINE_LEN + 10);
        let lines = highlight("x.rs", &long, true);
        assert_eq!(lines[0].len(), 1);
        assert_eq!(lines[0][0].color, None);
    }
}
