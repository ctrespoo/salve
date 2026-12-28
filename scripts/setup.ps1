#Requires -Version 5.1
# Install only the tools needed for the selected targets, inside this checkout.
[CmdletBinding()]
param(
    [switch]$Web,
    [switch]$Package,
    [switch]$WithSfu,
    [switch]$WebOnly
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$tools = Join-Path $root '.tools'

function Invoke-Tool([scriptblock]$Command) {
    & $Command
    if ($LASTEXITCODE -ne 0) { throw "Command failed ($LASTEXITCODE): $Command" }
}

function Get-LockedVersion([string]$Crate) {
    $lock = [IO.File]::ReadAllText((Join-Path $root 'Cargo.lock'))
    if ($lock -match ('name = "' + [regex]::Escape($Crate) + '"\r?\nversion = "([^"]+)"')) {
        return $Matches[1]
    }
    throw "No locked version for $Crate"
}

function Install-Archive([string]$Url, [string]$Sha, [string]$Name, [string]$Directory = '.') {
    $destination = Join-Path $tools $Name
    $marker = Join-Path $destination '.salve-sha256'
    if ((Test-Path -LiteralPath $marker) -and (Get-Content -LiteralPath $marker -TotalCount 1) -eq $Sha) { return }
    if (Test-Path -LiteralPath $destination) {
        throw "Unexpected version at $destination. Move it aside before installing $Name."
    }
    $stage = Join-Path $tools ([guid]::NewGuid().ToString('N').Substring(0,8))
    $zip = "$stage.zip"
    New-Item -ItemType Directory -Path $stage | Out-Null
    Invoke-Tool { curl.exe --fail --location --silent --show-error --retry 3 --output $zip $Url }
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash -ne $Sha) { throw "SHA-256 mismatch for $Url" }
    Invoke-Tool { & "$env:SystemRoot\System32\tar.exe" -xf $zip -C $stage }
    Remove-Item -LiteralPath $zip
    $source = if ($Directory -eq '.') { $stage } else { Join-Path $stage $Directory }
    if (![IO.Path]::GetFullPath($source).StartsWith("$tools\", [StringComparison]::OrdinalIgnoreCase)) {
        throw "Unsafe staging path"
    }
    Move-Item -LiteralPath $source -Destination $destination
    if ($Directory -ne '.') { Remove-Item -LiteralPath $stage }
    Set-Content -LiteralPath $marker -Value $Sha -Encoding ASCII
}

New-Item -ItemType Directory -Force -Path $tools | Out-Null
if (!$WebOnly) {
    Install-Archive 'https://github.com/livekit/rust-sdks/releases/download/webrtc-a6e4448/webrtc-win-x64-release.zip' '464c2aff2ff84f78e08c205a21cff82ef093a2532cf0bd800bb34347a0f0360c' 'webrtc' 'win-x64-release'
    if (!(Test-Path -LiteralPath (Join-Path $tools 'webrtc/lib/webrtc.lib'))) { throw 'Incomplete libwebrtc installation' }
}
if ($Web -or $WebOnly) {
    Invoke-Tool { rustup target add wasm32-unknown-unknown }
    $version = Get-LockedVersion 'wasm-bindgen'
    $path = Join-Path $tools "wasm-bindgen-$version"
    $exe = if ($env:OS -eq 'Windows_NT') { 'wasm-bindgen.exe' } else { 'wasm-bindgen' }
    if (!(Test-Path -LiteralPath (Join-Path $path "bin/$exe"))) {
        Invoke-Tool { cargo install wasm-bindgen-cli --locked --version $version --root $path }
    }
}
if ($Package) {
    $version = Get-LockedVersion 'velopack'
    $path = Join-Path $tools "vpk-$version"
    if (!(Test-Path -LiteralPath (Join-Path $path 'vpk.exe'))) {
        Invoke-Tool { dotnet tool install vpk --version $version --tool-path $path }
    }
}
if ($WithSfu -and !(Test-Path -LiteralPath (Join-Path $tools 'livekit/livekit-server.exe'))) {
    Install-Archive 'https://github.com/livekit/livekit/releases/download/v1.14.1/livekit_1.14.1_windows_amd64.zip' 'e97e314cde8907ed0a99aebca43f569f9e1ddb0a04e995c37bd04c4acf202734' 'livekit'
}
Write-Host "Ready in $tools"
