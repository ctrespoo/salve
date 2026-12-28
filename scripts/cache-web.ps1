#Requires -Version 5.1
# Generate the optional offline cache manifest from a finished Web build.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$App)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath $App).Path
$template = [IO.File]::ReadAllText((Join-Path $PSScriptRoot '../apps/web/offline-worker.js'))
$encoding = [Text.UTF8Encoding]::new($false)
$sha = [Security.Cryptography.SHA256]::Create()
try {
    $files = @(
        'index.html', 'boot.js', 'install.js', 'style.css', 'favicon.ico', 'favicon.svg',
        'manifest.webmanifest', 'manifest.en.webmanifest', 'salve-e2ee-worker.mjs',
        'icons/icon-180.png', 'icons/icon-192.png', 'icons/icon-512.png'
    )
    $files += Get-ChildItem -LiteralPath "$root/pkg" -File -Recurse | Sort-Object FullName | ForEach-Object {
        if ($_.Extension -notin '.wasm', '.js', '.mjs' -and !$_.Name.EndsWith('.wasm.gz')) { throw 'Unexpected file in Web bundle' }
        $_.FullName.Substring($root.Length + 1).Replace('\', '/')
    }
    $assets = foreach ($path in $files) {
        $stream = [IO.File]::OpenRead((Join-Path $root $path))
        try {
            $integrity = 'sha256-' + [Convert]::ToBase64String($sha.ComputeHash($stream))
        } finally {
            $stream.Dispose()
        }
        [ordered]@{ path = $path; integrity = $integrity }
    }
    $manifest = ConvertTo-Json -InputObject $assets -Depth 3 -Compress
    $digest = $sha.ComputeHash($encoding.GetBytes($manifest + $template))
    $version = [BitConverter]::ToString($digest).Replace('-', '').ToLowerInvariant()
    $script = "const VERSION = '$version';" + [char]10 + "const FILES = $manifest;" + [char]10 + $template
    [IO.File]::WriteAllText((Join-Path $root 'offline-worker.js'), $script, $encoding)
} finally {
    $sha.Dispose()
}
