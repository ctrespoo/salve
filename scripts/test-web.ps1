#Requires -Version 5.1
# Run after scripts/setup.ps1 -WebOnly and infra/dev/up.ps1 -Mas.
# Tests the Matrix client and real OAuth callback in separate, temporary Edge profiles.
[CmdletBinding()]
param([switch]$WithoutOAuth, [switch]$BuildOnly, [switch]$NoBuild)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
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
    }
    if (!$BuildOnly) {
        $options = @()
        if (!$WithoutOAuth) { $options += '--oauth' }
        node crates/salve-core/tests/web/smoke.mjs $out @options
        if ($LASTEXITCODE) { throw 'Browser integration test failed' }
    }
}
finally { Pop-Location }
