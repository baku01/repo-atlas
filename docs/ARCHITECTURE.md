# Architecture

```
                 ┌───────────────────────────── atlas-app (GPUI) ─────────────────────────────┐
 user URL ──►    │ AtlasApp (tabs, home, settings, update banner)                              │
                 │   └─ RepoView (state, repo.rs)  ──renders──►  repo_view.rs                  │
                 │        run_async(): background thread  ─►  result applied on the UI thread  │
                 └───────────────┬──────────────────────────────────────────────────────────────┘
                                 │ blocking calls (never on the UI thread)
                 ┌───────────────▼──────────────────── atlas-core ─────────────────────────────┐
                 │ url::parse ─► RepoRef ─► provider::connect ─► GitHub | GitLab (trait Provider)│
                 │ http::Http (ureq): ETag cache, retries, rate-limit tracking, Link pagination │
                 │ graph (order + lanes) · diff · highlight (syntect) · fuzzy · settings · update│
                 └──────────────────────────────────────────────────────────────────────────────┘
```

## Principles

1. **No clone, no `git` binary.** Everything comes from REST APIs (`/commits`, `/git/trees`, `/contents`, `/compare`, `/pulls`, `/issues` on GitHub; `/repository/*`, `/merge_requests`, `/issues` on GitLab v4). A remote repository is treated as hostile input: nothing is executed, no hooks, no checkout.
2. **Provider-neutral model** (`atlas-core::model`). The UI never sees JSON; adding Bitbucket / Gitea means one new `Provider` implementation.
3. **UI thread never blocks.** `task::run_async` runs the blocking call on GPUI's background executor and applies the result to the view; stale results are discarded by comparing the request key (`current_ref`, selected commit …).
4. **Immutable data is cached forever, mutable data is revalidated.** The HTTP layer stores `ETag`s; a `304` is free of rate-limit cost on GitHub. Refresh simply re-requests.
5. **Virtualised lists.** Graph, tree, file lines, diff rows, PR and issue lists use `uniform_list`; only visible rows are built. Syntax highlighting is computed once per file on the background thread.
6. **Large repositories degrade gracefully.** Recursive tree truncation is reported (`Tree.truncated`) and the file tree itself is loaded lazily per directory; commit history is paged; commit file lists are capped; files above 2 MB are cut at a line boundary; lines above 1500 chars are not tokenized.

## Known pitfalls guarded against

| Common pitfall | Guard |
|---|---|
| Remote names containing `/` mis-split | `split_ref_path` resolves `<ref>/<path>` using the longest known ref, never `split('/')`. |
| Special characters in paths | Every URL component goes through `encode_component` / `encode_path`. |
| Submodules | Shown as opaque entries (`◈`), never traversed. |
| Rename handling | Providers' `renamed` status is preserved (`old_path`) and shown as `old → new`. |
| Third-party API drift / pagination | Pagination follows `Link` / `X-Next-Page`; all JSON access is tolerant (`s()`, `u()`, `opt_s()` never panic). |
| Settings corruption | Atomic write (tmp + rename), corrupt file moved to `settings.json.bak`. |

## Security notes

* Tokens live in `settings.json` (mode `0600` on macOS) in the per-user config directory; `GITHUB_TOKEN` / `GITLAB_TOKEN` are alternatives. OS keychain storage is on the roadmap.
* The updater refuses anything whose SHA-256 differs from `SHA256SUMS.txt`, and — when the public key was compiled in — whose checksum file has no valid Ed25519 signature.
* HTTP redirects are limited and the response size is capped (128 MB).
