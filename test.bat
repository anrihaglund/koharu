@echo off
setlocal enabledelayedexpansion
rem Keep this file in the repo root. 
rem Checks only: fmt, clippy, tests, and frontend if packages/ differs from upstream. 
rem Every step runs even if an earlier one fails; a summary is printed at the end. 
rem Does not apply patches, commit, or push. 

cd /d "%~dp0"
set "FAILED="

echo.
echo === cargo fmt --check ===
cargo fmt --all -- --check
if errorlevel 1 (
    set "FAILED=!FAILED! fmt"
    echo Formatting differs. Run: cargo fmt --all
)

echo.
echo === cargo clippy ===
rem Match this line to .github/workflows/lint.yml if CI uses different flags.
rem --keep-going reports errors from every crate instead of stopping at the first.
cargo clippy --workspace --locked --keep-going -- -D warnings
if errorlevel 1 set "FAILED=!FAILED! clippy"

echo.
echo === cargo test ===
cargo test --workspace --lib --locked
if errorlevel 1 set "FAILED=!FAILED! test"

echo.
echo === frontend (only if packages/ differs from upstream) ===
git diff --name-only @{upstream} HEAD > "%TEMP%\koharu-changed.txt" 2>nul
if errorlevel 1 (
    echo Could not compare with upstream, running frontend checks anyway.
    goto :frontend
)
findstr /b "packages/" "%TEMP%\koharu-changed.txt" >nul
if errorlevel 1 (
    echo No changes under packages/, skipping.
    goto :summary
)

:frontend
pushd "%~dp0packages\koharu"
call bun run lint
if errorlevel 1 set "FAILED=!FAILED! ui-lint"
call bun x tsc --noEmit
if errorlevel 1 set "FAILED=!FAILED! tsc"
call bun run test
if errorlevel 1 set "FAILED=!FAILED! ui-test"
popd

:summary
echo.
echo ==============================
if defined FAILED (
    echo FAILED steps:!FAILED!
    echo Scroll up for the details. Do not push yet.
    pause
    exit /b 1
)
echo All checks passed. Safe to push.
pause
exit /b 0
