#Requires -Version 5.1
<#
.SYNOPSIS
Build the Windows installer and signed GitHub Releases assets locally.
With -Draft, upload a draft on GitHub for manual review.
With -TestPackage, use disposable keys in target and never upload or stage a release.
#>
[CmdletBinding()]
param(
    [ValidatePattern('^[\w.-]+/[\w.-]+$')][string]$Repository = 'ctrespoo/salve',
    [string]$PublicUrl = 'https://ctrespoo.github.io/salve/',
    [string]$KeyDirectory,
    [switch]$Draft,
    [switch]$TestPackage,
    [switch]$SkipTests
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if ($TestPackage -and ($Draft -or $KeyDirectory)) { throw "Test packages cannot be uploaded or use release keys." }
if (!$KeyDirectory) { $KeyDirectory = Join-Path $root 'deploy/keys' }

function Invoke-Checked([scriptblock]$Command) {
    & $Command
    if ($LASTEXITCODE -ne 0) { throw "Command failed ($LASTEXITCODE): $Command" }
}

function Test-PackageContents([string]$Path, [string]$Application) {
    # A successful pack can still exclude a notice or use a stale executable.
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $archive = [IO.Compression.ZipFile]::OpenRead((Resolve-Path -LiteralPath $Path).Path)
    try {
        $base = (Resolve-Path -LiteralPath $Application).Path
        foreach ($file in Get-ChildItem -LiteralPath $base -File -Recurse) {
            $name = $file.FullName.Substring($base.Length + 1).Replace('\', '/')
            $entry = $archive.GetEntry("lib/app/$name")
            if (!$entry) { throw "Missing package file: $name" }
            $stream = $entry.Open()
            try {
                $expected = (Get-FileHash -Algorithm SHA256 -LiteralPath $file.FullName).Hash
                $actual = (Get-FileHash -Algorithm SHA256 -InputStream $stream).Hash
                if ($expected -ne $actual) { throw "Mismatched package file: $name" }
            }
            finally { $stream.Dispose() }
        }
    }
    finally { $archive.Dispose() }
}

Push-Location $root
$oldUrl = $env:SALVE_PUBLIC_URL
$oldFeed = $env:SALVE_UPDATE_URL
$oldKey = $env:SALVE_UPDATE_PUBKEY
$signingPassword = $env:SALVE_UPDATE_KEY_PASSWORD
try {
    # Build scripts, packagers and the GitHub CLI do not need the password.
    $env:SALVE_UPDATE_KEY_PASSWORD = $null
    if ($PublicUrl -notmatch '^https://[a-zA-Z0-9.-]+(/[\w./-]*)?$') { throw 'Expected an HTTPS landing page URL' }
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    $stage = Join-Path $target "pack-$([guid]::NewGuid().ToString('N').Substring(0,8))"
    Invoke-Checked { cargo build --locked -p xtask }
    $xtask = Join-Path $target 'debug/xtask.exe'
    if ($TestPackage) {
        $KeyDirectory = Join-Path $stage 'test-keys'
        Invoke-Checked { & $xtask keygen --dir $KeyDirectory }
    }
    $key = Join-Path $KeyDirectory 'update.key'
    $public = Join-Path $KeyDirectory 'update.pub'
    foreach ($file in $key, $public) {
        if (!(Test-Path -LiteralPath $file -PathType Leaf)) { throw "Missing $file. See docs/releases.md before generating keys." }
    }
    try {
        if (!$TestPackage) { $env:SALVE_UPDATE_KEY_PASSWORD = $signingPassword }
        Invoke-Checked { & $xtask check-key --key $key --pubkey $public }
    }
    finally { $env:SALVE_UPDATE_KEY_PASSWORD = $null }
    & "$PSScriptRoot/setup.ps1" -Package
    $lock = Get-Content -LiteralPath 'Cargo.lock' -Raw
    if ($lock -notmatch 'name = "velopack"\r?\nversion = "([^"]+)"') { throw 'Missing Velopack dependency' }
    $vpk = Join-Path $root ".tools/vpk-$($Matches[1])/vpk.exe"
    $metadata = cargo metadata --no-deps --locked --format-version 1 | ConvertFrom-Json
    if ($LASTEXITCODE) { throw 'Cargo metadata failed' }
    $version = ($metadata.packages | Where-Object { $_.name -eq 'salve-desktop' }).version
    if (!$version) { throw 'Missing desktop version' }
    $tag = "v$version"
    $feedUrl = "https://github.com/$Repository/releases/latest/download"
    $app = Join-Path $stage 'app'
    $out = Join-Path $stage 'releases'
    New-Item -ItemType Directory -Path $app,$out,"$app/licenses" | Out-Null
    $feed = Join-Path $out 'releases.win.json'
    $previous = Join-Path $stage 'releases.win.json'
    if ($Draft) {
        if ($SkipTests) { throw 'Draft uploads require tests' }
        $publishedKey = (Get-Content -Raw -LiteralPath 'docs/update.pub').Trim()
        if ($publishedKey -cne (Get-Content -Raw -LiteralPath $public).Trim()) {
            throw 'The release key does not match docs/update.pub. Check the signing identity before publishing.'
        }
        $changes = git status --porcelain
        if ($LASTEXITCODE -or $changes) { throw 'Commit the release changes before uploading' }
        $commit = git rev-parse HEAD
        if ($LASTEXITCODE) { throw 'Missing release commit' }
        $latest = gh release list --repo $Repository --exclude-drafts --exclude-pre-releases --limit 1 --json tagName --jq '.[0].tagName // empty'
        if ($LASTEXITCODE) { throw 'Cannot check the previous release' }
        if ($latest) {
            Invoke-Checked { gh release download $latest --repo $Repository --pattern 'releases.win.json*' --dir $stage }
            Invoke-Checked { & $xtask verify --feed $previous --pubkey $public --app Salve }
        }
    }
    Invoke-Checked { & $xtask check-version --version $version --feed $previous }
    if (!$SkipTests) {
        Invoke-Checked { cargo fmt --all --check }
        Invoke-Checked { cargo clippy --locked --workspace --all-targets -- -D warnings }
        Invoke-Checked { cargo test --workspace --locked }
        Invoke-Checked { cargo test --locked -p salve-ui --example demo --features driver }
    }
    $env:SALVE_PUBLIC_URL = $PublicUrl
    $env:SALVE_UPDATE_URL = "$feedUrl/"
    $env:SALVE_UPDATE_PUBKEY = (Get-Content -Raw -LiteralPath $public).Trim()
    Invoke-Checked { cargo build --locked --release -p salve-desktop }
    $binary = Get-Item -LiteralPath "$target/release/salve.exe"
    $details = $binary.VersionInfo
    if ($details.ProductName -cne 'Salve' -or $details.ProductVersion -cne $version -or $details.FileVersion -cne $version) {
        throw "The Windows application metadata does not match Salve $version."
    }
    Copy-Item -LiteralPath $binary.FullName -Destination $app
    Copy-Item -LiteralPath 'LICENSE','THIRD_PARTY.md','licenses/Rust.txt','design/fonts/OFL.txt','crates/salve-ui/EMOJIBASE-LICENSE','.tools/webrtc/LICENSE.md' -Destination "$app/licenses"
    Copy-Item -LiteralPath 'design/icons/LICENSE' -Destination "$app/licenses/Lucide.txt"
    Invoke-Checked { & $vpk pack --packId Salve --packVersion $version --packDir $app --mainExe salve.exe --packTitle Salve --packAuthors Salve --icon 'design/brand/salve.ico' --channel win --runtime win-x64 --outputDir $out }
    try {
        if (!$TestPackage) { $env:SALVE_UPDATE_KEY_PASSWORD = $signingPassword }
        Invoke-Checked { & $xtask sign --key $key --feed $feed --app Salve --pubkey $public }
    }
    finally { $env:SALVE_UPDATE_KEY_PASSWORD = $null }
    Invoke-Checked { & $xtask verify --feed $feed --app Salve --pubkey $public }
    $assets = (Get-Content -LiteralPath $feed -Raw | ConvertFrom-Json).Assets
    if ($assets.Count -ne 1 -or $assets[0].Version -ne $version -or $assets[0].Type -ne 'Full') { throw 'Unexpected package feed' }
    $package = Join-Path $out $assets[0].FileName
    if ((Get-Item -LiteralPath $package).Length -ne $assets[0].Size) { throw 'Invalid package size' }
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $package).Hash -ne $assets[0].SHA256) { throw 'Invalid package hash' }
    Test-PackageContents $package $app
    if ($TestPackage) {
        Write-Host "Verified test package in $out. Do not distribute it."
        return
    }
    $destination = Join-Path $root "dist/github/$tag"
    New-Item -ItemType Directory -Force -Path $destination | Out-Null
    $files = @("$out/Salve-win-Setup.exe", $package, $feed, "$feed.minisig")
    Copy-Item -LiteralPath $files -Destination $destination -Force
    Write-Host "Verified release files in $destination"
    if ($Draft) {
        Invoke-Checked { gh release create $tag @files --draft --generate-notes --title "Salve $version" --repo $Repository --target $commit }
    }
}
finally {
    $env:SALVE_PUBLIC_URL = $oldUrl
    $env:SALVE_UPDATE_URL = $oldFeed
    $env:SALVE_UPDATE_PUBKEY = $oldKey
    $env:SALVE_UPDATE_KEY_PASSWORD = $signingPassword
    Pop-Location
}
