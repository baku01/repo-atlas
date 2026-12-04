# GPUI notes

* Dependency: `gpui` and `gpui_platform` from <https://github.com/zed-industries/zed/tree/main/crates/gpui>, pinned to the **stable tag `v1.31.0`** (`d62d34e7670e83f6972ce583a54530bab66e8d9e`). The crates.io `gpui` (0.2.2) is frozen since Oct 2025 and has no `gpui_platform`, so a git dependency is the only way to track the framework.
* `default-features = false` mirrors Zed's own workspace: Linux backends are not pulled in. `gpui_platform` adds `font-kit` (macOS text rendering — without it no text is drawn) and automatically the Windows manifest.
* `rust-toolchain.toml` is the toolchain of that Zed tag (1.100.0). `.cargo/config.toml` reproduces Zed's Windows flags (`+crt-static`, `windows_slim_errors`) and `MACOSX_DEPLOYMENT_TARGET`.
* `[patch.crates-io] async-task` is copied from Zed's root `Cargo.toml` at the same tag (its scheduler relies on the patched waker behaviour). `Cargo.lock` was seeded from Zed's lock file so transitive versions match what GPUI was tested with; Cargo prunes what is unused.
* **macOS shaders**: GPUI compiles Metal shaders in `build.rs`, which needs the Xcode *Metal Toolchain* (not bundled with Xcode 26; actions/runner-images#13014). The feature `runtime-shaders` (→ `gpui_platform/runtime_shaders`) compiles them at run time instead and is enabled in CI and releases.
* **Windows**: HLSL is compiled with `fxc.exe` from the Windows SDK, present on `windows-latest`; this is why Windows builds are never cross-compiled.

## Upgrading GPUI

1. Pick a new Zed tag, `git ls-remote --tags https://github.com/zed-industries/zed 'v*'`.
2. Replace the `rev` of `gpui` / `gpui_platform` in the root `Cargo.toml`.
3. Copy the tag's `rust-toolchain.toml` channel and the `[patch.crates-io]` entries that apply to macOS/Windows.
4. Read the diff of `crates/gpui/examples/*.rs` (they are the only API documentation that is always current) and fix the compile errors CI reports.

## API pitfalls already handled in the code

* `cx.listener(...)` closures are `Fn`: clone captured strings inside, never move them out.
* `.id(...)` must precede `.on_click`, `.hover`, `.overflow_y_scroll`.
* `uniform_list` rows are produced through `cx.processor(Self::method)`.
* Text input follows `examples/input.rs` (IME-aware `EntityInputHandler`).

## Visual pitfalls (read before touching layout)

* **GPUI never draws scrollbars.** `overflow_*_scroll()` and `uniform_list` only react to the
  wheel / trackpad; Zed paints its bars itself (`crates/ui/src/components/scrollbar.rs`). Every
  scrolled area here gets one from `crates/atlas-app/src/scrollbar.rs`:
  `scrollbar::frame(list.track_scroll(&handle), scrollbar::vertical(id, &handle, t))`, or a
  `.relative()` parent + `scrollbar::vertical/both(...)` as its **last** child (it must prepaint
  after the scrolled element so the handle already holds this frame's `max_offset`).
  A `ScrollHandle` / `UniformListScrollHandle` stored in the view is required (`track_scroll`).
* **Horizontal scrolling in `uniform_list`** needs
  `.with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)` plus
  `.with_width_from_item(Some(widest_row))`; the row is measured with `MaxContent`, so give it an
  intrinsic width (`min_w`) instead of relying on `flex_1` children.
* **Sticky gutters**: rows are placed at `scroll_offset.x`; an `.absolute().left(-offset.x)` child
  stays pinned (the offset read inside the row processor is already clamped for the frame).
* `ScrollHandle::scroll_to_item(ix)` indexes the **direct children** of the scrolled div.
* Content masks are rectangular: a child with a background inside a rounded `overflow_hidden`
  parent must round its own corners (`rounded_t` / `rounded_b`).
* ASCII art from `ascii_cinema` maps bright pixels to dense glyphs: it must sit on a dark
  background in both themes, with line height `font × advance / 0.56` (the decoder's cell aspect).
