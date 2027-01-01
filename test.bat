@echo off
setlocal enabledelayedexpansion
rem Keep this file in the repo root.
rem
rem Usage: test.bat [quick] [prune] [nopause]
rem   (no argument)  every check, including the slow ones: dependency audits and
rem                  the release build that CI's Build workflow runs (bun run build)
rem   quick          skips the slow ones
rem   prune          if every step passes, deletes from target\ what this run did not
rem                  use (scripts\prune-target.ts). Only the profiles this run built
rem                  are pruned, so "quick prune" leaves target\release alone
rem   nopause        do not wait for a key at the end
rem
rem Every step runs even if an earlier one fails; a summary is printed at the end.
rem This script REWRITES files: cargo fmt, oxfmt (packages\koharu and
rem packages\bridge only; packages\ui keeps the shadcn style, never format it)
rem and the generated packages\bridge\src\protocol.ts. It never commits, pushes
rem or applies patches. Run it with the app closed (a running app locks its
rem executable under target\).
rem
rem Steps that call :run or :cargo are named by their first word; the summary
rem lists the names of the ones that failed. :cargo is for steps that build. Cargo lines match .github/workflows/lint.yml
rem and test.yml (plus --locked, --workspace and --keep-going).

cd /d "%~dp0"
set "FAILED="
set "SKIPPED="
set "PROTOCOL_CHANGED="
set "FULL=1"
set "NOPAUSE="
set "PRUNE="
set "RECORD="
set "PRUNER=%~dp0scripts\prune-target.ts"
for %%A in (%*) do (
    if /i "%%A"=="quick" set "FULL="
    if /i "%%A"=="nopause" set "NOPAUSE=1"
    if /i "%%A"=="prune" set "PRUNE=1"
)
if defined PRUNE (
    bun "%PRUNER%" reset
    set RECORD=bun "%PRUNER%" record
)

rem ---- 1. dependencies and formatting (these rewrite files) -----------------
call :run web-install bun install --frozen-lockfile --ignore-scripts
call :run fmt cargo fmt --all
call :run web-format bun x oxfmt packages/koharu packages/bridge

rem ---- 2. generated bindings ------------------------------------------------
rem protocol.ts is generated from the Tauri commands; never edit it by hand.
set "PROTOCOL=packages\bridge\src\protocol.ts"
copy /y "%PROTOCOL%" "%TEMP%\koharu-protocol-before.ts" >nul
call :cargo generate cargo run --locked -p koharu-app --bin generate
fc /b "%PROTOCOL%" "%TEMP%\koharu-protocol-before.ts" >nul
if errorlevel 1 set "PROTOCOL_CHANGED=1"

rem ---- 3. dependency pins (HANDOFF.md, Dependencies) ------------------------
rem All Tauri crates must come from one alpha set (tauri 3.0.0-alpha.7 and its
rem runtime alpha.6) so they share windows 0.62.2; a half-moved set mixes two
rem versions of the window types and the Windows build fails. The workspace's
rem own code is on a newer windows, which is fine.
cargo tree --locked --target x86_64-pc-windows-msvc -p tauri --depth 1 > "%TEMP%\koharu-tauri-tree.txt" 2>&1
findstr /c:"tauri-runtime v3.0.0-alpha.6" "%TEMP%\koharu-tauri-tree.txt" >nul
if errorlevel 1 (
    set "FAILED=!FAILED! pin-tauri"
    echo.
    echo === pin-tauri: tauri-runtime is not on 3.0.0-alpha.6 in Cargo.lock ===
)
findstr /c:"windows v0.62.2" "%TEMP%\koharu-tauri-tree.txt" >nul
if errorlevel 1 (
    set "FAILED=!FAILED! pin-windows"
    echo.
    echo === pin-windows: tauri no longer resolves to windows 0.62.2 ===
)
rem bindgen must stay on syn 3, or the build breaks in prettyplease.
call :cargo pin-syn cargo check --locked -p bindgen@0.73.2 -p cssparser-macros@0.7.1

rem ---- 4. Rust --------------------------------------------------------------
rem --keep-going reports errors from every crate instead of stopping at the first.
call :cargo clippy cargo clippy --workspace --locked --keep-going -- -D warnings
rem --tests also runs the integration tests that CI runs (the run CLI, the
rem rasterizer and the renderer), which --lib skips.
rem The debug app is built with this same selection (HANDOFF.md, Verification),
rem so "prune" keeps what in-app testing needs.
call :cargo test cargo test --workspace --tests --locked

rem koharu-canvas compiles only for wasm32 (src\web.rs).
rustup target list --installed 2>nul | findstr /c:"wasm32-unknown-unknown" >nul
if errorlevel 1 (
    set "SKIPPED=!SKIPPED! wasm-canvas"
    echo.
    echo === wasm-canvas skipped: run rustup target add wasm32-unknown-unknown ===
) else (
    call :cargo wasm-canvas cargo build --locked -p koharu-canvas --target wasm32-unknown-unknown
)

rem Unused dependencies (the cargo-machete ignore lists are in the manifests).
cargo machete --version >nul 2>&1
if errorlevel 1 (
    set "SKIPPED=!SKIPPED! machete"
    echo.
    echo === machete skipped: run cargo install cargo-machete --locked ===
) else (
    call :run machete cargo machete
)

rem ---- 5. frontend ----------------------------------------------------------
call :run web-lint bun run lint
call :run ui-typecheck bun run --filter @koharu/ui typecheck
call :run bridge-typecheck bun run --filter @koharu/bridge typecheck
pushd "%~dp0packages\koharu"
call :run web-tsc bun x tsc --noEmit
call :run web-test bun run test
popd

rem ---- 6. slow checks (skipped with "quick") --------------------------------
rem bun run build is cargo tauri build --no-bundle: it builds the wasm canvas
rem bridge, the static frontend and the release exe, as the Build workflow does.
rem Its beforeBuildCommand uses "bun run --cwd", not "--filter": see prune-target.ts.
if defined FULL (
    call :run audit-web bun audit --prod
    cargo audit --version >nul 2>&1
    if errorlevel 1 (
        set "SKIPPED=!SKIPPED! audit-cargo"
        echo.
        echo === audit-cargo skipped: run cargo install cargo-audit --locked ===
    ) else (
        call :run audit-cargo cargo audit
    )
    cargo tauri --version >nul 2>&1
    if errorlevel 1 (
        set "SKIPPED=!SKIPPED! build"
        echo.
        echo === build skipped: run cargo install tauri-cli --version =3.0.0-alpha.7 --locked ===
    ) else (
        call :cargo build bun run build
    )
)

rem ---- 7. prune target\ (only with "prune") --------------------------------
rem A failed step may have stopped before using everything, so nothing is removed.
if defined PRUNE (
    if defined FAILED (
        set "SKIPPED=!SKIPPED! prune"
    ) else (
        call :run prune bun "%PRUNER%" prune
    )
)

rem ---- summary --------------------------------------------------------------
echo.
echo ==============================
echo Files changed in the working tree; fmt, oxfmt and generate may have rewritten some:
git status --short
if defined PROTOCOL_CHANGED echo NOTE: protocol.ts was out of date and has been regenerated. Commit it.
if defined SKIPPED echo Skipped:!SKIPPED!
if defined FAILED (
    echo FAILED steps:!FAILED!
    echo Scroll up for the details. Do not push yet.
    if not defined NOPAUSE pause
    exit /b 1
)
echo All checks passed. Safe to push.
if not defined NOPAUSE pause
exit /b 0

rem Like :run, noting what Cargo used when pruning.
:cargo
set "WRAP=!RECORD!"
goto step

rem Runs one step: call :run <name> <command...>
rem <name> is a single word; the command must not contain pipes or redirects.
:run
set "WRAP="
:step
set "LABEL=%~1"
set "CMDLINE=%*"
call set "CMDLINE=%%CMDLINE:*%LABEL% =%%"
echo.
echo === %LABEL%: %CMDLINE% ===
call !WRAP! %CMDLINE%
if errorlevel 1 set "FAILED=!FAILED! %LABEL%"
exit /b 0
