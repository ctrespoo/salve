# Sobe o ambiente Matrix local de desenvolvimento com wslc.
#   powershell -File infra/dev/up.ps1            Synapse + LiveKit + lk-jwt-service
#   powershell -File infra/dev/up.ps1 -Mas       tambem Synapse + MAS (login OAuth)
param([switch]$Mas)
$ErrorActionPreference = 'Stop'
$dir = $PSScriptRoot
$net = 'salve-dev-core-net'

function Invoke-Wslc {
    wslc @args
    if ($LASTEXITCODE -ne 0) { throw "wslc $($args[0]) falhou ($LASTEXITCODE)" }
}

function Start-Synapse($name, $config, $ports) {
    $jwt = "$dir\jwt:/jwt"
    # Chave de assinatura e certificado sao gerados dentro do conteiner, a cada subida.
    $boot = 'python -m synapse.app.homeserver -c /config/homeserver.yaml --generate-keys && ' +
        'python /scripts/tls.py && exec python -m synapse.app.homeserver -c /config/homeserver.yaml'
    Invoke-Wslc run -d --name $name --network $net @ports -v "$dir\$($config):/config" -v "$dir\scripts:/scripts" -v $jwt --entrypoint bash matrixdotorg/synapse:latest -c $boot | Out-Null
}

function Wait-Http($url) {
    foreach ($attempt in 1..90) {
        try { Invoke-WebRequest -UseBasicParsing -TimeoutSec 10 $url | Out-Null; return } catch { Start-Sleep -Seconds 1 }
    }
    throw "sem resposta em $url"
}

& "$dir\down.ps1"
Invoke-Wslc network create $net | Out-Null

Start-Synapse 'salve-dev-core-synapse' 'synapse' @('-p', '127.0.0.1:18008:8008')
Invoke-Wslc run -d --name salve-dev-core-livekit --network $net --network-alias salve-livekit.localhost -v "$dir\livekit:/config" livekit/livekit-server:latest --config /config/livekit.yaml --bind 0.0.0.0 | Out-Null
Invoke-Wslc run -d --name salve-dev-core-jwt --network $net -p 127.0.0.1:18070:8080 -v "$dir\jwt:/jwt" -e LIVEKIT_URL=ws://salve-livekit.localhost:17980 -e LIVEKIT_KEY=devkey -e LIVEKIT_SECRET=salve-dev-secret-only-for-local-development-000 -e LIVEKIT_HS_SERVER_NAME=salve-dev-core-synapse:8448 -e LIVEKIT_AS_REGISTRATION_FILE=/jwt/registration.yaml -e LIVEKIT_CS_API_URL_OVERRIDES=salve-dev-core-synapse:8448=http://salve-dev-core-synapse:8008 -e LIVEKIT_INSECURE_SKIP_VERIFY_TLS=YES_I_KNOW_WHAT_I_AM_DOING ghcr.io/element-hq/lk-jwt-service:latest | Out-Null

# O LiveKit do conteiner so atende o lk-jwt-service. A midia passa por este, no Windows, com as mesmas chaves.
$sfu = Join-Path $dir '..\..\.tools\livekit\livekit-server.exe'
if (-not (Test-Path -LiteralPath $sfu)) { throw 'Falta o LiveKit: rode scripts\setup.ps1 -WithSfu' }
New-Item -ItemType Directory -Force (Join-Path $dir '.data') | Out-Null
$process = Start-Process -FilePath $sfu -ArgumentList '--config', "`"$dir\livekit\livekit-host.yaml`"" -WindowStyle Hidden -PassThru
Set-Content -LiteralPath (Join-Path $dir '.data\livekit.pid') -Value $process.Id

if ($Mas) {
    $data = Join-Path $dir '.data'
    New-Item -ItemType Directory -Force $data | Out-Null
    $generated = wslc run --rm ghcr.io/element-hq/matrix-authentication-service:latest config generate
    if ($LASTEXITCODE -ne 0) { throw 'mas-cli config generate falhou' }
    [IO.File]::WriteAllLines((Join-Path $data 'mas.yaml'), $generated)
    Invoke-Wslc run -d --name salve-dev-core-postgres --network $net -e POSTGRES_PASSWORD=salve-dev -e POSTGRES_DB=mas postgres:18-alpine | Out-Null
    Start-Synapse 'salve-dev-core-synapse-mas' 'synapse-mas' @('-p', '127.0.0.1:18009:8008')
    Start-Sleep -Seconds 8
    Invoke-Wslc run -d --name salve-dev-core-mas --network $net -p 127.0.0.1:18090:8080 -v "$dir\mas:/cfg" -v "$($data):/generated" ghcr.io/element-hq/matrix-authentication-service:latest server --config /generated/mas.yaml --config /cfg/dev.yaml | Out-Null
    Wait-Http 'http://localhost:18090/.well-known/openid-configuration'
    Wait-Http 'http://localhost:18009/_matrix/client/versions'
}

Wait-Http 'http://localhost:18008/_matrix/client/versions'
Wait-Http 'http://localhost:18070/healthz'
Write-Host 'Pronto: Synapse http://localhost:18008, lk-jwt http://localhost:18070, LiveKit ws://localhost:17980'
