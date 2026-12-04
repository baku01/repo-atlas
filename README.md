# Repo Atlas

Explore any **GitHub** or **GitLab** repository **without cloning it**. Paste a URL, get the commit
graph, branches and tags, the file tree with syntax highlighting, commit / pull-request diffs, merge
requests and issues — all read-only, straight from the hosting APIs. Native app for **macOS** and
**Windows**, written in Rust on [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui)
(the UI framework of the Zed editor).

## Features

| Area | What you get |
|---|---|
| Open | Paste `https://github.com/o/r`, `…/tree/<branch>/<path>`, `…/blob/…`, `…/commit/<sha>`, `…/pull/1`, GitLab `…/-/…` URLs (nested groups), `git@host:o/r.git`, `ssh://…`, `git clone …` lines or just `owner/name`. Command-line argument and `repo-atlas://open?url=…` deep links too. Tabs, recent list, favorites, session restore. |
| Graph | Lane layout with 10 lane colors, merge nodes, ref chips (branches / tags), multi-branch view with *show / solo* per branch, text filter (message, author, sha), keyboard navigation, incremental "load older commits". |
| Files | Lazy directory tree, **quick finder** (`Ctrl/Cmd+P`, fuzzy), syntax highlighting for ~200 languages, binary detection, big-file guard, copy path / open in browser. |
| Diff | Unified or side-by-side, intra-line change marks, rename detection badges, commit diffs and PR/MR file lists. |
| Reviews & issues | Pull requests (GitHub) / merge requests (GitLab) and issues with Open / Closed / All filters, details panel. |
| Self-hosted | GitHub Enterprise Server and self-managed GitLab (Settings → Self-hosted servers). |
| Rate limits | ETag conditional requests (free against GitHub's quota), response cache, retries, live "API remaining" indicator, tokens per host (`GITHUB_TOKEN` / `GITLAB_TOKEN` also honored). |
| Updates | Checks GitHub Releases, verifies SHA-256 **and** an Ed25519 signature, swaps the app in place; *Automatic / Notify only / Off*. |
| Themes | Dark and light. |

See [`docs/ROADMAP.md`](docs/ROADMAP.md) for what is planned.

## Keyboard shortcuts

`Ctrl` on Windows, `Cmd` on macOS.

| Shortcut | Action |
|---|---|
| `Ctrl/Cmd+T` | New tab (home) |
| `Ctrl/Cmd+W` | Close tab |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Next / previous tab |
| `Ctrl/Cmd+P` | Find file in the current ref |
| `Ctrl/Cmd+F` | Focus the commit filter |
| `Ctrl/Cmd+R` | Refresh the repository |
| `Ctrl/Cmd+,` | Settings |
| `↑` / `↓` | Move the commit selection (graph) |
| `Esc` | Close finder / diff |

## Build policy: nothing is compiled locally

All compilation, linting, testing and packaging happen in **GitHub Actions**. The sources were
reviewed statically (see [`docs/RELEASING.md`](docs/RELEASING.md)); the first CI run is the first
compile. Local machines only need a text editor and `git`.

* `.github/workflows/ci.yml` — fmt, clippy (`-D warnings` on the engine), tests, type-check of the GPUI app on macOS and Windows, dependency advisories.
* `.github/workflows/release.yml` — [release-please](https://github.com/googleapis/release-please) opens a release PR from [Conventional Commits](https://www.conventionalcommits.org); merging it tags the release, builds macOS (arm64 + x86_64) and Windows (x64), signs `SHA256SUMS.txt`, and publishes the archives that the in-app updater downloads.

## Layout

```
crates/atlas-core   engine: URL parsing, GitHub/GitLab providers, HTTP cache, graph layout, diff, highlight, settings, updater
crates/atlas-app    GPUI application (binary `repo-atlas`)
crates/atlas-tools  `atlas-sign`, the Ed25519 signer used by the release workflow
docs/               architecture, GPUI notes, release guide, roadmap
packaging/ scripts/ macOS bundle template, icon generator, packaging scripts
```

## License

Apache-2.0 — see [`LICENSE`](LICENSE). GPUI is Apache-2.0 (Zed Industries); the text input derives from GPUI's `examples/input.rs`.
