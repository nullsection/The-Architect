<#
.SYNOPSIS
Checks this PC, then builds The Architect from source.

.DESCRIPTION
Without options it installs nothing: it lists what is missing and stops.
Exit code 0 means everything asked for worked.

.PARAMETER Install
Also installs what is missing. Rust goes into .toolchain in this folder and
changes nothing else. Microsoft's C++ build tools are several GB, and Windows
asks for administrator rights. This accepts their licences, so ask first.

.PARAMETER Test
Also runs the tests that need no agent, microphone or network.

.PARAMETER Mcp
Also adds the display tools to the user's own Claude Code and Codex settings.

.PARAMETER CheckOnly
Stops after the checks.

.EXAMPLE
powershell -ExecutionPolicy Bypass -File tools\setup.ps1 -Install -Test
#>
param([switch]$Install, [switch]$Test, [switch]$Mcp, [switch]$CheckOnly)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$release = Join-Path $root 'target\release'
$leastRust = [version]'1.96'

function Say($mark, $text) { Write-Host ('[{0}] {1}' -f $mark, $text) }

function Find-App($name) {
    # Not a .ps1 wrapper, which would swallow the "--" in our arguments.
    Get-Command "$name.exe", "$name.cmd" -CommandType Application -ErrorAction SilentlyContinue |
        Select-Object -First 1 -ExpandProperty Source
}

function Test-BuildTools {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (-not (Test-Path $vswhere)) { return $false }
    $found = & $vswhere -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    $sdk = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\Lib\*\um\x64\kernel32.lib'
    return [bool]$found -and (Test-Path $sdk)
}

function Get-RustVersion {
    $own = Test-Path (Join-Path $root '.toolchain\cargo\bin\cargo.exe')
    if (-not $own -and -not (Get-Command cargo.exe -ErrorAction SilentlyContinue)) { return $null }
    $line = & (Join-Path $root 'cargo.cmd') --version
    if ("$line" -match '(\d+\.\d+\.\d+)') { return [version]$Matches[1] }
}

function Install-Rust {
    $tools = Join-Path $root '.toolchain'
    New-Item -ItemType Directory -Force $tools | Out-Null
    $setup = Join-Path $tools 'rustup-init.exe'
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    $url = 'https://static.rust-lang.org/rustup/dist/x86_64-pc-windows-msvc/rustup-init.exe'
    (New-Object Net.WebClient).DownloadFile($url, $setup)
    $before = $env:RUSTUP_HOME, $env:CARGO_HOME
    $env:RUSTUP_HOME = Join-Path $tools 'rustup'
    $env:CARGO_HOME = Join-Path $tools 'cargo'
    try {
        & $setup -y --no-modify-path --profile minimal --default-toolchain stable-x86_64-pc-windows-msvc --component clippy --component rustfmt
        if ($LASTEXITCODE) { throw 'Installing Rust failed.' }
    } finally {
        $env:RUSTUP_HOME, $env:CARGO_HOME = $before
        Remove-Item $setup -ErrorAction SilentlyContinue
    }
}

# A running Architect, or a Claude session with the hook in it, locks these.
# Windows still lets them be renamed, so nobody's session has to be closed.
function Move-LockedFiles {
    foreach ($folder in $release, "$release\build", "$release\deps") {
        if (-not (Test-Path $folder)) { continue }
        Get-ChildItem $folder -Filter '*.old-*' -File | Remove-Item -Force -ErrorAction SilentlyContinue
        foreach ($name in 'architect.exe', 'architect_voice_hook.dll', 'architect_call_hook.dll') {
            $file = Join-Path $folder $name
            if (-not (Test-Path $file)) { continue }
            try { [IO.File]::Open($file, 'Open', 'ReadWrite', 'None').Close() }
            catch { Rename-Item $file ('{0}.old-{1}' -f $name, (Get-Date).Ticks) }
        }
    }
}

function Add-Mcp($name) {
    $app = Find-App $name
    if (-not $app) { return }
    $ErrorActionPreference = 'Continue'
    & $app mcp get architect *> $null
    if ($LASTEXITCODE -eq 0) { Say 'ok' "$name already has the display tools"; return }
    $scope = if ($name -eq 'claude') { '--scope', 'user' } else { @() }
    & $app mcp add @scope architect -- "$release\architect.exe" --mcp
    if ($LASTEXITCODE) { throw "Adding the display tools to $name failed." }
    Say 'ok' "added the display tools to $name"
}

# --- Checks ---
$missing = @()
if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64' -or [Environment]::OSVersion.Version.Build -lt 17763) {
    Say '!!' 'The Architect needs Windows 10 (1809) or later on an x64 PC'
    exit 1
}
if (-not (Test-BuildTools) -and $Install -and -not $CheckOnly) {
    if (-not (Get-Command winget -ErrorAction SilentlyContinue)) {
        throw 'winget is missing. Install the "Desktop development with C++" build tools from https://visualstudio.microsoft.com/visual-cpp-build-tools/'
    }
    Say '..' 'installing the C++ build tools; Windows will ask for permission'
    winget install --id Microsoft.VisualStudio.2022.BuildTools --exact --source winget --accept-source-agreements --accept-package-agreements --override '--wait --passive --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended'
}
if (Test-BuildTools) { Say 'ok' 'C++ build tools and Windows SDK' }
else { $missing += 'build tools'; Say '!!' 'C++ build tools with a Windows SDK are missing' }

$rust = Get-RustVersion
if ((-not $rust -or $rust -lt $leastRust) -and $Install -and -not $CheckOnly) {
    Say '..' 'installing Rust into .toolchain'
    Install-Rust
    $rust = Get-RustVersion
}
if ($rust -and $rust -ge $leastRust) { Say 'ok' "Rust $rust" }
else { $missing += 'Rust'; Say '!!' "Rust $leastRust or later is missing (found: $(if ($rust) { $rust } else { 'none' }))" }

# Needed to use The Architect, not to build it. It starts the .exe itself.
$usual = @{ claude = "$HOME\.local\bin\claude.exe"; codex = "$env:LOCALAPPDATA\Programs\OpenAI\Codex\bin\codex.exe" }
$agents = 'claude', 'codex' | Where-Object {
    (Test-Path $usual[$_]) -or (Get-Command "$_.exe" -CommandType Application -ErrorAction SilentlyContinue)
}
if ($agents) { Say 'ok' "agents: $($agents -join ', ')" }
else { Say '--' 'neither claude.exe nor codex.exe was found; install and sign in to at least one' }
$client = '{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
$webview = "HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\$client", "HKCU:\SOFTWARE\Microsoft\EdgeUpdate\Clients\$client"
if (Test-Path $webview) { Say 'ok' 'WebView2, for web pages in the display' }
else { Say '--' 'WebView2 was not found; only web pages in the display need it' }

if ($missing) {
    Say '!!' "missing: $($missing -join ', '). Run again with -Install, or see INSTALL.md"
    exit 1
}
if ($CheckOnly) { exit 0 }

# --- Build ---
Push-Location $root
try {
    Move-LockedFiles
    & .\cargo.cmd build --release --workspace --locked
    if ($LASTEXITCODE) { throw 'The build failed.' }
    foreach ($name in 'architect.exe', 'architect_voice_hook.dll', 'architect_call_hook.dll') {
        if (-not (Test-Path "$release\$name")) { throw "The build did not make $name." }
    }
    Say 'ok' "built $release\architect.exe"
    if ($Test) {
        & .\cargo.cmd test --release --workspace --locked
        if ($LASTEXITCODE) { throw 'The tests failed.' }
        Say 'ok' 'tests passed'
    }
    if ($Mcp) { 'claude', 'codex' | ForEach-Object { Add-Mcp $_ } }
} finally { Pop-Location }
Say 'ok' 'done'
exit 0
