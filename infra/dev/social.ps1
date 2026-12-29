# A separate, disposable loopback-only Synapse. Does not restart the call lab.
param([switch]$Stop, [switch]$Origin)
$ErrorActionPreference = 'Stop'
$name = if ($Origin) { 'salve-dev-social-origin' } else { 'salve-dev-social' }
if ($Stop) {
    wslc rm -f $name
    exit $LASTEXITCODE
}
$dir = $PSScriptRoot
if ($Origin) {
    # An independent homeserver for the first, pre-login discovery only.
    $port = 18008
    $ports = @('-p', '127.0.0.1:18008:8008')
    $config = '/config/homeserver.yaml'
    $boot = ''
} else {
    $port = 18018
    $ports = @('-p', '127.0.0.1:18018:8018', '-p', '127.0.0.1:18019:8008')
    $config = '/tmp/social.yaml'
    $boot = 'python /scripts/social.py & cp /config/homeserver.yaml /tmp/social.yaml && ' +
        "echo 'presence: {enabled: false}' >> /tmp/social.yaml && " +
        'sed -i s/18008/18019/g /tmp/social.yaml && '
}
$boot += "python -m synapse.app.homeserver -c $config --generate-keys && " +
    "python /scripts/tls.py && exec python -m synapse.app.homeserver -c $config"
wslc run -d --name $name @ports -v "$dir\synapse:/config" -v "$dir\scripts:/scripts" -v "$dir\jwt:/jwt" --entrypoint bash matrixdotorg/synapse:latest -c $boot
if ($LASTEXITCODE -ne 0) { throw "Could not start $name. Check the test ports and existing labs." }
$ready = $false
try {
    $startup = [Diagnostics.Stopwatch]::StartNew()
    while ($startup.Elapsed.TotalSeconds -lt 60) {
        try {
            Invoke-WebRequest -UseBasicParsing -TimeoutSec 3 "http://127.0.0.1:$port/_matrix/client/versions" | Out-Null
            $ready = $true
            Write-Host "Ready at http://127.0.0.1:$port"
            return
        } catch { Start-Sleep -Seconds 1 }
    }
    throw "No response from $name"
}
finally {
    if (!$ready) { wslc rm -f $name | Out-Null }
}
