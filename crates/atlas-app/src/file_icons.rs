//! Official Zed file & folder SVG icons embedded in the binary via `gpui::AssetSource`,
//! mapped by filename and extension with language-specific accent tints.

use std::borrow::Cow;

use gpui::{AssetSource, Hsla, Pixels, Result, SharedString, Svg, prelude::*, px, rgba, svg};

use crate::theme::Theme;

macro_rules! icon_assets {
    ($($name:literal),* $(,)?) => {
        const ICON_TABLE: &[(&str, &[u8])] = &[
            $((
                concat!("file_icons/", $name, ".svg"),
                include_bytes!(concat!("../../../assets/file_icons/", $name, ".svg")),
            )),*
        ];
    };
}

macro_rules! ui_icon_assets {
    ($($name:literal),* $(,)?) => {
        const UI_ICON_TABLE: &[(&str, &[u8])] = &[
            $((
                concat!("ui_icons/", $name, ".svg"),
                include_bytes!(concat!("../../../assets/ui_icons/", $name, ".svg")),
            )),*
        ];
    };
}

icon_assets!(
    "archive",
    "astro",
    "audio",
    "book",
    "bun",
    "c",
    "chevron_down",
    "chevron_left",
    "chevron_right",
    "code",
    "coffeescript",
    "cpp",
    "css",
    "dart",
    "database",
    "diff",
    "docker",
    "editorconfig",
    "elixir",
    "elm",
    "erlang",
    "eslint",
    "file",
    "folder",
    "folder_open",
    "font",
    "fsharp",
    "git",
    "gitlab",
    "gleam",
    "go",
    "graphql",
    "hash",
    "haskell",
    "hcl",
    "helm",
    "html",
    "image",
    "info",
    "java",
    "javascript",
    "julia",
    "jupyter",
    "kdl",
    "kotlin",
    "lock",
    "lua",
    "metal",
    "nim",
    "nix",
    "notebook",
    "ocaml",
    "odin",
    "package",
    "php",
    "prettier",
    "prisma",
    "python",
    "r",
    "react",
    "ruby",
    "rust",
    "sass",
    "scala",
    "settings",
    "swift",
    "terminal",
    "terraform",
    "toml",
    "typescript",
    "v",
    "video",
    "vue",
    "wgsl",
    "yaml",
    "zig",
);

ui_icon_assets!(
    "arrow_up_right",
    "check",
    "close",
    "git_branch",
    "github",
    "lock_outlined",
    "magnifying_glass",
    "moon",
    "plus",
    "pull_request",
    "rotate_cw",
    "settings",
    "star",
    "star_filled",
    "sun",
    "tag",
    "warning",
);

pub struct AtlasAssets;

impl AssetSource for AtlasAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(ICON_TABLE
            .iter()
            .chain(UI_ICON_TABLE.iter())
            .find(|(key, _)| *key == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(ICON_TABLE
            .iter()
            .chain(UI_ICON_TABLE.iter())
            .filter(|(key, _)| key.starts_with(path))
            .map(|(key, _)| SharedString::from(*key))
            .collect())
    }
}

fn c(hex: u32) -> Hsla {
    rgba(hex).into()
}

/// Renders an embedded Zed file SVG icon at `size` tinted in `color`.
pub fn render_svg(name: &str, size: Pixels, color: Hsla) -> Svg {
    svg()
        .path(SharedString::from(format!("file_icons/{name}.svg")))
        .size(size)
        .flex_none()
        .text_color(color)
}

/// Renders an embedded Zed UI SVG icon (`assets/ui_icons/<name>.svg`) at `size` tinted in `color`.
pub fn ui_icon(name: &str, size: f32, color: Hsla) -> Svg {
    svg()
        .path(SharedString::from(format!("ui_icons/{name}.svg")))
        .size(px(size))
        .flex_none()
        .text_color(color)
}

/// Renders a disclosure chevron (`chevron_down` or `chevron_right`).
pub fn chevron(expanded: bool, t: &Theme) -> Svg {
    render_svg(
        if expanded {
            "chevron_down"
        } else {
            "chevron_right"
        },
        px(12.),
        t.text_disabled,
    )
}

/// Renders a Zed folder icon (open or closed), tinted for special folder names.
pub fn folder_icon(name: &str, expanded: bool, t: &Theme) -> Svg {
    let lower = name.to_ascii_lowercase();
    let color = match lower.as_str() {
        ".github" | ".git" => {
            if t.is_dark {
                c(0xF0883EFF)
            } else {
                c(0xC65314FF)
            }
        }
        "src" | "crates" | "lib" | "packages" => t.text_accent,
        "assets" | "images" | "img" | "screenshots" | "icons" | "media" => {
            if t.is_dark {
                c(0xD2A8FFFF)
            } else {
                c(0x8250DFFF)
            }
        }
        "components" | "ui" | "views" => {
            if t.is_dark {
                c(0x56D364FF)
            } else {
                c(0x1A7F37FF)
            }
        }
        "docs" | "documentation" => {
            if t.is_dark {
                c(0x79C0FFFF)
            } else {
                c(0x0969DAFF)
            }
        }
        "scripts" | "bin" | "tools" => t.warning,
        _ => {
            if t.is_dark {
                c(0x8B949EFF)
            } else {
                c(0x6E7781FF)
            }
        }
    };
    render_svg(
        if expanded { "folder_open" } else { "folder" },
        px(15.),
        color,
    )
}

/// Resolves `(icon_name, color)` for a file path or filename using Zed's icon set.
pub fn file_icon_spec(path: &str, t: &Theme) -> (&'static str, Hsla) {
    let filename = path.rsplit('/').next().unwrap_or(path);
    let lower = filename.to_ascii_lowercase();
    let dark = t.is_dark;

    let orange = if dark { c(0xF0883EFF) } else { c(0xC2410CFF) };
    let blue = if dark { c(0x58A6FFFF) } else { c(0x0969DAFF) };
    let cyan = if dark { c(0x39C5CFFF) } else { c(0x0284C7FF) };
    let yellow = if dark { c(0xE3B341FF) } else { c(0xB45309FF) };
    let green = if dark { c(0x56D364FF) } else { c(0x15803DFF) };
    let purple = if dark { c(0xBC8CFFFF) } else { c(0x7E22CEFF) };
    let pink = if dark { c(0xF778BAFF) } else { c(0xBE185DFF) };
    let red = if dark { c(0xFF7B72FF) } else { c(0xDC2626FF) };
    let muted = t.text_secondary;

    // Special exact filenames (Zed conventions)
    match lower.as_str() {
        "cargo.toml" => return ("toml", orange),
        "cargo.lock" | "package-lock.json" | "yarn.lock" | "pnpm-lock.yaml" | "bun.lockb"
        | "bun.lock" | "poetry.lock" | "flake.lock" | "gemfile.lock" => return ("lock", muted),
        "package.json" => return ("package", green),
        "dockerfile"
        | "docker-compose.yml"
        | "docker-compose.yaml"
        | "compose.yml"
        | "compose.yaml"
        | ".dockerignore" => return ("docker", blue),
        ".gitignore" | ".gitattributes" | ".gitmodules" | ".gitkeep" => return ("git", orange),
        ".gitlab-ci.yml" => return ("gitlab", orange),
        ".editorconfig" => return ("editorconfig", muted),
        ".prettierrc"
        | ".prettierrc.json"
        | ".prettierrc.js"
        | ".prettierrc.yml"
        | ".prettierignore"
        | "prettier.config.js"
        | "prettier.config.mjs" => {
            return ("prettier", pink);
        }
        ".eslintrc" | ".eslintrc.json" | ".eslintrc.js" | ".eslintrc.cjs" | "eslint.config.js"
        | "eslint.config.mjs" => return ("eslint", purple),
        "license" | "license.md" | "license.txt" | "copying" => return ("info", yellow),
        "readme" | "readme.md" | "changelog.md" => return ("book", blue),
        "makefile" | "cmakelists.txt" | "justfile" => return ("terminal", green),
        "bunfig.toml" => return ("bun", yellow),
        _ => {}
    }

    if lower.starts_with("readme.") && lower.ends_with(".md") {
        return ("book", blue);
    }
    if lower.starts_with("dockerfile.") {
        return ("docker", blue);
    }
    if lower.ends_with(".d.ts") {
        return ("typescript", blue);
    }
    if lower.starts_with(".env") {
        return ("settings", yellow);
    }

    let ext = lower.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    match ext {
        "rs" => ("rust", orange),
        "ts" | "mts" | "cts" => ("typescript", blue),
        "tsx" | "jsx" => ("react", cyan),
        "js" | "mjs" | "cjs" => ("javascript", yellow),
        "json" | "jsonc" | "json5" => ("code", yellow),
        "toml" => ("toml", orange),
        "yml" | "yaml" => ("yaml", purple),
        "md" | "mdx" | "markdown" => ("book", blue),
        "html" | "htm" => ("html", orange),
        "css" => ("css", blue),
        "scss" | "sass" | "less" => ("sass", pink),
        "py" | "pyi" | "pyw" => ("python", blue),
        "go" => ("go", cyan),
        "c" | "h" => ("c", blue),
        "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" => ("cpp", blue),
        "java" => ("java", red),
        "kt" | "kts" => ("kotlin", purple),
        "swift" => ("swift", orange),
        "rb" | "gemspec" => ("ruby", red),
        "php" => ("php", purple),
        "lua" => ("lua", blue),
        "zig" => ("zig", yellow),
        "sh" | "bash" | "zsh" | "fish" | "ps1" | "bat" | "cmd" => ("terminal", green),
        "sql" | "sqlite" | "db" => ("database", cyan),
        "graphql" | "gql" => ("graphql", pink),
        "vue" => ("vue", green),
        "astro" => ("astro", orange),
        "dart" => ("dart", cyan),
        "ex" | "exs" => ("elixir", purple),
        "elm" => ("elm", cyan),
        "erl" | "hrl" => ("erlang", red),
        "fs" | "fsi" | "fsx" => ("fsharp", blue),
        "gleam" => ("gleam", pink),
        "hs" | "lhs" => ("haskell", purple),
        "jl" => ("julia", purple),
        "ipynb" => ("jupyter", orange),
        "kdl" => ("kdl", pink),
        "metal" => ("metal", muted),
        "wgsl" | "glsl" | "hlsl" => ("wgsl", purple),
        "nim" => ("nim", yellow),
        "nix" => ("nix", cyan),
        "ml" | "mli" => ("ocaml", orange),
        "odin" => ("odin", blue),
        "prisma" => ("prisma", cyan),
        "r" => ("r", blue),
        "scala" | "sc" => ("scala", red),
        "tf" | "tfvars" => ("terraform", purple),
        "hcl" => ("hcl", purple),
        "v" => ("v", blue),
        "coffee" => ("coffeescript", yellow),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "ico" | "icns" | "bmp" => {
            ("image", purple)
        }
        "mp3" | "wav" | "ogg" | "flac" | "m4a" => ("audio", pink),
        "mp4" | "mov" | "webm" | "mkv" | "avi" => ("video", pink),
        "zip" | "tar" | "gz" | "xz" | "bz2" | "7z" | "rar" | "zst" => ("archive", yellow),
        "ttf" | "otf" | "woff" | "woff2" => ("font", red),
        "diff" | "patch" => ("diff", green),
        "lock" => ("lock", muted),
        "ini" | "cfg" | "conf" | "plist" | "xml" => ("settings", muted),
        _ => ("file", muted),
    }
}

/// Renders a Zed file icon matching the given path/filename.
pub fn file_icon(path: &str, size: f32, t: &Theme) -> Svg {
    let (name, color) = file_icon_spec(path, t);
    render_svg(name, px(size), color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_common_extensions_and_filenames() {
        let t = Theme::dark();
        assert_eq!(file_icon_spec("src/main.rs", &t).0, "rust");
        assert_eq!(file_icon_spec("src/App.tsx", &t).0, "react");
        assert_eq!(file_icon_spec("src/lib/cache.ts", &t).0, "typescript");
        assert_eq!(file_icon_spec("package.json", &t).0, "package");
        assert_eq!(file_icon_spec("package-lock.json", &t).0, "lock");
        assert_eq!(file_icon_spec("README.en.md", &t).0, "book");
        assert_eq!(file_icon_spec(".gitignore", &t).0, "git");
        assert_eq!(file_icon_spec("icon.png", &t).0, "image");
        assert_eq!(file_icon_spec("LICENSE", &t).0, "info");
    }

    #[test]
    fn embedded_assets_load() {
        let assets = AtlasAssets;
        assert!(assets.load("file_icons/rust.svg").unwrap().is_some());
        assert!(assets.load("file_icons/folder.svg").unwrap().is_some());
        assert!(assets.load("file_icons/folder_open.svg").unwrap().is_some());
        assert!(assets.load("ui_icons/lock_outlined.svg").unwrap().is_some());
        assert!(assets.load("ui_icons/star_filled.svg").unwrap().is_some());
        assert!(assets.load("ui_icons/sun.svg").unwrap().is_some());
        assert!(assets.load("ui_icons/moon.svg").unwrap().is_some());
        assert!(assets.load("ui_icons/tag.svg").unwrap().is_some());
        assert!(assets.load("file_icons/missing.svg").unwrap().is_none());
    }
}
