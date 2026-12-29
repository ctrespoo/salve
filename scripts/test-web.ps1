#Requires -Version 5.1
# Run after scripts/setup.ps1 -WebOnly and infra/dev/up.ps1 -Mas.
# Tests the Matrix client and real OAuth callback in separate, temporary Edge profiles.
# For -Profile use infra/dev/social.ps1 instead of the OAuth lab.
# -SwitchProvider builds both clients and manages its own two loopback servers.
[CmdletBinding()]
param(
    [switch]$WithoutOAuth, [switch]$BuildOnly, [switch]$NoBuild,
    [switch]$Profile, [switch]$Desktop, [switch]$SwitchProvider
)
$ErrorActionPreference = 'Stop'
if ($SwitchProvider) {
    $Profile = $true
    $Desktop = $true
    if (!$BuildOnly) {
        $network = [Net.NetworkInformation.IPGlobalProperties]::GetIPGlobalProperties()
        foreach ($endpoint in $network.GetActiveTcpListeners()) {
            if ($endpoint.Port -in 18008, 18018, 18019, 18190 -and
                $endpoint.Address -in [Net.IPAddress]::Loopback, [Net.IPAddress]::Any) {
                throw "Port $($endpoint.Port) is in use. Run -SwitchProvider separately from other labs."
            }
        }
    }
}
if ($Desktop -and !$Profile) { throw 'Use -Desktop with -Profile and a Windows driver build' }
$root = Split-Path -Parent $PSScriptRoot
$lab = Join-Path $root 'infra/dev/social.ps1'
$startedOrigin = $false
$startedLab = $false
Push-Location $root
try {
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    $out = Join-Path $target 'web-test'
    if (!$NoBuild) {
        $lock = Get-Content -Raw -LiteralPath 'Cargo.lock'
        if ($lock -notmatch 'name = "wasm-bindgen"\r?\nversion = "([^"]+)"') { throw 'Missing wasm-bindgen' }
        $exe = if ($env:OS -eq 'Windows_NT') { 'wasm-bindgen.exe' } else { 'wasm-bindgen' }
        $cli = Join-Path $root ".tools/wasm-bindgen-$($Matches[1])/bin/$exe"
        if (!(Test-Path -LiteralPath $cli)) { throw 'Run scripts/setup.ps1 -WebOnly' }
        cargo build -p salve-core --locked --example web_smoke --example call_web --target wasm32-unknown-unknown
        if ($LASTEXITCODE) { throw 'Could not build the browser clients' }
        & $cli --target web --out-dir "$out/pkg" "$target/wasm32-unknown-unknown/debug/examples/web_smoke.wasm"
        if ($LASTEXITCODE) { throw 'Could not build WebAssembly bindings' }
        if ($SwitchProvider) {
            # desktop-driver.mjs runs target/debug/salve.exe even with a separate Web target.
            cargo build --locked -p salve-desktop --features driver --target-dir target
            if ($LASTEXITCODE) { throw 'Could not build the Windows driver. Close target/debug/salve.exe if it is running.' }
        }
    }
    if (!$BuildOnly) {
        $options = @()
        if ($Profile) { $options += '--profile' }
        elseif (!$WithoutOAuth) { $options += '--oauth' }
        if ($Desktop) { $options += '--desktop' }
        if ($SwitchProvider) {
            $options += '--switch-provider'
            & $lab -Origin
            $startedOrigin = $true
            & $lab
            $startedLab = $true
        }
        node crates/salve-core/tests/web/smoke.mjs $out @options
        if ($LASTEXITCODE) { throw 'Browser integration test failed' }
    }
}
finally {
    if ($startedLab) { & $lab -Stop }
    if ($startedOrigin) { & $lab -Origin -Stop }
    Pop-Location
}
