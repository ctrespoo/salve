# Remove os contêineres de desenvolvimento (só os salve-dev-core-*). Ausentes são ignorados.
$ErrorActionPreference = 'Continue'
foreach ($name in 'jwt', 'livekit', 'mas', 'synapse-mas', 'synapse', 'postgres') {
    wslc rm -f "salve-dev-core-$name" 2>&1 | Out-Null
}
$pidFile = Join-Path $PSScriptRoot '.data\livekit.pid'
if (Test-Path -LiteralPath $pidFile) {
    # O numero pode ter sido reaproveitado: confere o nome antes de encerrar.
    Get-Process -Id (Get-Content -LiteralPath $pidFile) -ErrorAction SilentlyContinue |
        Where-Object { $_.ProcessName -eq 'livekit-server' } | Stop-Process -Force
    Remove-Item -LiteralPath $pidFile
}
wslc network remove salve-dev-core-net 2>&1 | Out-Null
exit 0
