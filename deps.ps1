<#
.SYNOPSIS
    Installs or updates everything needed to build Koharu and run test.bat on
    64-bit Windows 10 (1809 or later) / Windows 11.

.DESCRIPTION
    Run it from any folder:

        powershell -ExecutionPolicy Bypass -File .\deps.ps1

    Safe to run again at any time: a missing tool is installed, an outdated one
    is updated, a current one is left alone. It asks for administrator rights
    itself. A failed step does not stop the rest; a summary is printed at the
    end and the exit code is 1 if anything is missing or failed.

    What it installs, and why:
      winget                       installs most of the rest (bootstrapped if absent)
      VS C++ Build Tools + SDK     the MSVC compiler and linker Rust and CEF use
      Git                          clone the repo; test.bat runs "git status"
      CMake, Ninja                 build CEF's C++ wrapper (cef-dll-sys)
      LLVM                         libclang, for the generated bindings (bindgen)
      Node.js LTS, Bun             the frontend
      Rust (rustup, stable MSVC)   plus rustfmt, clippy and the wasm32 target
      tauri-cli (pinned version)   "bun run build"; test.bat skips the build otherwise
      cargo-machete, cargo-audit   test.bat skips their steps otherwise

    It changes these settings: stable MSVC becomes the default Rust toolchain,
    and tool folders are added to the machine PATH when an installer did not.

    NASM, Perl, Python and the CUDA toolkit are not needed to build.

.PARAMETER NoPause
    Do not wait for Enter at the end.
#>
[CmdletBinding()]
param(
    [switch]$NoPause,
    # Set by the script itself when it restarts elevated.
    [string]$UserSid
)

$ErrorActionPreference = 'Stop'

# Used when there is no Koharu package.json next to this script.
$TauriCliVersion = '3.0.0-alpha.7'

# winget exit codes (winget-cli, doc/windows/package-manager/winget/returnCodes.md)
$WG_NOT_FOUND       = -1978335212   # 0x8A150014 no installed package matches
$WG_NO_UPDATE       = -1978335189   # 0x8A15002B already the latest version
$WG_UNKNOWN_VERSION = -1978335152   # 0x8A150050 installed version unreadable
$WG_PINNED          = -1978335128   # 0x8A150068 the user pinned the package
$WG_OTHER_INSTALLER = -1978335090   # 0x8A15008E update uses another installer type
$WG_REBOOT_FINISH   = -1978334967   # 0x8A150109
$WG_REBOOT_FIRST    = -1978334966   # 0x8A15010A
$WG_REBOOT_STARTED  = -1978334965   # 0x8A15010B
$WG_COMMON = @('--source', 'winget', '--accept-source-agreements')

$script:Failures = @()
$script:RebootNeeded = $false

function Stop-Script([int]$Code) {
    if (-not $NoPause) { Read-Host "`nPress Enter to close" | Out-Null }
    exit $Code
}

# ---- checks and elevation ---------------------------------------------------

$arch = (Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Environment').PROCESSOR_ARCHITECTURE
if ($arch -ne 'AMD64') {
    Write-Host "Koharu builds for x64 Windows only; this machine is $arch." -ForegroundColor Red
    Stop-Script 1
}
if (-not [Environment]::Is64BitProcess) {
    Write-Host 'Run this from 64-bit PowerShell, not "Windows PowerShell (x86)".' -ForegroundColor Red
    Stop-Script 1
}
if ([Environment]::OSVersion.Version.Build -lt 17763) {
    Write-Host 'Windows 10 version 1809 (build 17763) or later is required.' -ForegroundColor Red
    Stop-Script 1
}

$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$isAdmin = ([Security.Principal.WindowsPrincipal]$identity).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)

if (-not $isAdmin) {
    Write-Host 'Asking for administrator rights...'
    $arguments = "-NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`" -UserSid $($identity.User.Value)"
    if ($NoPause) { $arguments += ' -NoPause' }
    try {
        $child = Start-Process (Get-Process -Id $PID).Path -ArgumentList $arguments -Verb RunAs -Wait -PassThru
    } catch {
        Write-Host "Could not elevate: $($_.Exception.Message)" -ForegroundColor Red
        Stop-Script 1
    }
    exit $child.ExitCode
}

# Rust, Bun and the cargo tools are per-user. Elevating with another account's
# password would install them into that account's profile.
if ($UserSid -and $UserSid -ne $identity.User.Value) {
    Write-Host "Elevation switched to another account ($($identity.Name)). Make your own account an administrator, then run this again." -ForegroundColor Red
    Stop-Script 1
}

# Windows PowerShell 5.1 may default to protocols the PowerShell Gallery refuses.
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

# ---- helpers ----------------------------------------------------------------

function Test-Command([string]$Name) {
    [bool](Get-Command $Name -CommandType Application -ErrorAction SilentlyContinue)
}

# Picks up PATH changes made by installers, without a new terminal.
function Update-SessionPath {
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
    $parts = @(
        $env:Path
        [Environment]::GetEnvironmentVariable('Path', 'Machine')
        [Environment]::GetEnvironmentVariable('Path', 'User')
        "$cargoHome\bin"
        "$env:USERPROFILE\.bun\bin"
        "$env:LOCALAPPDATA\Microsoft\WinGet\Links"
        "$env:ProgramFiles\WinGet\Links"
        "$env:LOCALAPPDATA\Microsoft\WindowsApps"
    ) -join ';'
    $env:Path = (($parts -split ';') | Where-Object { $_ } | Select-Object -Unique) -join ';'
}

# Appends to the machine PATH, keeping entries such as %SystemRoot% unexpanded.
function Add-MachinePath([string]$Directory) {
    $key = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey(
        'SYSTEM\CurrentControlSet\Control\Session Manager\Environment', $true)
    try {
        $current = [string]$key.GetValue('Path', '', 'DoNotExpandEnvironmentNames')
        $entries = $current -split ';' | ForEach-Object { [Environment]::ExpandEnvironmentVariables($_).TrimEnd('\') }
        if ($entries -notcontains $Directory.TrimEnd('\')) {
            $key.SetValue('Path', ($current.TrimEnd(';') + ';' + $Directory), 'ExpandString')
            # Deleting an unused variable tells running programs the environment changed.
            [Environment]::SetEnvironmentVariable('KOHARU_DEPS_REFRESH', $null, 'User')
            Write-Host "Added to PATH: $Directory"
        }
    } finally {
        $key.Close()
    }
    Update-SessionPath
}

function Invoke-Step([string]$Name, [scriptblock]$Body) {
    Write-Host "`n=== $Name ===" -ForegroundColor Cyan
    try {
        & $Body
    } catch {
        Write-Host "FAILED: $($_.Exception.Message)" -ForegroundColor Red
        $script:Failures += $Name
    }
    Update-SessionPath
}

function Assert-ExitCode([string]$What) {
    if ($LASTEXITCODE -ne 0) { throw "$What failed (exit code $LASTEXITCODE)." }
}

function Resolve-WingetResult([string]$Id) {
    $code = $LASTEXITCODE
    if ($code -eq 0) { return }
    if ($code -eq $WG_NO_UPDATE) { Write-Host "$Id is up to date."; return }
    if ($code -eq $WG_REBOOT_FINISH -or $code -eq $WG_REBOOT_STARTED) { $script:RebootNeeded = $true; return }
    if ($code -eq $WG_REBOOT_FIRST) { $script:RebootNeeded = $true; throw "Restart Windows, then run this again ($Id)." }
    if ($code -eq $WG_PINNED -or $code -eq $WG_UNKNOWN_VERSION -or $code -eq $WG_OTHER_INSTALLER) {
        Write-Host "winget cannot update $Id in place; keeping the installed version." -ForegroundColor Yellow
        return
    }
    throw ('winget failed for {0} (exit code 0x{1:X8}).' -f $Id, $code)
}

<#
  Updates the first of $Ids that winget knows as installed. If none is, keeps a
  usable copy installed some other way ($IsUsable), else installs $Ids[0].
#>
function Install-Tool {
    param(
        [string[]]$Ids,
        [scriptblock]$IsUsable,
        [string]$PathDirectory,
        [scriptblock]$UpdateOther
    )
    $installed = $null
    foreach ($id in $Ids) {
        winget list --id $id -e @WG_COMMON | Out-Null
        if ($LASTEXITCODE -eq 0) { $installed = $id; break }
        if ($LASTEXITCODE -ne $WG_NOT_FOUND) { Resolve-WingetResult $id }
    }

    if ($installed) {
        Write-Host "$installed is installed; checking for an update..."
        winget upgrade --id $installed -e --silent --accept-package-agreements @WG_COMMON
        Resolve-WingetResult $installed
    } elseif (& $IsUsable) {
        Write-Host 'Found a copy that winget does not manage.'
        if ($UpdateOther) { & $UpdateOther } else { Write-Host 'Leaving it as it is.' }
    } else {
        Write-Host "Installing $($Ids[0])..."
        winget install --id $Ids[0] -e --silent --accept-package-agreements @WG_COMMON
        Resolve-WingetResult $Ids[0]
    }

    Update-SessionPath
    if (-not (& $IsUsable) -and $PathDirectory -and (Test-Path $PathDirectory)) {
        Add-MachinePath $PathDirectory
    }
    if (-not (& $IsUsable)) {
        # Installed through winget but too old or broken, with nothing newer offered.
        throw "$($Ids[0]) is still not usable. Check for an older copy earlier on PATH, or restart and run this again."
    }
}

function Test-MinVersion([string]$Command, [version]$Minimum) {
    if (-not (Test-Command $Command)) { return $false }
    $text = (& $Command --version | Select-Object -First 1)
    ($text -match '(\d+\.\d+\.\d+)') -and ([version]$Matches[1] -ge $Minimum)
}

# The range jsdom and vitest accept.
function Test-Node {
    if (-not (Test-Command node)) { return $false }
    if ((node --version) -notmatch '(\d+\.\d+\.\d+)') { return $false }
    $v = [version]$Matches[1]
    ($v.Major -eq 22 -and $v -ge [version]'22.22.2') -or
    ($v.Major -eq 24 -and $v -ge [version]'24.15.0') -or
    ($v.Major -ge 26)
}

# Newest Visual Studio 2022 or later (any edition, or Build Tools).
function Get-VisualStudio([switch]$WithCompiler) {
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    if (-not (Test-Path $vswhere)) { return $null }
    $query = @('-latest', '-products', '*', '-version', '[17.0,)', '-format', 'json', '-utf8')
    if ($WithCompiler) { $query += @('-requires', 'Microsoft.VisualStudio.Component.VC.Tools.x86.x64') }
    $found = & $vswhere @query | Out-String | ConvertFrom-Json
    $found | Select-Object -First 1
}

function Test-WindowsSdk {
    Test-Path "${env:ProgramFiles(x86)}\Windows Kits\10\Lib\10.*\um\x64\kernel32.lib"
}

function Invoke-VisualStudioInstaller([string]$Arguments) {
    $setup = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\setup.exe"
    Write-Host 'Running the Visual Studio Installer. This can take a long time with no output...'
    $process = Start-Process $setup -ArgumentList "$Arguments --quiet --norestart" -Wait -PassThru
    if ($process.ExitCode -eq 3010 -or $process.ExitCode -eq 1641) { $script:RebootNeeded = $true }
    elseif ($process.ExitCode -ne 0) {
        throw "The Visual Studio Installer exited with code $($process.ExitCode). Close Visual Studio and run this again."
    }
}

# ---- 0. disk space and winget -----------------------------------------------

Update-SessionPath

$drives = @($env:SystemDrive, (Split-Path $PSScriptRoot -Qualifier -ErrorAction SilentlyContinue)) |
    Where-Object { $_ } | Select-Object -Unique
foreach ($drive in $drives) {
    $disk = Get-CimInstance Win32_LogicalDisk -Filter "DeviceID='$drive'" -ErrorAction SilentlyContinue
    if ($disk -and $disk.FreeSpace -lt 40GB) {
        Write-Host ("WARNING: {0} has {1:N0} GB free. The tools and a full build need roughly 40 GB." -f $drive, ($disk.FreeSpace / 1GB)) -ForegroundColor Yellow
    }
}

Write-Host "`n=== winget ===" -ForegroundColor Cyan
if (-not (Test-Command winget)) {
    # On a new account Windows may not have registered it yet.
    try {
        Add-AppxPackage -RegisterByFamilyName -MainPackage Microsoft.DesktopAppInstaller_8wekyb3d8bbwe
        Start-Sleep -Seconds 5
    } catch {
        Write-Host 'winget is not on this system yet.'
    }
    Update-SessionPath
}
if (-not (Test-Command winget)) {
    Write-Host 'Installing winget from the PowerShell Gallery...'
    try {
        $ProgressPreference = 'SilentlyContinue'
        Install-PackageProvider -Name NuGet -MinimumVersion 2.8.5.201 -Force | Out-Null
        Install-Module -Name Microsoft.WinGet.Client -Repository PSGallery -Force -AllowClobber | Out-Null
        Repair-WinGetPackageManager -AllUsers -Latest -Force
    } catch {
        Write-Host "Failed: $($_.Exception.Message)" -ForegroundColor Red
    }
    $ProgressPreference = 'Continue'
    Update-SessionPath
}
if (-not (Test-Command winget)) {
    Write-Host 'winget could not be installed. Install "App Installer" from the Microsoft Store (https://aka.ms/getwinget), then run this again.' -ForegroundColor Red
    Stop-Script 1
}

winget source update --name winget
if ($LASTEXITCODE -ne 0) { Write-Host 'Could not refresh the winget source; continuing with the cached one.' -ForegroundColor Yellow }
winget upgrade --id Microsoft.AppInstaller -e --silent --accept-package-agreements @WG_COMMON
if ($LASTEXITCODE -ne 0) { Write-Host 'winget itself was not updated (usually: already current).' }
Update-SessionPath

# ---- 1. C++ compiler (first: rustup and the cargo tools need it) ------------

Invoke-Step 'Visual Studio C++ Build Tools' {
    $ready = Get-VisualStudio -WithCompiler
    if ($ready -and (Test-WindowsSdk)) {
        Write-Host "Found $($ready.displayName); checking for an update..."
        Invoke-VisualStudioInstaller "update --installPath `"$($ready.installationPath)`""
    } else {
        $existing = if ($ready) { $ready } else { Get-VisualStudio }
        if ($existing) {
            $workload = if ($existing.productId -like '*BuildTools') { 'VCTools' } else { 'NativeDesktop' }
            Write-Host "Adding the C++ workload to $($existing.displayName)..."
            Invoke-VisualStudioInstaller "modify --installPath `"$($existing.installationPath)`" --add Microsoft.VisualStudio.Workload.$workload --includeRecommended"
        } else {
            # --force: winget may list the installer shell as present with no compiler.
            # --wait: without it the bootstrapper returns before the install is done.
            winget install --id Microsoft.VisualStudio.BuildTools -e --force --accept-package-agreements @WG_COMMON --override '--wait --quiet --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended'
            if ($LASTEXITCODE -eq 3010) { $script:RebootNeeded = $true }
            else { Resolve-WingetResult 'Microsoft.VisualStudio.BuildTools' }
        }
    }
    if (-not (Get-VisualStudio -WithCompiler) -or -not (Test-WindowsSdk)) {
        throw 'The MSVC compiler or Windows SDK is still missing. Restart Windows and run this again.'
    }
}

# ---- 2. tools ---------------------------------------------------------------

Invoke-Step 'Git' {
    Install-Tool -Ids 'Git.Git' -IsUsable { Test-Command git } -PathDirectory "$env:ProgramFiles\Git\cmd"
}
Invoke-Step 'CMake' {
    Install-Tool -Ids 'Kitware.CMake' -IsUsable { Test-MinVersion cmake '3.21.0' } -PathDirectory "$env:ProgramFiles\CMake\bin"
}
Invoke-Step 'Ninja' {
    Install-Tool -Ids 'Ninja-build.Ninja' -IsUsable { Test-Command ninja }
}
Invoke-Step 'LLVM (libclang)' {
    Install-Tool -Ids 'LLVM.LLVM' -PathDirectory "$env:ProgramFiles\LLVM\bin" -IsUsable {
        ($env:LIBCLANG_PATH -and (Test-Path $env:LIBCLANG_PATH)) -or
        (Test-Path "$env:ProgramFiles\LLVM\bin\libclang.dll")
    }
    # The LLVM installer does not add itself to PATH.
    if (Test-Path "$env:ProgramFiles\LLVM\bin") { Add-MachinePath "$env:ProgramFiles\LLVM\bin" }
}
Invoke-Step 'Node.js' {
    Install-Tool -Ids 'OpenJS.NodeJS.LTS', 'OpenJS.NodeJS' -IsUsable { Test-Node } -PathDirectory "$env:ProgramFiles\nodejs"
}
Invoke-Step 'Bun' {
    Install-Tool -Ids 'Oven-sh.Bun' -IsUsable { Test-Command bun } -UpdateOther {
        bun upgrade
        Assert-ExitCode 'bun upgrade'
    }
}

# ---- 3. Rust ----------------------------------------------------------------

Invoke-Step 'Rust' {
    # rustup updates itself; winget's record of its version goes stale.
    if (Test-Command rustup) {
        rustup self update
        if ($LASTEXITCODE -ne 0) { Write-Host 'rustup could not update itself; continuing.' -ForegroundColor Yellow }
    } else {
        winget install --id Rustlang.Rustup -e --silent --accept-package-agreements @WG_COMMON
        Resolve-WingetResult 'Rustlang.Rustup'
        Update-SessionPath
        if (-not (Test-Command rustup)) { throw 'rustup is not on PATH. Restart Windows and run this again.' }
    }
    $toolchain = 'stable-x86_64-pc-windows-msvc'
    rustup toolchain install $toolchain --profile default   # installs or updates
    Assert-ExitCode 'rustup toolchain install'
    rustup default $toolchain
    Assert-ExitCode 'rustup default'
    rustup component add rustfmt clippy --toolchain $toolchain
    Assert-ExitCode 'rustup component add'
    rustup target add wasm32-unknown-unknown --toolchain $toolchain
    Assert-ExitCode 'rustup target add'
}

# ---- 4. cargo tools (compiled from source; cargo skips current ones) --------

$packageJson = Join-Path $PSScriptRoot 'package.json'
if ((Test-Path $packageJson) -and ((Get-Content $packageJson -Raw) -match 'tauri-cli --version =([0-9A-Za-z.\-]+)')) {
    $TauriCliVersion = $Matches[1]
}

Invoke-Step "tauri-cli $TauriCliVersion" {
    cargo install tauri-cli --version "=$TauriCliVersion" --locked
    Assert-ExitCode 'cargo install tauri-cli'
}
Invoke-Step 'cargo-machete' {
    cargo install cargo-machete --locked
    Assert-ExitCode 'cargo install cargo-machete'
}
Invoke-Step 'cargo-audit' {
    cargo install cargo-audit --locked
    Assert-ExitCode 'cargo install cargo-audit'
}

# ---- summary ----------------------------------------------------------------

Write-Host "`n=== Installed versions ===" -ForegroundColor Cyan
$checks = @(
    'git --version', 'cmake --version', 'ninja --version', 'node --version', 'bun --version',
    'rustc --version', 'cargo --version', 'cargo tauri --version', 'cargo machete --version',
    'cargo audit --version'
)
foreach ($check in $checks) {
    $command, $rest = $check -split ' '
    $arguments = @($rest)   # a lone string would be splatted letter by letter
    $line = $null
    if (Test-Command $command) {
        $output = & $command @arguments
        if ($LASTEXITCODE -eq 0) { $line = $output | Select-Object -First 1 }
    }
    if ($line) {
        Write-Host ('  {0,-24} {1}' -f $check, $line)
    } else {
        Write-Host ('  {0,-24} MISSING' -f $check) -ForegroundColor Red
        $script:Failures += $check
    }
}

if ($script:RebootNeeded) {
    Write-Host "`nRestart Windows before building." -ForegroundColor Yellow
}
if ($script:Failures.Count -gt 0) {
    Write-Host "`nFAILED: $($script:Failures -join ', ')" -ForegroundColor Red
    Write-Host 'Scroll up for the details, fix them and run this script again.'
    Stop-Script 1
}
Write-Host "`nAll dependencies are installed. Open a NEW terminal, then run test.bat." -ForegroundColor Green
Stop-Script 0
