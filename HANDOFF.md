# Koharu fork — handoff

Windows-only Tauri (CEF) desktop app for translating manga pages, forked from [koharu-rs/koharu](https://github.com/koharu-rs/koharu) `0.83.5`, maintained at https://github.com/anrihaglund/koharu. The root LICENSE and CONTRIBUTORS files were deleted on purpose; keep `README.md` short (build and first use). Read `AGENTS.md` too.

## Hard constraints

- Never rebase onto upstream 0.84+ or adopt its Block/Balloon/Panel layering or Story tab: the single managed Text group per page is core. Upstream fixes are ported into this scene model, presentation-only.
- No updater. `tauri.windows.conf.json` keeps `signCommand` removed (NSIS fails otherwise). NSIS is per-user.
- The `.khr` `application_id` (`0x4B484652`, "KHFR") never changes.
- Dark mode only: no light palette, theme setting or `next-themes`. `app/layout.tsx` keeps `dark` on `<html>` because `packages/ui` styles through `dark:` variants (some override plain classes, so don't unwrap them blindly); `:root` holds the dark values and the window uses `"theme": "Dark"`. The docs site has its own switch.
- Never reintroduce other UI locales or a language setting, the `.khrproj` format, per-stroke "Paint N" layers, or network telemetry without an explicit setting.

## Layout

Rust crates (`crates/`):
- `koharu` (Tauri shell), `koharu-app` (commands, preferences, shortcuts, lifecycle), `koharu-desktop` (page frames for the webview, transform commits, the rasterizer shared by export and previews).
- `koharu-scene` (project model, re-exports `Session`): pages with at most one managed Text group (created on demand, deletable, so use `PageRef::text_group() -> Option`), a Cleanup layer, `SourceText` with an `Origin` (user or generated), regions tagged with their producer.
- `koharu-storage` (the `.khr` file), `koharu-pipeline` (`src/stages/`, `src/config.rs`, CLI `src/bin/run.rs`).
- `koharu-ml` on `koharu-torch`/`-sys`: `koharu_layout_3`, `charspot`, `lama`. `koharu-translator`: OpenAI-compatible client.
- Also `-renderer`, `-rasterizer`, `-canvas` (`web.rs` is wasm32-only), `-psd`, `-config`, `-runtime` (downloads), `-secrets`, `-bindgen`.

Frontend (`packages/`): `koharu` (Next.js static export, React Query, store in `lib/store.ts`, Base UI), `bridge` (generated `src/protocol.ts`, wasm canvas), `ui` (shadcn-style, double quotes, never formatted), `docs`. English only: one locale file loaded by `lib/i18n.ts`.

**LibTorch** (2.16, ROCm 10.2.0; library list in `koharu-runtime/.../packages/rocm.rs` must match the wheels): `koharu-torch-sys/include/` is the `koharu-rs/torch` shim release's headers, verbatim; `koharu-torch` generates all operators from them at build time. To bump: set `SHIM`/`LIBTORCH` in `koharu-torch-sys/src/lib.rs`, replace `include/`, `cargo check -p koharu-ml`. Old version folders in the runtime store can be deleted.

## Differences from 0.83.5

### Storage (`.khr`; format, locking and collection: `koharu-storage`'s README)
- Each brush/inpaint stroke stores the whole Cleanup layer again, so collection matters. `Session` keeps 256 undo revisions (`Project::forget_trimmed_steps` drops the app's undo groups reaching past them), and `close_current_project` awaits collection because callers then delete/rename/copy/exit. The pipeline writes Cleanup PNGs with `Default` compression and adaptive filtering (`Fast` doubled them); brush saves keep `write_to`'s fast level for speed, and reuse the renderer's decoded pixels.
- Exclusivity is SQLite's own lock: a whole-file lock would block SQLite itself.
- Tests: `cargo test -p koharu-storage -p koharu-scene --lib`.

### Models and translation
- One model per stage: `koharu-layout-3`, `manga-ocr-charspot` and `lama` (LaMa-Halo). Translation only through an OpenAI-compatible server (default `http://127.0.0.1:1337/v1`, no model, reasoning/vision off), configured on the Pipeline settings page. Removed saved models/providers fall back to defaults.
- Japanese to English only (`Language`). RTL shaping and non-Latin font fallbacks remain.
- The three are the owner's checkpoints, each pinned by revision in its module in `koharu-ml` and ported from the reference code named at the top of that module. All three were compared with their references on pages of the debug project (2026-12-31). In FP32 on the CPU they match: Layout 3's boxes within 0.002 px (one page); CharSpot's outputs within 3e-4 on identical pixels (its resize rounds a little differently from Pillow's); LaMa's images within 7 levels of 255. On an RTX 3060, in BF16, CharSpot read the reference's text from all 79 crops and Layout 3 found 78 of 79 pieces, losing a sound effect whose score sat on a threshold; in FP32 it found it. LaMa-Halo's generator runs in FP32 everywhere: in BF16 it smeared small windows, and FP32 takes about 0.7 GiB more at 768 x 768. Deliberate divergences are commented where they are.
- Layout 3 finds text and onomatopoeia only, no bubbles or panels: translations fit the text's own region. Bubble scene types and layout remain for projects that have them. `infer_typography` supplies typography. Options: `onomatopoeia` (off drops SFX), `dilation` and the two thresholds.
- LaMa-Halo's detector adds up to `HALO_RADIUS` pixels around the mask; inpainting keeps those painted pixels.
- Translation retries transient HTTP errors, reads the first JSON object in a reply, asks once more on unusable or blank answers, and keeps the source text if a page fails. A reply is waited for ten minutes and a timed-out one is not retried (the shared HTTP client has no read timeout on purpose).

### Editor
- File-only menu bar (project open only; the start screen has a gear). Undo/redo/select-all/delete are keyboard-only. Scope defaults to `project` (also in `tests/setup.ts`).
- Shortcuts: `ShortcutsConfig` (`[shortcuts]` in `~/.koharufork/config.toml`). Alt+wheel pans, Shift+wheel sizes brushes (Rust defaults and `defaultGestures` stay in step). Settings lists only Tools and Toggles and asks before stealing a key; the rest is `config.toml`-only on purpose.
- Layers: only text layers expand; no eye/lock icons (Q/W), opacity or reorder controls (`moveLayer` stays in the backend). All but the original artwork are deletable. Q/W are not edits: `commit_unrecorded` keeps them out of history, undo ignores `Visibility`, and opening a project shows both layers again.
- Stop cancels stage tasks at once (`execution.rs` runs them in a `JoinSet`; `StopToken::cancelled`), never a commit. Work already on a rayon thread finishes unused.
- The runtime downloads after the window is up (`start_runtime` in `koharu-app`), so torch is not loaded at startup: load models on `koharu_ml::ready`, never a `device()` kept from before (ROCm's index is probed during start). A dropped download reports itself finished.
- `ActivityCenter` sits in `KoharuApp` (all views).
- Detection skips a page/scope only while text is `RecognizedFrom` one of its text regions; `delete_layers` removes orphaned regions.
- Page rail: arrows only on the highlighted page; double-click "Edit page" is the only rename/delete route (no confirmation). `PageItem` height must equal `pageRowHeight` (72 px, 2 px gaps).
- Page switching: prefetch (`Desktop::prepare_page`) has its own request counter so it can't cancel the shown page. Frame cache cap 768 MiB. The renderer's retained image nodes hold decoded pixels and are capped by bytes too (`DEFAULT_IMAGE_CACHE_BYTES`).
- Export (`commands/output.rs`) keeps only as many pages in flight as can be encoded at once, and stages a folder export in `.koharu-export-*` inside the destination until every page has succeeded.
- Start screen rename/copy close the open project first (its file is locked); copies keep the document id.
- Detected regions (and older projects' bubbles) are never drawn on the canvas, not even for the selected text fitted to one: visual clutter.
- Text tool: boxes only by dragging; new text is centred. Brush/eraser strokes merge into Cleanup. A box needs a 12 px drag on both sides; until its translation field has focus, typed keys are held in `typeahead` and inserted there.
- Brush size can change mid-stroke: every point carries a diameter (`BrushPoint`), and a segment has its end point's. Preview (`koharu-canvas`) and commits must agree; the text eraser splits a stroke into one `EraseStroke` per size (`brush_runs`).
- Stroke previews are a mask (`koharu-rasterizer/src/brush.rs`) that only rasterizes new points, so long strokes don't lag: don't draw them as Vello paths. Only the text Brush (restore) still redraws its layer from the whole stroke.
- Strokes queue (`useStrokeSaves.ts`): one released while another saves or a model works on it is kept, saved in order, and followed by undo/redo. So stroke commands take the stroke's `page`, not an expected revision; `beginStroke` refuses a canvas showing another page, model commands return only when their job ends, and each preview stays until `settleStroke`'s revision is shown.
- OCR Brush (`o`, `add_ocr_brush`): the stroke becomes a page mask; a user-owned OCR box is fitted around it, then OCR + translation (never detection) read only painted pixels (`ocr_mask`) and inpainting cleans only those. One stroke and its jobs are one undo step (`record_into`).
- Inspector: Bold/Italic/Direction apply to all selected texts. Border width 0 is off; picking a colour or texture sets `DEFAULT_BORDER_WIDTH` (0.5, mirrored in `Project::set_text_fill`). Favourite fonts are in `TypesettingConfig` but not in Settings pickers (autosave would clobber them). Recent colours live in the `meta` table (not undoable).
- Sizing: point text ignores its frame (resizing stores an explicit size); paragraph text auto-fits up to `FIT_CEILING`. Setting a size manually must also flip `auto_fit`.

### Text effects
Stored as typography extensions (`dev.koharu.text.*`), each edit one undo step. **Any new typography write must first clear the pipeline's `writing_mode` hint**, or the User origin forces that direction.
- Texture fill (`fill`, `stroke-fill`): `image:<nonce>` plus PNG assets (≤1024 px), centred on the frame at page scale. PSD ignores them.
- Warp (`warp`, 4×4 dots, `TextWarp`): one Bezier patch on purpose (an interpolating surface moved text against the drag). The maths exists twice and must match: `koharu-rasterizer/src/warp.rs` and `packages/koharu/lib/warp.ts`. Renderer, `element_frame` and preview must all use the text's `rendered_bounds` (`cargo test -p koharu-renderer --lib warp`). Commit once on release, not per drag step. Warped runs are unhinted outlines; image fills don't bend. Text boxes resize from a ring outside the box so dots stay draggable.
- Eraser (`erase`, one selected text): Eraser cuts glyphs/border, Brush restores. Strokes are relative to the layout frame's centre, so they move and rotate but don't scale or follow text edits or warp. Capped at 64 KiB; only Reset or undo frees it. PSD editable text is not erased.
- Letter spacing (`tracking`, -300..1000) is in thousandths of the font size, in layout and PSD text alike.
- Inspector reset (`reset_text`) clears warp and erasing and restores auto geometry or uprights a user box.

### Texture Brush (`texture_brush`, `y`; `koharu-app/src/commands/texture.rs`)
First stroke samples (source + Cleanup), later strokes paint onto Cleanup. Repeating screentone is copied lattice-aligned (`koharu-renderer/src/texture.rs`; LaMa smears fine dots); other samples are grown by LaMa and mirror-tiled. The sample is in memory only; gradients aren't modelled.

### Clone Brush (`clone_brush`, `s`; `koharu-app/src/commands/clone_brush.rs`)
Upstream's Clone Stamp, ported: a plain click picks the source (no Alt), strokes copy the page's shown rasters from before the stroke onto Cleanup, Aligned is on by default. The preview is the raster layers drawn again, moved and kept inside the brush mask (`DrawMask::Keep`), so a long stroke costs no more than any other. Texture Brush's icon is the paint roller; the stamp is this one's.

### Webview/CEF gotchas
- Closing with X runs `close_current_project` before `window.destroy()`.
- The webview keeps browser habits: F5 and Ctrl+R reload it (losing a running job's channels) and a dropped file or link opens a new window. `app/providers.tsx` refuses both. Ctrl+W closes the window like its X button: Chrome reserves it, so the page cannot refuse it, and `tauri-runtime-cef` does not swallow it.
- Shortcut handlers call `releasePointerFocus`; focus returns after alt-tab through `Webview::set_focus`.
- `.startup-spinner` must keep animating despite the global `animation: none` and reduced motion (CEF reports Windows "Show animations: off" as reduce).

### Removed on purpose
Light/System themes and the Appearance tab; Edit/Process/View/Help menus, About; Agent/Codex integration; other translation providers and local llama.cpp; resources widget, status bar, page filter; updater and process plugin; telemetry. `tauri-plugin-opener` stays on the machete ignore list (`opener:default` needs a direct dependency). `ModelResources` is still streamed but not rendered.

## Upstream handling

Fixes are reviewed by hand; check koharu-rs/koharu releases manually. **Everything through 0.128.0 and `main` at `25ed13ec` has been triaged** (checked 2026-12-30): don't re-review or re-port it.

Possible future ports, declined so far: `392cc516` (relaunch via Explorer when started elevated, which CEF refuses), `9a3870dd` (NVIDIA profile against OLED flicker; owner's choice), `c8f8f642` (non-Latin shortcut layouts), `09151c3c` (pages above ~134 MP).

## Working notes

- `protocol.ts`: regenerate with `cargo run -p koharu-app --bin generate`, never edit.
- `lama/model.rs`'s generator, `koharu-torch` and `koharu-ml/src/nn` are upstream's files. Keep: `backend::precision(device)` for the `VarStore`, `inference_mode`, no Vulkan, no `jit`/`vision`/optimizers. A layer the checkpoint runs in FP32 takes a path `with_kind(Kind::Float)`, and so does LaMa's generator: keep that through upstream merges.
- `cargo build` skips test code; after scripted edits run `cargo check`.
- `cargo test` has no LibTorch on its DLL path: a test that touches a tensor is `#[ignore]`d and calls `koharu_ml::init` first. On Linux, run tests without LibTorch in `LD_LIBRARY_PATH`, or this goes unnoticed.
- After changing the canvas API: `cargo build -p koharu-canvas --target wasm32-unknown-unknown`, then `bun run --filter @koharu/bridge build` (else stale typings). Do `take()` mutations before binding `frame` from `browser`.
- Storage tests: drop every `Session`/blob handle before corrupting or reopening.
- Frontend tests touching a Base UI scroll area without waiting must `await settle()`.
- `inference.*` and `settings.shortcuts.*` share locale key names; scope scripted replacements.
- Close the app before rebuilding (locks its executable: `KoharuFork.exe` from `cargo tauri build`, `koharu.exe` from `cargo build`). Logs: `%LOCALAPPDATA%\KoharuFork\logs\KoharuFork.log` (Info and up, the pipeline's included, plus webview warnings and `canvas:` lines) and `%LOCALAPPDATA%\KoharuFork\cef\cef.log`.
- `bun run format`/`check` skip `packages/ui`; nothing in CI or `test.bat` checks docs formatting. Keep `packages/docs` in step with the UI.
- `deps.ps1` installs what building and `test.bat` need; update it when a step gains a tool. `.gitattributes` hides docs and scripts from GitHub's language bar.

### Checking Rust on Linux (agent sandboxes)
Rust 1.97 (Ubuntu `rustc-1.97`, `cargo-1.97`, `libstd-rust-1.97-dev-wasm32`, or conda-forge) plus pip `libclang` (`LIBCLANG_PATH`, `BINDGEN_EXTRA_CLANG_ARGS=-I$(gcc -print-file-name=include)`; `mesa-vulkan-drivers` for pixel tests). `koharu-app` needs no CEF download to compile or to regenerate `protocol.ts`: in a scratch copy, add `cef-dll-sys` to it with feature `dox`, install `libgtk-3-dev` and `libgtk-4-dev`, link with `RUSTFLAGS="-C link-arg=-Wl,--unresolved-symbols=ignore-all"`, and run `generate` with `LD_PRELOAD` of no-op `cef_string_utf16_clear` and `cef_string_utf8_to_utf16`. Commands with more than 7 args need `#[allow(clippy::too_many_arguments)]`. Never commit that dependency or these stubs: `__koharu_bindgen_already_loaded_library` (`koharu-bindgen/src/rewrite.rs`), `open`/`load_library`/`load_with_flags` in `koharu-runtime`, `koharu-pipeline`'s `resources/windows.rs`. Type-check `windows` calls in a scratch crate with `--target x86_64-pc-windows-msvc`. Save time and disk with `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0` and `--config profile.dev.package.koharu-rasterizer.opt-level=0`, adding `--config profile.dev.strip=true` for tests. On one core, a cold `koharu-pipeline` test build takes several 5-minute calls; rerun it, as it resumes. `cargo-machete` 0.9.2 works with 1.97.

## Dependencies

- Never run bare `cargo update` (`hf-hub` tracks git `main`, locked at `90ecc8b4`). Use `cargo update -p <name>` and `bun update --recursive`, then read the `Cargo.lock` diff.
- All Tauri crates move as one alpha set (now `tauri` alpha.7, `tauri-runtime-cef` alpha.8), resolving `windows` 0.62.2; the fork's own code uses 0.101.
- Held: nothing by choice. Git sources that still cannot move to crates.io: `hf-hub` (`main` has download-resume fixes that 1.0.0 lacks) and the `imageproc` rev (image-rs/imageproc#824 is unmerged).
- `tauri-specta` needs `default-features = false` (its default pins Tauri 2) and only claims experimental Tauri 3 support. It exports every `Option` field as optional, so the web code compares with `== null`/`!= null`.
- `bindgen` 0.73.2 must resolve to `syn 3` (`test.bat` pin-syn). `cargo update -p` can move it, `cssparser-macros` and others back to an older version of a dependency (`syn`, `windows-sys`, `getrandom`); restore those lock lines.
- `zip` 9 `name()` returns a `Result`; `postcard` has default features off.
- Dropping a dependency's last use: remove it from the manifests and lock (`cargo machete`).
- Advisories: `bun audit --prod` is clean; `cargo audit` shows 5 "unmaintained" notices with no fix. One dev-only npm advisory remains: `mint`'s `@mintlify/package-builder` pins a vulnerable `semver`. `sharp` and `js-yaml` (same package's pin) are set through `overrides`.
- After a bump: `bun run test`, `tsc`, `lint`, storage/scene tests, translator check, pin checks.

## CI and release

- `build`, `lint`, `test` run on `master` pushes and PRs (Rust on Windows), plus CodeQL; keep `test.bat`'s cargo lines in step. `release.yml` builds the unsigned NSIS installer only.
- Weekly jobs (`security-audit.yml`, `runtime-downloads.yml`) keep one issue each; GitHub disables them after 60 idle days.
- Remaining `koharu-rs`/`mayocream` references are real dependencies or provenance.

## Verification

Default to the smallest relevant check (AGENTS.md).

```bash
bun run test && bun x tsc --noEmit && bun run lint   # in packages/koharu
cargo test --workspace --tests                       # as CI; expect only the LNK4098 warning
cargo build --workspace --tests --bin koharu         # debug app for in-app testing
cargo tauri build --bundles nsis                     # installer
```

`test.bat` (Windows) is the full check; it rewrites files (`cargo fmt`, `oxfmt` on `koharu`/`bridge`, `protocol.ts`) and never commits. `quick` skips audits and the release build, `nopause` the final pause. `prune` (`scripts/prune-target.ts`) removes from `target\` what a fully passing run did not use, instead of `cargo clean`; build steps must use `call :cargo` to be recorded, and must not reach Cargo through `bun run --filter`, which moves its log to stdout (screen flooded, nothing recorded); use `bun run --cwd`. Preview: `bun scripts/prune-target.ts prune --dry-run`.
