# Handoff — single-file .khr storage container + upstream model backports on Koharu 0.83.5

## Current state

- **LATEST (2026-11-27 evening, sixth pass): single-file `.khr` SQLite project container — code COMPLETE and VERIFIED, but NOT delivered.** The legacy `.khrproj` folder format (two-slot state files + loose blobs) is replaced by one `.khr` file (SQLite: project/state/blobs tables, application_id "KHRF"). Legacy folders auto-convert on open (folder renamed `<name>.khrproj.backup`). All 9 koharu-storage tests pass; in-app conversion + full detection+OCR pipeline + persistence across restart verified on the user's "debug" project. **The release is half-built**: `cargo tauri build --bundles nsis` was interrupted — `target\release\koharu.exe` WAS rebuilt 19:40 WITH the storage work, but the NSIS installer is still the 18:08 fifth-pass bundle and NO delivery happened (Desktop folder + `AppData\Local\koharu\koharu.exe` still run the 18:09 fifth-pass binaries, which do NOT have the container). **FIRST ACTION OF NEXT SESSION: rerun `cargo tauri build --bundles nsis` and deliver per protocol, then resume Phase 2 (Tier 1 fixes).**
- This pass is Phase 1 of the user-approved architectural roadmap (verbatim approval: "storage first, all the tier 1 fixes, react query/base ui, vello"). Constraints: **NO rebasing onto 0.84+; NO 0.84+ Block/Balloon/Panel layering; NO Story tab** — the single-Text-group scene is core (user: "I absolutely despise the new approach to the multiple layers. We are not rebasing.").
- **Everything below is done and shipped.** Fourth pass (2026-11-27): (a) fixed the hayai OCR BF16 crash — a raw VarStore load left f32 weights under BF16 activations, crashing the first linear ("mat1 and mat2 must have the same dtype"); the load now re-applies `crate::backend::set_precision` like the highres port always did — verified by the hayai checkpoint test (exact upstream text) AND a live detection+OCR run. (b) Model roster purge per user direction: Detection keeps ONLY koharu-layout-highres; OCR keeps ONLY hayai-ocr (paddle removed in the fifth pass); Inpainting keeps ONLY LaMa; the entire GGUF translation catalog was emptied — translation runs through localhost servers (LM Studio, OpenAI-compatible) and hosted API providers. Removed modules: koharu_layout_rfdetr_seg_2xl, manga_ocr, baberu_ocr, aot_inpainting, flux2_klein, rorem_mixed, paddle_ocr_vl(_quantized), and the koharu-diffusion dependency (Feature::Diffusion dropped from `koharu_ml::init`; the koharu-diffusion crate itself stays in the tree — sibling session work untouched).
- Ground truth measured on 2026-11-27 ~19:42 (after the sixth pass, immediately before the handoff commit):
  - Frontend vitest: **12 files / 109 tests, all passing** (40s). `bun x tsc --noEmit`: clean.
  - `cargo test --workspace` (unfiltered) and `--exclude koharu-diffusion` both **abort before running any test** — orphan purge bins + sibling's broken example (see Known issues). **`cargo test --workspace --lib` is the working ground-truth command — REAL EXIT 0, all green** (2026-11-27 ~20:10): koharu-storage **9** (new container suite, 2.17s), koharu-app **10**, koharu-ml **43** (15 ignored = checkpoint tests needing downloaded weights), koharu-pipeline **51**, koharu-translator **44**, koharu-scene **33**, koharu-renderer **94** (2 ignored), koharu-config 12, koharu-psd 17, koharu-llama 5, koharu-metrics 7, koharu 10, koharu-rasterizer 6, koharu-canvas 2, koharu-torch 2 (3 ignored), koharu-agent 1, koharu-runtime 1 (4 filtered), koharu-desktop 2 — **349 passed / 0 failed** across 24 lib targets. (koharu-diffusion's LIB compiles clean — only its example is broken.)
  - In-app verification of the container (sixth pass, "debug" project): open auto-converted the legacy folder → `debug.khr` (5.1 MB as left on disk, `Documents\koharu\`) + `debug.khrproj.backup` folder + `debug.khr.lock` sibling; full detection+OCR run produced correct layers with Japanese OCR text; closing and reopening the app restored layers AND OCR text from the single file; the start page lists BOTH the converted `debug.khr` and the still-legacy `pani poni 189.khrproj` folder (artifacts re-confirmed on disk at handoff time).
- Ground truth measured on 2026-11-27 (after the fourth pass):
  - Frontend vitest: **12 files / 109 tests, all passing**; `bun x tsc --noEmit` clean; `bun run lint` 0/0.
  - `cargo test`: koharu-ml **45 lib** (removed modules' tests gone; highres + hayai checkpoint tests pass with `--ignored`), koharu-pipeline **51**, koharu-translator **44** (catalog emptied), koharu-app **10**, koharu-storage **7**, koharu-renderer automatic_size 1.
  - In-app verification on the user's "debug" project (8 fresh pages): full detection+OCR with hayai-ocr — every page produced Text groups with correct Free Text/Dialogue roles and Japanese OCR text; NO crash dialog (the BF16 fix works end-to-end).
  - A saved config naming a removed model id now falls back to the stage default with a tracing warning instead of refusing to start (was a hard deserialize error).
  - Known pre-existing issue (not this round): the ignored `comic_layout_yolo26s` checkpoint test fails against its Python reference — untouched module, needs its own effort if ever wanted.
- Ground truth measured on 2026-11-24 (third pass, still true):
  - `bun x tsc --noEmit`: clean. `bun run lint`: **0 warnings, 0 errors** (4 pre-existing committed lint warnings were fixed in this round).
  - `cargo test -p koharu-app set_typography_coerces`: 1 passed; `cargo test -p koharu-app set_geometries`: 1 passed (new point-text scaling test).
  - `cargo test -p koharu-storage --lib`: 7 passed on 2026-11-24; **superseded by the sixth-pass rewrite (9 tests)**.
  - `cargo test -p koharu-renderer automatic_size`: 1 passed.
  - Debug + release binaries build clean; release exe + NSIS installer built and delivered 2026-11-24 ~20:13 (third pass: upstream model backports) — see "Delivered".
- In-app verification (2026-11-24, via Playwright over CDP on the user's real project "pani poni 188"): scope popover shows "Scope Project" by default; all new shortcut labels render; point text created by single click resizes by handle drag — frame 120×43→438×152 screen px persists across the commit re-render while the Inspector SIZE field keeps showing "Auto" (second-round behavior); override-file round-trip verified live (temp labels applied via script → visible after reload → defaults restored); test layers deleted afterwards (page back to 9 layers).
- Features shipped on top of upstream 0.83.5: updater removal, cleanup-merge brush/eraser, cleanup auto-select, wheel-on-slider brush size, Shift+wheel over brush tools (sibling session), page-reorder arrows, favourite fonts, translation-field auto-focus + center-aligned new text, Q/W visibility toggles, the four bug fixes, the configurable-shortcuts Settings page, and the 2026-11-24 round below.
- The running installed app (`AppData\Local\koharu\koharu.exe`) and `Desktop\koharu_0.83.5_upstream-models_x64\` (exe + NSIS installer + `store` junction) are both on the 2026-11-27 18:09 build (fourth+five passes — NOT the storage container). Older deliveries `koharu_0.83.5_ptext-resize_x64\` (2026-11-24 16:59) and `koharu_0.83.5_qw-shortcuts_x64\` (2026-11-23) are kept but superseded.

## Changed files

All paths relative to repo root. Baseline for "changed" is upstream tag `0.83.5` (pristine copy: `..\..\pristine-0.83.5\koharu-0.83.5\`; note `..\..\koharu-compare\upstream-src` holds ANOTHER 0.83.5 copy and `..\..\koharu-upstream-main\` is upstream **0.92.0** — the reference used for the model backports).

**Single-file `.khr` storage container (2026-11-27, sixth pass):**
- `crates/koharu-storage/src/sqlite.rs` — NEW: `Database` wrapper (Arc<Mutex<Connection>>). Schema: `project` (singleton: version, document), `state` (singleton: revision, payload, blobs JSON), `blobs` (hash PK, bytes BLOB, WITHOUT ROWID) — all STRICT. application_id `0x4B484652` ("KHRF") — deliberately ≠ upstream 0.84+'s "KHRU" so upstream never opens our files; user_version 1. `create`/`open` verify the 16-byte SQLite header magic (`b"SQLite format 3\0"`) → `StorageError::NotAProject` on mismatch. `save_head(document, revision, payload, blobs, writes)` writes everything in ONE transaction (replaces the old A/B slot alternation). `reap(keep)` → (count, bytes); `reap_unreferenced` uses `json_each(?1)` with a JSON array of hashes.
- `crates/koharu-storage/src/blobs.rs` — REWRITTEN around the DB: `BlobStore { database, _lock: File, _temporary, leases }`; leases are `Weak<BTreeSet<BlobId>>` clones handed to live states so GC can never reap blobs a live handle still reads. `scope`/`persist` → `missing_writes`/`verify_references` (SQL `EXISTS` checks); `durable_scope`; `collect` = lease-protected reap (GC is EXPLICIT via `collect_garbage`, never inside the save transaction). `Blobs` handle reads lazily via `spawn_blocking` SELECT. `database()` accessor for session.rs.
- `crates/koharu-storage/src/legacy.rs` — NEW: the old folder format reader kept ONLY for the converter (`StoredState`, Slot A/B, `load()`, `path()`, `read_blob(root, id)`).
- `crates/koharu-storage/src/session.rs` — REWRITTEN: `create_project(file, ...)` locks via sibling `<file>.lock`, creates the DB, writes the first head; `open_project` accepts a dir (→ `convert_folder` → sibling `.khr`) or a `.khr` file (Db::open + head + verify_references); `convert_folder` reads the highest valid legacy slot, writes all referenced blobs into the new container, renames the folder to `<name>.khrproj.backup`, deletes the stale sibling `<name>.khrproj.lock`; `save` is one spawn_blocking transaction; `lock_project_with_retry` (2s/100ms) kept from the third pass.
- `crates/koharu-storage/src/tests.rs` — REWRITTEN: 9 tests including `legacy_folders_convert`, `a_missing_blob_is_a_hard_error`, and `open_retries` with an mpsc handshake (holder signals "locked" before the opener starts retrying). NOTE: corrupting blobs in tests requires `drop((initial, proposed, session));` FIRST — BlobStore handles hold the DB lock.
- `crates/koharu-storage/Cargo.toml` — +rusqlite, +serde_json (workspace); −memmap2.
- Root `Cargo.toml` — +`rusqlite = { version = "0.41.1", features = ["bundled"] }` (upstream's own pin, bundled so no system SQLite needed).
- `crates/koharu-app/src/commands/project.rs` — `list()` lists BOTH `.khr` files and legacy `.khrproj` dirs; `resolve()` now returns `<name>.khr`; `open()` falls back to the legacy folder (which auto-converts via `Session::open`); `delete()` removes file + lock + folder.
- Untracked files that BELONG to this work (include in the commit): `crates/koharu-storage/src/sqlite.rs`, `crates/koharu-ml/src/koharu_layout_highres/`, `crates/koharu-ml/src/image.rs`, `shortcut-labels.json`, `apply-shortcut-labels.mjs`. Exclude: temp scripts/screenshots in the session workspace (`..\..\..\draft-e41ca4e2-6b18-40b5-a9e2-27701e69a9f3\`).

**Model purge + hayai crash fix (2026-11-27, fourth pass):**
- `crates/koharu-ml/src/hayai_ocr/model.rs` — `Model::load` re-applies `crate::backend::set_precision` after the VarStore load (checkpoint weights are f32; on BF16 CUDA the activations run BF16, so a raw load crashed the first linear). This is the fix for the "Koharu has stopped" crash when running Hayai.
- `crates/koharu-ml/src/lib.rs` — removed modules `koharu_layout_rfdetr_seg_2xl`, `manga_ocr`, `baberu_ocr`, `aot_inpainting`, `flux2_klein`, `rorem_mixed` (directories deleted); dropped `pub use koharu_diffusion as diffusion` and `Feature::Diffusion` from `init()`; `crates/koharu-ml/Cargo.toml` drops the koharu-diffusion dep. The koharu-diffusion/-sys crates remain in the workspace (sibling work untouched).
- `crates/koharu-pipeline/src/stages/detection.rs` — RFDetr arm removed; stage-local `Detection`/`Mask` types replace the rfdetr module's (the highres `Layout` is the only detection source); NMS/sort machinery removed (highres output is already ordered/deduped); tests updated.
- `crates/koharu-pipeline/src/stages/ocr.rs` — Manga/Baberu arms removed (Hayai + Paddle remain).
- `crates/koharu-pipeline/src/stages/inpainting.rs` — AOT/FLUX/RORem arms removed (LaMa only); Flux2KleinConfig/RoremMixedConfig deleted.
- `crates/koharu-pipeline/src/config.rs` — enums trimmed; **removed/unknown model ids now fall back to the stage default with a tracing warning** instead of a hard deserialize error (keeps the app starting when a saved config names a removed model).
- `crates/koharu-pipeline/src/bin/run.rs`, `crates/koharu-pipeline/src/{lib,stages/mod}.rs` — choices, re-exports, registry test trimmed.
- `crates/koharu-translator/src/local/catalog.rs` — GGUF catalog emptied (MODELS = &[]; descriptors deleted); resolve/file helpers kept. `crates/koharu-translator/src/model.rs` — `ModelSelection::default()` → provider `openai-compatible`, model None. Vacuous local-vision test removed.
- `crates/koharu-app/src/commands/preferences.rs` — `remember_pipeline_profiles` trimmed to the single detection variant.
- `packages/koharu/components/preferences/models.ts` + `PipelinePreferences.tsx` — options/names/threshold UI trimmed (highres gains the Onomatopoeia threshold field); `packages/bridge/src/protocol.ts` regenerated.
- `packages/koharu/public/locales/*` (×9) — `settings.pipeline.options.onomatopoeiaThreshold` added (translated per language).

**PaddleOCR-VL removal + upstream-fixes curation (2026-11-27, fifth pass):**
- `crates/koharu-ml/src/lib.rs` — paddle_ocr_vl + paddle_ocr_vl_quantized modules removed (directories deleted).
- `crates/koharu-pipeline/src/stages/ocr.rs` — OCR stage is Hayai-only (`Model(Arc<Mutex<HayaiOcr>>)`).
- `crates/koharu-pipeline/src/config.rs` — OcrModel single variant HayaiOcr; default OCR = hayai-ocr; removed `paddleocr-vl-1.6` in a saved config falls back to hayai with a warning (user's existing config tested live).
- `crates/koharu-pipeline/src/bin/run.rs`, `stages/mod.rs` (registry test), frontend `models.ts`/`PipelinePreferences.tsx`, protocol regenerated.
- IMPORTANT PATCH-SCRIPT LESSON (recurring): a bun patch with `.split(from).join(to)` truncated config.rs to 5 lines when a replacement silently mismatched after a prior one — the file was fully rewritten by hand from the known intended structure. Rule: after ANY scripted multi-replacement, run `cargo check` IMMEDIATELY before proceeding, and never chain more replacements without an intermediate check.
- Upstream release notes 0.83.5→0.102.0 curated for applicable fixes; decision list delivered to the user (nothing applied yet) — saved at `..\..\..\draft-e41ca4e2-6b18-40b5-a9e2-27701e69a9f3\upstream-fixes-curation.md` (session workspace).

**Upstream model backports (2026-11-24, third pass):**
- `crates/koharu-ml/src/koharu_layout_highres/` — NEW: `mayocream/koharu-layout-highres` @ `68077eb09401a46e548190ff2786bd405113ea8b` (RF-DETR Seg 2XL at 1920px). Ported from upstream 0.92 with the fork's koharu-torch dialect (operator arithmetic, infallible wrappers, `nn::Init` on vars, `set_precision`). Includes `suppress` (duplicate/nested-text suppression, onomatopoeia merge), `order` (manga reading order: panels top-to-bottom/right-to-left with gutter splitting), `layout` (bubble/panel association by mask containment ≥50%). **Dropped upstream's `measure.rs`+`rooms.rs`** — they need `koharu-leptonica` (C lib) and `kurbo`; typography inference reuses the fork's proven `infer_typography` in the pipeline stage, bubble geometry uses the existing mask-polygon helper.
- `crates/koharu-pipeline/src/stages/detection.rs` — dual-model support: `Network::{Highres, RFDetr}`; highres path converts upstream's `Layout` into the fork's single-group structure (bubbles+panels as page regions, lettering in reading order as text layers under the one managed Text group, `RecognizedFrom`, dialogue links via layout bubble index with mask-containment fallback). Highres skips NMS/sort (layout already orders). Crop-region filter remaps bubble indices. Onomatopoeia stays region-only (no layers), per user choice.
- `crates/koharu-pipeline/src/config.rs` — `DetectionModel::KoharuLayoutHighres` variant (serde `koharu-layout-highres`, thresholds incl. onomatopoeia), `ProcessorConfig.koharu_layout_highres` profile, **default detection = highres** (rfdetr still selectable; user's saved config keeps rfdetr until they switch).
- `crates/koharu-ml/src/hayai_ocr/` — REPLACED with `hayai-ocr-v2.7-supernova` @ `b00317ed69fccee5f787187d913fcf8a96f37f65` (SigLIP2-NaFlex encoder + visual-causal decoder port from upstream 0.92; `config.json`+`model.safetensors`+`tokenizer.json`; batch `inference(&[DynamicImage]) -> Vec<String>`). Old v2 port deleted.
- `crates/koharu-pipeline/src/stages/ocr.rs` — Hayai arm adapted to batch API (`std::slice::from_ref` per crop).
- `crates/koharu-translator/src/local/catalog.rs` — +4 `plamo3-translate-{0.8b,2b,8b,31b}` entries (official `pfnet/*-GGUF` repos, pinned revisions, greedy sampling `temperature: 0` per pfnet's card, `reasoning: false`, no projector); catalog length test 27→31; no-reasoning test extended.
- `Cargo.toml` / `crates/koharu-ml/Cargo.toml` — +`fast_image_resize 6.1.0` (hayai NaFlex resizing); `crates/koharu-ml/src/image.rs` — NEW two-pass resize helper + `symmetric_index` (from upstream).
- `packages/bridge/src/protocol.ts` — regenerated (DetectionModel union + highres config type).
- `packages/koharu/components/preferences/models.ts` — detection options `['koharu-layout-highres', 'koharu-layout-rfdetr-seg-2xl']`, display names, per-model default thresholds.
- CLI `bin/run.rs` — `--detection` choices + default updated.
- In-app verified (2026-11-24 evening, on the 8-page "test" project): full pipeline with highres detection + hayai OCR + gemma translation completed all pages — reading order, dialogue/free-text roles, and single-Text-group structure all correct; then plamo3-translate-2b (1.8GB GGUF) downloaded, **loaded and ran in the pinned llama runtime** (plamo3 arch accepted), completing a second translation pass.

**Auto-display resize + user-editable labels (2026-11-24, second pass):**
- `crates/koharu-app/src/commands/project.rs` — point-text resize now KEEPS the stored `auto_fit` intent (no longer flips it off): the Inspector shows "Auto" exactly like resized paragraph text, while the stored explicit size drives point-text rendering. Test asserts `auto_fit` preserved.
- `shortcut-labels.json` — NEW, repo root: the user's manual override of every Shortcuts-settings label (prefilled with current en-US values). **User edits this file; changing it ships with the next release build automatically.**
- `apply-shortcut-labels.mjs` — NEW, repo root: merges `shortcut-labels.json` into `packages/koharu/public/locales/en-US/translation.json`'s `settings.shortcuts` (en-US only — other languages keep their translations; unknown keys warn and are skipped). Wired into `dev` and `build` scripts.
- `packages/koharu/package.json` — `dev`/`build` now run `bun ../../apply-shortcut-labels.mjs` first, so `cargo tauri build` (via `beforeBuildCommand`) always bakes the override file in.
- `packages/koharu/components/preferences/SettingsPage.tsx` — Tools + Fit rows now read `settings.shortcuts.{select,toolText,draw,eraser,colorPicker,remove,panTool,fitWindow}` instead of `tools.*`/`canvas.fit`, so the override file controls exactly the Shortcuts page and never the toolbar.
- `packages/koharu/public/locales/*/translation.json` (×9) — 8 new keys above (translated per language); all files normalized to CRLF by the merge script.
- In-app verified: resized point text shows "Auto" and keeps its scaled size after commit; override round-trip (temp labels → script → reload → visible → restored) works end-to-end.
**Point-text resize + scope default + shortcut labels (2026-11-24):**
- `crates/koharu-app/src/commands/project.rs` — `set_geometries` now rescales Point-kind text on frame resize: converts the edge-length ratio of the 4-corner geometry (rotation-invariant, so move/rotate never rescales; paragraph text untouched) into an explicit font size (`24px` default, rounded to 0.5, clamped 0.5–300) and flips `auto_fit` off so the Inspector shows the number. Helper `point_text_resize_scale` + consts near the tests; new test `set_geometries_scales_point_text_with_the_frame_but_not_paragraph_text`.
- `packages/koharu/lib/store.ts` — `processingScope` default `'selected-pages'` → `'project'`.
- `packages/koharu/tests/setup.ts` — test fixture scope aligned to `'project'`.
- `packages/koharu/tests/components/editor-components.test.tsx` — three scope tests updated to the new default (incl. rename to "runs the entire project by default…"); 3 unused `shortcuts` mock params → `_shortcuts` (lint).
- `packages/koharu/components/app/TitleBar.tsx` — removed unused `shortcutEnabled` selector (pre-existing lint warning).
- `packages/koharu/public/locales/*/translation.json` (×9) — `settings.shortcuts`: undo/redo/selectAll gain "(+ Z)"/"(+ Shift Z)"/"(+ A)"; deleteLayers → "Delete"; spacePan → "Pan (Space)"; textVisibility/cleanupVisibility → "Text"/"Cleanup"; wheel rows → "(+ Mouse Wheel)". Localized per language (CJK fullwidth parens preserved). `menu.*` untouched.

**Shortcuts settings feature:**
- `crates/koharu-app/src/shortcuts.rs` — NEW: `ShortcutsConfig` (+`KeyBindings`, `EnabledBindings`, `ModifierShortcut`, `ToggleShortcut`, `ShortcutModifier`) persisted as the `[shortcuts]` TOML section via `koharu_config::load("shortcuts")`. Defaults mirror the historical hardcoded bindings.
- `crates/koharu-app/src/lib.rs` — registers the `shortcuts` module, exports `ShortcutsConfig`.
- `crates/koharu-app/Cargo.toml` — adds `koharu-config` dependency.
- `crates/koharu-app/src/commands/preferences.rs` — `Preferences` gains `pub shortcuts: ShortcutsConfig`; `load()`/`save_preferences()` read/write it (4th parameter).
- `packages/bridge/src/protocol.ts` — REGENERATED (never hand-edit): `Preferences.shortcuts`, `ShortcutsConfig`, `ShortcutModifier`, `savePreferences` 4-arg.
- `packages/koharu/lib/store.ts` — `shortcutEnabled: Record<ShortcutAction, boolean>`, `gestures: GestureBindings`, `defaultGestures`/`defaultShortcutEnabled`, `normalizeShortcuts()`, `hydrateShortcuts()` (called from `receivePreferences` + `receiveStartupState` so persisted values apply at startup and after every save), setters `setShortcutEnabled`/`setGesture`.
- `packages/koharu/components/editor/CanvasWorkspace.tsx` — keydown + onWheel branches consult enabled flags and configured modifiers (`modifierHeld()` helper; ctrl also accepts Cmd). Disabled wheel gestures fall through to plain pan.
- `packages/koharu/components/preferences/SettingsPage.tsx` — `shortcuts` draft in the 260ms autosave pipeline; `ShortcutPreferences` rewritten to `value`/`onChange` with four sections (Tools, Visibility, Editing, Canvas navigation): key inputs + Enabled/Disabled dropdowns + modifier dropdowns (via `items` prop so trigger text shows "Ctrl"/"Enabled" capitalization).
- `packages/koharu/lib/backend.ts` — `savePreferences(pipeline, providers, typesetting, shortcuts)` 4-arg.
- `packages/koharu/components/app/TitleBar.tsx` — Edit-menu labels (Undo/Redo/Select-all/Delete) derived from live bindings; hidden when disabled.
- `packages/koharu/public/locales/*/translation.json` (×9) — +15 keys under `settings.shortcuts` (section titles, row labels, `enabled`/`disabled`, `stateLabel`/`modifierLabel` aria-labels).

**Bug fixes (2026-11-23):**
- `packages/koharu/components/editor/Inspector.tsx` — FontSizeField keyed by layer id (stale-draft fix); `apply()` sanitizes typography (sizeless manual intent → auto-fit, weight clamped); `nearestFontWeight` empty-safe; favourite-fonts wiring; translation auto-focus effect.
- `crates/koharu-renderer/src/text_renderer.rs` — `automatic_maximum` frame-based (cap `FIT_CEILING=256`) instead of hardcoded 24; `POINT_DEFAULT_FONT_SIZE=24` keeps point text unchanged; test updated.
- `crates/koharu-app/src/commands/project.rs` — `set_typography` coerces sizeless manual intents to auto-fit and filters weights to 1..=1000 (eliminates "typography intent is invalid"); brush/erase merge into Cleanup layer ("Paint N" path removed); `add_text` stores `alignment: None` (renderer default = center); repaired upstream's broken `Session::memory()` test arity.
- `crates/koharu-storage/src/session.rs` — `lock_project_with_retry` (2s budget / 100ms interval) fixes "project is already open for writing" on quick reopen.
- `crates/koharu-storage/src/tests.rs` — `open_retries_until_a_lingering_lock_is_released` test (builds project dir directly via `format::save` to avoid predecessor-release timing races).
- `crates/koharu-renderer/src/config.rs` — `favourite_fonts` field on `TypesettingConfig`.

**Fork features (2026-11-22/23):**
- `packages/koharu/components/editor/PageRail.tsx` — hover ↑/↓ page-reorder arrows calling `movePage`.
- `packages/koharu/components/controls/FontPicker.tsx` — favourite stars + favourites-first sort.
- `packages/koharu/components/editor/ToolBar.tsx` — wheel over the size slider adjusts brush diameter.
- `packages/koharu/tests/components/font-picker.test.tsx` — NEW: favourites sort + toggle tests.
- Updater removal: root `Cargo.toml`, `crates/koharu/Cargo.toml`, `crates/koharu-app/Cargo.toml`, `crates/koharu-app/src/app.rs`, `crates/koharu/tauri.conf.json`, `crates/koharu/capabilities/default.json`, `packages/koharu/package.json`, `providers.tsx` — tauri-plugin-updater fully removed; `packages/koharu/components/app/Updater.tsx` and `tests/components/updater.test.tsx` DELETED; `updater.*` i18n keys removed.
- `crates/koharu/tauri.windows.conf.json` — Azure `signCommand` removed (required for NSIS bundling without Trusted Signing creds).
- Locale files ×9 — `updater.*` removed; `navigator.moveUp/moveDown`, `fontPicker.addFavourite/removeFavourite`, `settings.shortcuts.*` added.

**From a sibling agent session (2026-11-22, present in tree, NOT verified by this effort — do not revert):**
- `crates/koharu-diffusion/*` (restructured: `options.rs` new; `callbacks/convert/enums/error/ffi/image/system/upscaler.rs` removed), `crates/koharu-diffusion-sys/include/stable-diffusion.h`, `crates/koharu-llama/*`, `crates/koharu-llama-sys/include/*` + `b12565-headers/`, `crates/koharu-ml/src/{flux2_klein,rorem_mixed,lib.rs}`, `crates/koharu-runtime/src/runtime/packages/{llama,diffusion}.rs` — native runtime upgrade (llama/diffusion/SD headers).
- Canvas brush-wheel modifier Alt→Shift swap + its vitest test (later repaired: `act()` wrapper, sign, `mockClear`).

## Decisions & conventions

- **Storage container (sixth pass):** one `.khr` SQLite file per project; application_id "KHRF" ≠ upstream's "KHRU" (upstream must never open our files); SQLite transactions replace slot alternation; blob reads always go through `snapshot.read_blob(BlobId) -> Bytes` (no file paths leak out of the crate); GC is explicit (`collect_garbage`) and lease-protected, never inside the save transaction; legacy `.khrproj` folders auto-convert on open and are retired as `<name>.khrproj.backup`. Scene-agnostic by design — the single-Text-group scene schema is untouched.
- **Architectural roadmap (user-approved verbatim: "storage first, all the tier 1 fixes, react query/base ui, vello")** — Phase 1 `.khr` container ✅; Phase 2 = the 17 Tier-1 cherry-pick fixes from `..\..\..\draft-e41ca4e2-6b18-40b5-a9e2-27701e69a9f3\upstream-fixes-curation.md`; Phase 3 = React Query/Base UI presentation-layer deltas; Phase 4 = native Vello canvas. HARD CONSTRAINTS: no rebasing onto 0.84+; no upstream Block/Balloon/Panel layering; no Story tab. Port upstream fixes into OUR scene, presentation-only.
- **No git existed** (tree came from a tarball); this effort initializes git from the current tree. True pristine baseline = `..\..\pristine-0.83.5\koharu-0.83.5\`.
- **Never hand-edit `packages/bridge/src/protocol.ts`** — regenerate with `cargo run -p koharu-app --bin generate`.
- **Updater stays removed.** The app must never auto-update (it would overwrite the custom build). `tauri.windows.conf.json` must keep the `signCommand` removed or NSIS bundling fails.
- **Shortcuts are persisted** in `[shortcuts]` of `~/.koharu/config.toml` via the `Preferences` flow (4-arg `savePreferences`, 260ms settings autosave). Store hydration happens in `receivePreferences`/`receiveStartupState`; handler changes take effect immediately via `hydrateShortcuts(next)` on UI change.
- **Disabled wheel/key gestures fall through** to default pan/no-op — they never leave dead input.
- **Favourite-font stars live only in the Inspector FontPicker**, deliberately not in Settings→Typesetting pickers (SettingsPage draft-autosave would clobber toggles made elsewhere).
- **New text layers store `alignment: None`** (renderer default = Center horizontal / Start vertical). Point text renders 24px unless sized; framed text auto-fits up to 256px.
- **Brush strokes merge into the page's Cleanup layer**; there is no "Paint N" path. Do not reintroduce per-stroke layers.
- AGENTS.md rules apply (no backward-compat shims; smallest relevant check in debug profile; don't commit credentials/weights).
- **Release protocol (user-mandated 2026-11-24, applies to every release):** debug-verify changes in the running app (Next dev :3000 + debug exe, drive via Playwright over CDP :4000, clean up any layers created in the user's project), then `cargo tauri build --bundles nsis`, then deliver to a new Desktop folder (exe + installer + `store` junction) AND update `AppData\Local\koharu\koharu.exe` in place.
- **Point text sizing semantics:** point text renders at `font_size.unwrap_or(24)`, ignoring the frame; a frame resize converts the ratio into an explicit stored size while KEEPING the `auto_fit` intent — the Inspector keeps showing "Auto" (user request: behave like resized paragraph boxes, no pinned number). "Reset to auto fit" in the Inspector returns it to the 24px default; typing a number in the SIZE field pins it explicitly. Paragraph text always re-fits from its frame.
- **Backported detection (highres) is the DEFAULT**: fresh defaults select koharu-layout-highres; the user's saved config.toml still selects rfdetr until they switch in Settings. Onomatopoeia detections stay region-only (no text layers) per user choice.
- **Highres port deviations from upstream 0.92**: no leptonica glyph masks (raw instance masks feed containment/merge — thresholds calibrated for that), no kurbo balloon outlines/rooms (fork places text from region geometry), typography from the fork's projection-profile infer_typography. The checkpoint test pins THIS fork's BF16 values (upstream's F32 reference reproduced exactly when run F32 — see test comment).
- **plamo3-translate limitation (known)**: the fork's llama binding uses the old llama_chat_apply_template C API, which cannot pass template kwargs — PLaMo's PFML3 template therefore keeps its default target_lang (Japanese), so ja→en requests currently echo Japanese. The models load, generate, and complete the pipeline (plamo3 arch support confirmed); proper direction needs the kwargs-capable binding API (upstream 0.92's approach) or a dedicated translation-kind prompt path. Greedy sampling is correct per pfnet's card.
- **koharu-torch dialect for future upstream ports** (0.92 → this fork): operator arithmetic (a + &b, &a * b) instead of add_tensor/mul_tensor; generated ops are infallible (strip ?); g_add/g_mul/g_sub/g_div take 1 arg (drop upstream's trailing alpha ", 1"); .transpose_int→.transpose, .flatten_using_ints→.flatten, .softmax_int→.softmax, .slice_tensor→.slice, .select_int→.select, .alias()→.shallow_clone(), .contiguous(MemoryFormat)→.contiguous(); nn::VarStore::new(device) 1-arg + crate::backend::set_precision; path.var(name, shape, nn::Init::Const(x)) 3-arg; SDPA needs ::<&Tensor> turbofish; koharu_torch::inference_mode→no_grad; TryFrom is by-reference (Vec::<i64>::try_from(&t)?); new src/image.rs two-pass resize helper (fast_image_resize).
- **Shortcut label overrides:** `shortcut-labels.json` (repo root) is the user's manual control of the Shortcuts settings labels; it is merged into en-US only by `apply-shortcut-labels.mjs`, which runs automatically before frontend `dev`/`build` (hence inside every `cargo tauri build`). Other languages keep translations. Unknown keys warn and are skipped.
- User's standing memory-consent rule: ask before saving memory; a grant covers everything learned in the task.

## Failed approaches

- **Double `try_lock` in `create_project`**: debug instrumentation left TWO consecutive `try_lock()` calls — the first acquired the lock, the second saw `WouldBlock`, so EVERY create failed with "Locked". Remove debug probing before shipping; one acquire per call.
- **Scripted edits corrupting sqlite.rs**: repeated bun/regex replacements left the file "unsupported encoding" — deleted and rewritten fresh with the Write tool. Rule (recurring): after ANY scripted multi-replacement, `cargo check` IMMEDIATELY; never chain replacements without an intermediate check.
- **`open_retries` test race**: holder thread raced `Session::open` for the lock — nondeterministic. Fixed with an mpsc handshake: the holder signals "lock acquired" BEFORE the opener starts retrying.
- **Legacy-converter test lock hold**: corrupting blobs while `BlobStore` handles are alive deadlocks/holds the DB — must `drop((initial, proposed, session));` before reopening/corrupting.
- **Font-size draft resync via `[autoFit, value]` effect**: cannot work — canvas-click selection swaps layers in one batched render, so identical old/new props never fire the effect. Fixed by keying the component by layer id.
- **Chasing an exact reproduction of "typography intent is invalid"**: payload capture over CDP showed every realistic payload valid; the real defect was the latent `size.filter(>0)` producing `auto_fit=false` + `size=None`. Fixed by coercion (Rust) + sanitization (frontend) instead of reproducing.
- **Storage lock-retry test using `Session::create` as the predecessor**: its lock-handle release timing proved nondeterministic (flaky `WouldBlock` up to 2s). Fixed by building the project dir directly with `crate::format::save`.
- **Python regex with `(\s+)` + `\2` backreference** to update vitest call assertions: greedy `\s+` eats the shared indent so the backreference can never match. Use independent groups instead.
- **Playwright `mouse.wheel` with modifiers**: synthetic wheel events do NOT carry keyboard modifier state — must `page.keyboard.down('Alt')` around the wheel.
- **Forcing the canvas pending-edit wedge from CDP**: Tauri IPC isn't fetch-interceptable and the WebCanvas instance isn't on `window`; verify sequential-gesture flows and rely on the `take()` self-heal.
- **`koharu-config` import alias dance** (`use koharu_config as koharu_config_lib`): unnecessary; direct `use koharu_config::Config` works.

## Remaining work

- **FIRST: finish the storage-phase release** — `cargo tauri build --bundles nsis` from repo root, then deliver per protocol (Desktop folder with exe + installer + `store` junction; in-place `AppData\Local\koharu\koharu.exe`). The 19:40 release exe already has the container; the 18:08 installer and both delivered binaries do NOT. (Note: the release build compiled fine — `cargo build` doesn't build test targets or examples, so the orphan bins below don't block it.)
- **First code touch (all pre-recorded, no investigation needed):** (1) DELETE the 7 orphan purge bins in `crates/koharu-ml/src/bin/` (list in Known issues); (2) remove the 3 unused imports in `crates/koharu-storage` + 2 in `stages/inpainting.rs` + workspace dep `memmap2`; (3) remove/allow the 7 dead-code items from the purge (all measured 2026-11-27): `koharu-ml/src/image.rs:40 symmetric_index`, `koharu-translator/src/local/catalog.rs:9 SupportedLanguages::All/Limited`, `koharu-translator/src/model.rs:118 new`, `koharu-pipeline/src/stages/detection.rs:1860/1870/1875/2044` (IoU helpers + one more, NMS leftovers); (4) `cargo test --workspace` (unfiltered) should then be green for everything except the sibling's `koharu-diffusion` example, which stays off-limits.
- **Phase 2 of the roadmap**: apply the 17 Tier-1 cherry-pick fixes from `..\..\..\draft-e41ca4e2-6b18-40b5-a9e2-27701e69a9f3\upstream-fixes-curation.md` (batched, `cargo check` after every batch).
- **Phase 3**: React Query / Base UI presentation deltas (verify what's already present before adding).
- **Phase 4**: Vello canvas design + scaffold.
- Roadmap hard constraints (user-approved): NO rebasing, NO 0.84+ layering, NO Story tab.
- If the sibling runtime upgrade (koharu-llama/diffusion/ml/runtime changes) was ever meant to be finished/verified separately, that belongs to its own effort — this handoff does not cover it.
- Upstream is at 0.102.0 (newest as of 2026-11-27); rebasing these changes onto newer upstream is a future task if wanted (see `CHANGELOG.md` in the tree).

## Known issues / gotchas

- **7 orphan bin files from the model purge break `cargo test -p koharu-ml` (all targets)** (measured 2026-11-27): `crates/koharu-ml/src/bin/{manga_ocr,rorem_mixed,koharu_layout_rfdetr_seg_2xl,flux2_klein,aot_inpainting,baberu_ocr,paddle_ocr_vl}.rs` still import their DELETED modules (E0432) — the purge removed the module dirs but not the CLI bins. `cargo test --workspace --exclude koharu-diffusion` exits 101 with ZERO tests run. DELETE these 7 files first thing next session (completes the purge; they cannot compile under any configuration). **Ground-truth command until then: `cargo test --workspace --lib`** (library targets only — skips bins and examples).
- **`cargo test --workspace` (unfiltered) additionally fails on the sibling crate's broken example** (`koharu-diffusion/examples/text_to_image.rs` — old API). Do NOT fix — sibling work is off-limits. Workspace-level unused-dep warnings: `koharu-diffusion` (sibling's, leave) / `memmap2` (ours, drop line 173 of root Cargo.toml).
- **3 trivial unused-import warnings in the sixth-pass storage code** (fix in next session's first code touch): `sqlite.rs:11` (unused `PathBuf` + `collections::BTreeSet` in the std import), `tests.rs:207` (`use revision::revisioned as _;` redundant — `to_vec` is inherent), `tests.rs:243` (`use fs4::FileExt as _;` redundant — the call is fully qualified). Warnings only; code compiles and passes. Plus purge leftovers in `stages/inpainting.rs:19-20` (unused `Deserialize`/`Serialize` + `specta::Type` imports) and workspace-level unused deps `koharu-diffusion` (sibling's, leave) / `memmap2` (ours, remove line 173).
- **Sibling session shares this tree** (`koharu-src-dl\koharu-0.83.5`): it made the Alt→Shift wheel change and native-runtime upgrades. Re-read files before editing; diff against `..\..\pristine-0.83.5\` only.
- **koharu-canvas `src/web.rs` compiles only under wasm32** — host `cargo build` misses its errors. Check with `cargo build -p koharu-canvas --target wasm32-unknown-unknown` then `bun run --filter @koharu/bridge build`. Borrow rule there: do `take()` mutations before binding `frame` from `browser`.
- **`cargo build` skips `#[cfg(test)]`** — broken test code (missing fields after struct changes, arity) only surfaces under `cargo test`. koharu-app's `Session` is koharu_scene's re-export: `Session::memory()` takes NO args (koharu-storage's own `memory(document, payload)` is a different type).
- **Storage suite includes lock-retry tests** that pay the 2s lock-retry budget on purpose — a ~2-4s suite runtime is expected, not a hang.
- **Running app instances lock `target\*\koharu.exe`** and Tauri's single-instance plugin redirects launches of a second exe to the running instance — Stop-Process koharu first.
- **In-app automation (Playwright over CDP :4000):** the canvas surface is `getByLabel('Koharu canvas')` and needs explicit `.focus()` before keyboard shortcuts (a CDP mouse click alone is unreliable for the Delete key). Header menubar triggers (File/Edit/…) did not open via text-locator clicks. Ctrl+wheel zoom needs `keyboard.down('Control')` around `mouse.wheel` (synthetic wheels carry no modifier state — same as the Playwright note above).
- **Inspector FontSizeField shows the number only when `autoFit` is false** (placeholder "Auto" otherwise) — anything that manually sizes text must flip `auto_fit` too (the resize path does).
- **Locale scripting:** `menu.*` and `inference.*` share key names/values with `settings.shortcuts.*` — scope scripted locale replacements to the settings.shortcuts object or counts won't match (menu.undo/redo/redo collided in this round).
- **Robocopy from Git Bash:** with `MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL="*"` use SINGLE-slash flags (`/E /XD …`); `//E` errors with Invalid Parameter. Exit codes 0–7 are success (1 = copied).
- **`koharu.log` does not capture UI-triggered backend validation errors** — don't rely on it for those; reproduce via CDP instead.
- **Git Bash quirks**: prefix robocopy-style commands with `MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL="*"`; `taskkill //F //IM`; PowerShell `Start-Process` for GUI launches; re-export PATH per command.
- **Updater removed** — if the user clicks anything update-related, nothing happens by design; ships via the NSIS installer in the delivery folder only.
- Debug builds need the CEF remote-debug fix (already in `app.rs` debug block) and the mirrored package store (`%LOCALAPPDATA%\koharu\packages` ← `%LOCALAPPDATA%\koharu\store`) or first launch re-downloads multi-GB runtimes.
- The delivery folder's `store` is a **junction** to `%LOCALAPPDATA%\koharu\store` — `rd` removes only the junction; recursive-delete tools would delete the real packages.

## How to verify

```bash
cd C:\Users\Anri\.zcode\workspace\default\koharu-src-dl\koharu-0.83.5

# frontend tests (ground truth; ~22s)
cd packages/koharu && bun run test          # expect: 12 files / 109 tests passed
bun x tsc --noEmit                          # expect: no output
bun run lint                                # expect: 0 warnings, 0 errors

# rust checks (toolchain: Rust 1.100 + LLVM in LIBCLANG_PATH; from repo root)
cargo build --bin koharu                    # expect: Finished dev profile
cargo test -p koharu-storage --lib                # expect: 9 passed (container suite)
cargo test -p koharu-app set_typography_coerces   # expect: 1 passed
cargo test -p koharu-renderer automatic_size      # expect: 1 passed
cargo test --workspace --lib                       # expect: all crates green (unfiltered runs abort on orphan purge bins — see Known issues)

# .khr container sanity (head of the file is a plain SQLite db with app id "KHRF")
# python -c "print(open(r'<path>\debug.khr','rb').read(16))"  -> b'SQLite format 3\x00'

# full run of the app (dev): needs Next dev on :3000 + debug exe with the CEF fix
# (PATH: .cargo/bin, Git/cmd, LLVM/bin, nodejs, CMake/bin, WinGet Links, bun)
cd packages/koharu && bun run dev           # Next on :3000
# then: target\debug\koharu.exe             # CDP on 127.0.0.1:4000 (debug-only fix in app.rs)

# release + installer (~4 min)
# from repo root: cargo tauri build --bundles nsis
# -> target\release\koharu.exe + target\release\bundle\nsis\koharu_0.83.5_x64-setup.exe
```

"Done" = vitest 109/109 green, the three cargo test commands green, and in the running app: Settings → Shortcuts lists every shortcut (Tools/Visibility/Editing/Canvas navigation sections) with working key inputs, modifier dropdowns and Enabled/Disabled dropdowns; customizations persist across an app restart (check `[shortcuts]` in `~/.koharu/config.toml`).

**Delivered**: `C:\Users\Anri\Desktop\koharu_0.83.5_upstream-models_x64\` (exe + `koharu_0.83.5_x64-setup.exe` + `store` junction) and in-place `C:\Users\Anri\AppData\Local\koharu\koharu.exe` — both at the 2026-11-27 18:09 build (fourth pass: hayai crash fix + model purge; fifth pass: paddle removal). **These do NOT include the storage container** — the storage-phase build was interrupted after the release exe (19:40) but before installer regeneration + delivery; complete it first thing next session (see Remaining work). Earlier deliveries remain but superseded: `koharu_0.83.5_ptext-resize_x64\` (2026-11-24 16:59), `koharu_0.83.5_qw-shortcuts_x64\` (2026-11-23 21:25). The installed store holds only the models the roster keeps (paddle GGUF files still on disk but unused — safe to delete); models re-download on demand.
