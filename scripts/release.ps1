#Requires -Version 5.1
<#
.SYNOPSIS
Build the Windows installer and signed GitHub Releases assets locally.
With -Draft, upload a draft on GitHub for manual review.
With -TestPackage, use disposable keys in target and never upload or stage a release.
With -Notes <file>, the app shows that UTF-8 text before restarting to update.
#>
[CmdletBinding()]
param(
    [ValidatePattern('^[\w.-]+/[\w.-]+$')][string]$Repository = 'ctrespoo/salve',
    [string]$PublicUrl = 'https://ctrespoo.github.io/salve/',
    [string]$KeyDirectory,
    [string]$Notes,
    [switch]$Draft,
    [switch]$TestPackage,
    [switch]$SkipTests
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if ($TestPackage -and ($Draft -or $KeyDirectory)) { throw "Test packages cannot be uploaded or use release keys." }
if (!$KeyDirectory) { $KeyDirectory = Join-Path $root 'deploy/keys' }
# Resolve from the caller's directory, before moving to the repository root.
$notesOption = @()
if ($Notes) { $notesOption = @('--notes', (Resolve-Path -LiteralPath $Notes).ProviderPath) }

function Invoke-Checked([scriptblock]$Command) {
    & $Command
    if ($LASTEXITCODE -ne 0) { throw "Command failed ($LASTEXITCODE): $Command" }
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
    & "$PSScriptRoot/setup.ps1"
    $metadata = cargo metadata --no-deps --locked --format-version 1 | ConvertFrom-Json
    if ($LASTEXITCODE) { throw 'Cargo metadata failed' }
    $version = ($metadata.packages | Where-Object { $_.name -eq 'salve-desktop' }).version
    if (!$version) { throw 'Missing desktop version' }
    $tag = "v$version"
    $feedUrl = "https://github.com/$Repository/releases/latest/download"
    $app = Join-Path $stage 'app'
    $out = Join-Path $stage 'releases'
    New-Item -ItemType Directory -Path $app,$out,"$app/licenses" | Out-Null
    $feed = Join-Path $out 'update.win.json'
    $published = @()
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
        if ($latest) { $published = @('--published', $latest) }
    }
    Invoke-Checked { & $xtask check-version --version $version @published }
    if (!$SkipTests) {
        Invoke-Checked { cargo fmt --all --check }
        Invoke-Checked { cargo clippy --locked --workspace --all-targets -- -D warnings }
        Invoke-Checked { cargo test --workspace --locked }
        Invoke-Checked { cargo test --locked -p salve-ui --example demo --features driver }
    }
    $env:SALVE_PUBLIC_URL = $PublicUrl
    $env:SALVE_UPDATE_URL = "$feedUrl/"
    $env:SALVE_UPDATE_PUBKEY = (Get-Content -Raw -LiteralPath $public).Trim()
    Invoke-Checked { cargo build --locked --release -p salve-desktop -p salve-setup }
    $binary = Get-Item -LiteralPath "$target/release/salve.exe"
    $details = $binary.VersionInfo
    if ($details.ProductName -cne 'Salve' -or $details.ProductVersion -cne $version -or $details.FileVersion -cne $version) {
        throw "The Windows application metadata does not match Salve $version."
    }
    Copy-Item -LiteralPath $binary.FullName -Destination $app
    Copy-Item -LiteralPath 'LICENSE','THIRD_PARTY.md','licenses/Rust.txt','design/fonts/OFL.txt','crates/salve-ui/EMOJIBASE-LICENSE','.tools/webrtc/LICENSE.md' -Destination "$app/licenses"
    Copy-Item -LiteralPath 'design/icons/LICENSE' -Destination "$app/licenses/Lucide.txt"
    # This also reads the finished installer back and compares every packed file.
    Invoke-Checked { & $xtask pack --dir $app --setup "$target/release/salve-setup.exe" --app Salve --version $version --exe salve.exe --out $out @notesOption }
    try {
        if (!$TestPackage) { $env:SALVE_UPDATE_KEY_PASSWORD = $signingPassword }
        Invoke-Checked { & $xtask sign --key $key --feed $feed --app Salve --pubkey $public }
    }
    finally { $env:SALVE_UPDATE_KEY_PASSWORD = $null }
    Invoke-Checked { & $xtask verify --feed $feed --app Salve --pubkey $public }
    $package = Join-Path $out (Get-Content -LiteralPath $feed -Raw | ConvertFrom-Json).file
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
