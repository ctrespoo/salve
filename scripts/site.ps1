#Requires -Version 5.1
# Assemble the site around a newly built or verified, cached Web client.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    $out = Join-Path $root 'dist/pages'
    if (!(Test-Path -LiteralPath "$out/web/index.html" -PathType Leaf)) { throw 'Missing Web client' }
    foreach ($path in @((Join-Path $root 'dist'), $out, "$out/assets", "$out/licenses")) {
        if ((Test-Path -LiteralPath $path) -and ((Get-Item -LiteralPath $path).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Refusing to build through a link at $path"
        }
    }
    New-Item -ItemType Directory -Path "$out/assets", "$out/licenses" -Force | Out-Null
    New-Item -ItemType File -Path "$out/.nojekyll" -Force | Out-Null
    Copy-Item -LiteralPath 'apps/site/index.html','apps/site/info.html','apps/site/site.css','apps/site/site.js' -Destination $out
    Copy-Item -LiteralPath 'design/brand/logo-dark.svg','design/brand/favicon.svg','design/art/lajes.png','design/fonts/Manrope.ttf' -Destination "$out/assets"
    Copy-Item -LiteralPath 'design/previews/site.png','design/art/laje.svg','design/art/pista.svg','design/art/cafe.svg' -Destination "$out/assets"
    foreach ($screen in 'chat', 'community', 'stream') {
        foreach ($suffix in '', '-en', '-phone', '-phone-en') {
            Copy-Item -LiteralPath "design/previews/$screen$suffix.png" -Destination "$out/assets"
        }
    }
    Copy-Item -LiteralPath 'THIRD_PARTY.md','licenses/Rust.txt','licenses/JavaScript.txt','design/fonts/OFL.txt' -Destination "$out/licenses"
    Copy-Item -LiteralPath 'LICENSE' -Destination "$out/licenses/Salve.txt"
    Copy-Item -LiteralPath 'crates/salve-ui/EMOJIBASE-LICENSE' -Destination "$out/licenses/Emojibase.txt"
    Copy-Item -LiteralPath 'vendor/gpui_platform_web/LICENSE-APACHE' -Destination "$out/licenses/Apache.txt"
    Copy-Item -LiteralPath 'design/icons/LICENSE' -Destination "$out/licenses/Lucide.txt"
}
finally {
    Pop-Location
}
