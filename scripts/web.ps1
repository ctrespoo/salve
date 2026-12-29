#Requires -Version 5.1
# Bundle the landing page and Matrix client. No server or deployment credentials are needed.
[CmdletBinding()]
param(
    [switch]$Pages,
    # Skip link-time optimization. For checks only, never for a published client.
    [switch]$Quick
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
$oldStrip = $env:CARGO_PROFILE_RELEASE_STRIP
try {
    & "$PSScriptRoot/setup.ps1" -WebOnly
    $env:CARGO_PROFILE_RELEASE_STRIP = 'false'
    $features = @()
    if ($Pages) { $features = @('--features', 'pages') }
    $config = @()
    if ($Quick) { $config = @('--config', '.github/web-quick.toml') }
    cargo @config build --locked --release -p salve-web --target wasm32-unknown-unknown @features
    if ($LASTEXITCODE) { throw 'Web build failed' }

    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    $wasm = Join-Path $target 'wasm32-unknown-unknown/release/salve_web.wasm'
    $hash = (Get-FileHash -LiteralPath $wasm -Algorithm SHA256).Hash.Substring(0,16).ToLowerInvariant()
    $lock = Get-Content -Raw -LiteralPath 'Cargo.lock'
    if ($lock -notmatch 'name = "wasm-bindgen"\r?\nversion = "([^"]+)"') { throw 'Missing wasm-bindgen version' }
    $bindgen = Join-Path $root ".tools/wasm-bindgen-$($Matches[1])/bin/wasm-bindgen"
    if ($env:OS -eq 'Windows_NT') { $bindgen += '.exe' }

    $dist = Join-Path $root 'dist'
    $out = Join-Path $dist 'pages'
    $app = Join-Path $out 'web'
    foreach ($path in @($dist, $out)) {
        if ((Test-Path -LiteralPath $path) -and ((Get-Item -LiteralPath $path).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Refusing to build through a link at $path"
        }
    }
    if (Test-Path -LiteralPath $out) {
        if ((Resolve-Path -LiteralPath $out).Path -ne $out -or !(Test-Path -LiteralPath "$out/.salve-build")) {
            throw "Refusing to clean an unknown directory at $out"
        }
        Remove-Item -LiteralPath $out -Recurse -Force
    }
    New-Item -ItemType Directory -Path $app -Force | Out-Null
    New-Item -ItemType File -Path "$out/.salve-build" | Out-Null
    Copy-Item -Path 'apps/web/static/*' -Destination $app -Recurse
    Copy-Item -LiteralPath 'crates/salve-calls/js/dist/e2ee-worker.mjs' -Destination "$app/salve-e2ee-worker.mjs"
    & $bindgen --target web --no-typescript --remove-name-section --remove-producers-section --out-dir "$app/pkg/$hash" $wasm
    if ($LASTEXITCODE) { throw 'wasm-bindgen failed' }

    $html = [IO.File]::ReadAllText("$app/index.html").Replace('./pkg/salve_web.js', "./pkg/$hash/salve_web.js")
    # Static hosts vary in whether they compress large WebAssembly responses.
    # Keep a plain module for older browsers and a streaming gzip variant.
    $module = Get-Item -LiteralPath "$app/pkg/$hash/salve_web_bg.wasm"
    $inputFile = $module.OpenRead()
    try {
        $packed = [IO.File]::Create($module.FullName + '.gz')
        try {
            $gzip = [IO.Compression.GZipStream]::new($packed, [IO.Compression.CompressionLevel]::Optimal)
            try { $inputFile.CopyTo($gzip) } finally { $gzip.Dispose() }
        } finally { $packed.Dispose() }
    } finally { $inputFile.Dispose() }
    $html = $html.Replace('name="salve-bundle"', ('name="salve-bundle" data-bytes="' + $module.Length + '"'))
    if ($Pages) { $html = $html -replace ' http://localhost:\*.*?ws://salve-livekit\.localhost:\*;', ';' }
    [IO.File]::WriteAllText("$app/index.html", $html, [Text.UTF8Encoding]::new($false))
    & "$PSScriptRoot/cache-web.ps1" -App $app
    & "$PSScriptRoot/site.ps1"
    Write-Host "Static site ready at $out"
}
finally {
    $env:CARGO_PROFILE_RELEASE_STRIP = $oldStrip
    Pop-Location
}
