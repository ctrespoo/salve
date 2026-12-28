# Remove only the known salve-dev-core lab containers. Ignore missing ones.
$ErrorActionPreference = 'Continue'
foreach ($name in 'jwt', 'livekit', 'mas', 'synapse-mas', 'synapse', 'postgres') {
    wslc rm -f "salve-dev-core-$name" 2>&1 | Out-Null
}
$pidFile = Join-Path $PSScriptRoot '.data\livekit.pid'
if (Test-Path -LiteralPath $pidFile) {
    # Check the executable path as a PID may have been reused.
    $processId = 0
    $exe = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\.tools\livekit\livekit-server.exe'))
    if ([int]::TryParse((Get-Content -Raw -LiteralPath $pidFile).Trim(), [ref]$processId) -and $processId -gt 0) {
        Get-Process -Id $processId -ErrorAction SilentlyContinue |
            Where-Object { $_.Path -eq $exe } | Stop-Process -Force
    }
    Remove-Item -LiteralPath $pidFile
}
wslc network remove salve-dev-core-net 2>&1 | Out-Null
exit 0
