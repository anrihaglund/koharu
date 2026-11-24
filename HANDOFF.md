# Handoff — configurable shortcuts settings, fork feature port, and bug fixes on Koharu 0.83.5

## Current state

- **Everything is done and shipped.** No half-finished work. The user confirmed "Everything works fine so far" after the canvas-wedge fix (2026-11-23 evening), then requested the shortcuts-settings feature, which is also complete and verified.
- Ground truth measured on 2026-11-24:
  - Frontend vitest: **12 files / 109 tests, all passing** (`cd packages/koharu && bun run test`).
  - `cargo test -p koharu-app set_typography_coerces`: 1 passed (compile check for the whole koharu-app test module).
  - `cargo test -p koharu-storage --lib`: 7 passed (~2.03s; the pre-existing `project_lock_lives_as_long_as_blob_scopes` test now pays the 2s lock-retry budget once — expected).
  - `cargo test -p koharu-renderer automatic_size`: 1 passed.
  - Debug binary builds clean (`cargo build --bin koharu`); release exe + NSIS installer last built 2026-11-23 21:25 and delivered (see "Delivered" below).
- Features shipped on top of upstream 0.83.5: updater removal, cleanup-merge brush/eraser, cleanup auto-select, wheel-on-slider brush size, Shift+wheel over brush tools (sibling session), page-reorder arrows, favourite fonts, translation-field auto-focus + center-aligned new text, Q/W visibility toggles, the four bug fixes, and the configurable-shortcuts Settings page.
- The running installed app (`AppData\Local\koharu\koharu.exe`) and `Desktop\koharu_0.83.5_qw-shortcuts_x64\` (exe + NSIS installer) are both on the latest build (2026-11-23 21:25).

## Changed files

All paths relative to repo root. Baseline for "changed" is upstream tag `0.83.5` (pristine copy: `..\..\pristine-0.83.5\koharu-0.83.5\`; note `..\..\koharu-compare\upstream-src` is a DIFFERENT version and must not be used as a diff baseline).

**Shortcuts settings feature (latest task):**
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

- **No git existed** (tree came from a tarball); this effort initializes git from the current tree. True pristine baseline = `..\..\pristine-0.83.5\koharu-0.83.5\`.
- **Never hand-edit `packages/bridge/src/protocol.ts`** — regenerate with `cargo run -p koharu-app --bin generate`.
- **Updater stays removed.** The app must never auto-update (it would overwrite the custom build). `tauri.windows.conf.json` must keep the `signCommand` removed or NSIS bundling fails.
- **Shortcuts are persisted** in `[shortcuts]` of `~/.koharu/config.toml` via the `Preferences` flow (4-arg `savePreferences`, 260ms settings autosave). Store hydration happens in `receivePreferences`/`receiveStartupState`; handler changes take effect immediately via `hydrateShortcuts(next)` on UI change.
- **Disabled wheel/key gestures fall through** to default pan/no-op — they never leave dead input.
- **Favourite-font stars live only in the Inspector FontPicker**, deliberately not in Settings→Typesetting pickers (SettingsPage draft-autosave would clobber toggles made elsewhere).
- **New text layers store `alignment: None`** (renderer default = Center horizontal / Start vertical). Point text renders 24px unless sized; framed text auto-fits up to 256px.
- **Brush strokes merge into the page's Cleanup layer**; there is no "Paint N" path. Do not reintroduce per-stroke layers.
- AGENTS.md rules apply (no backward-compat shims; smallest relevant check in debug profile; don't commit credentials/weights).
- User's standing memory-consent rule: ask before saving memory; a grant covers everything learned in the task.

## Failed approaches

- **Font-size draft resync via `[autoFit, value]` effect**: cannot work — canvas-click selection swaps layers in one batched render, so identical old/new props never fire the effect. Fixed by keying the component by layer id.
- **Chasing an exact reproduction of "typography intent is invalid"**: payload capture over CDP showed every realistic payload valid; the real defect was the latent `size.filter(>0)` producing `auto_fit=false` + `size=None`. Fixed by coercion (Rust) + sanitization (frontend) instead of reproducing.
- **Storage lock-retry test using `Session::create` as the predecessor**: its lock-handle release timing proved nondeterministic (flaky `WouldBlock` up to 2s). Fixed by building the project dir directly with `crate::format::save`.
- **Python regex with `(\s+)` + `\2` backreference** to update vitest call assertions: greedy `\s+` eats the shared indent so the backreference can never match. Use independent groups instead.
- **Playwright `mouse.wheel` with modifiers**: synthetic wheel events do NOT carry keyboard modifier state — must `page.keyboard.down('Alt')` around the wheel.
- **Forcing the canvas pending-edit wedge from CDP**: Tauri IPC isn't fetch-interceptable and the WebCanvas instance isn't on `window`; verify sequential-gesture flows and rely on the `take()` self-heal.
- **`koharu-config` import alias dance** (`use koharu_config as koharu_config_lib`): unnecessary; direct `use koharu_config::Config` works.

## Remaining work

- **None outstanding.** All requested features and fixes are implemented, verified, and delivered.
- If the sibling runtime upgrade (koharu-llama/diffusion/ml/runtime changes) was ever meant to be finished/verified separately, that belongs to its own effort — this handoff does not cover it.
- Upstream is at 0.91.x; rebasing these changes onto newer upstream is a future task if wanted (see `CHANGELOG.md` in the tree).

## Known issues / gotchas

- **Sibling session shares this tree** (`koharu-src-dl\koharu-0.83.5`): it made the Alt→Shift wheel change and native-runtime upgrades. Re-read files before editing; diff against `..\..\pristine-0.83.5\` only.
- **koharu-canvas `src/web.rs` compiles only under wasm32** — host `cargo build` misses its errors. Check with `cargo build -p koharu-canvas --target wasm32-unknown-unknown` then `bun run --filter @koharu/bridge build`. Borrow rule there: do `take()` mutations before binding `frame` from `browser`.
- **`cargo build` skips `#[cfg(test)]`** — broken test code (missing fields after struct changes, arity) only surfaces under `cargo test`. koharu-app's `Session` is koharu_scene's re-export: `Session::memory()` takes NO args (koharu-storage's own `memory(document, payload)` is a different type).
- **Storage suite takes ~2.03s** — `project_lock_lives_as_long_as_blob_scopes` pays the lock-retry budget once. Expected.
- **Running app instances lock `target\*\koharu.exe`** and Tauri's single-instance plugin redirects launches of a second exe to the running instance — Stop-Process koharu first.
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
cargo test -p koharu-app set_typography_coerces   # expect: 1 passed
cargo test -p koharu-storage --lib                # expect: 7 passed (~2s)
cargo test -p koharu-renderer automatic_size      # expect: 1 passed

# full run of the app (dev): needs Next dev on :3000 + debug exe with the CEF fix
# (PATH: .cargo/bin, Git/cmd, LLVM/bin, nodejs, CMake/bin, WinGet Links, bun)
cd packages/koharu && bun run dev           # Next on :3000
# then: target\debug\koharu.exe             # CDP on 127.0.0.1:4000 (debug-only fix in app.rs)

# release + installer (~4 min)
# from repo root: cargo tauri build --bundles nsis
# -> target\release\koharu.exe + target\release\bundle\nsis\koharu_0.83.5_x64-setup.exe
```

"Done" = vitest 109/109 green, the three cargo test commands green, and in the running app: Settings → Shortcuts lists every shortcut (Tools/Visibility/Editing/Canvas navigation sections) with working key inputs, modifier dropdowns and Enabled/Disabled dropdowns; customizations persist across an app restart (check `[shortcuts]` in `~/.koharu/config.toml`).

**Delivered**: `C:\Users\Anri\Desktop\koharu_0.83.5_qw-shortcuts_x64\` (exe + `koharu_0.83.5_x64-setup.exe`) and in-place `C:\Users\Anri\AppData\Local\koharu\koharu.exe` — both at the 2026-11-23 21:25 build including every feature/fix listed above.
