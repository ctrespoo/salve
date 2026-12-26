<#
.SYNOPSIS
    Publica uma versão do Salve com um comando.

.DESCRIPTION
    Confere o ambiente, testa, compila a Web e o Windows, gera o instalador com o feed de
    atualização assinado, monta a imagem do site, experimenta a imagem e a envia ao registry.
    Os detalhes estão em docs/publicacao.md.

.PARAMETER NoPush
    Faz tudo, menos enviar ao registry.

.PARAMETER SkipTests
    Pula rustfmt, clippy e testes.

.PARAMETER AllowDirty
    Publica com alterações fora de um commit; a tag da imagem ganha o sufixo -dirty.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\release.ps1 -NoPush
#>
[CmdletBinding()]
param(
    [switch]$NoPush,
    [switch]$SkipTests,
    [switch]$AllowDirty
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2.0

$appId = 'Salve'
$channel = 'win'
$utf8 = New-Object Text.UTF8Encoding $false
[Console]::OutputEncoding = $utf8
$OutputEncoding = $utf8

$root = Split-Path -Parent $PSScriptRoot
$dist = Join-Path $root 'dist'
$releases = Join-Path $dist 'releases'
$webOut = Join-Path $dist 'web'
$appOut = Join-Path $dist 'app'
$context = Join-Path $dist 'context'
$tools = Join-Path $root '.tools'
$keys = Join-Path $root 'deploy\keys'
$keyFile = Join-Path $keys 'update.key'
$publicKeyFile = Join-Path $keys 'update.pub'
$releasesKeyFile = Join-Path $releases 'update.pub'
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }

function Write-Step([string]$Text) { Write-Host "`n==> $Text" -ForegroundColor Cyan }

function Write-Alert([string]$Text) { Write-Host "AVISO: $Text" -ForegroundColor Yellow }

# Programas nativos escrevem progresso em stderr; quem decide se houve falha é o código de saída.
function Invoke-Native([string]$What, [scriptblock]$Command) {
    $ErrorActionPreference = 'Continue'
    & $Command
    if ($LASTEXITCODE -ne 0) { throw "$What falhou (código $LASTEXITCODE)." }
}

# Saída e código de um comando cuja falha é esperada.
function Get-NativeResult([scriptblock]$Command) {
    $ErrorActionPreference = 'Continue'
    $lines = & $Command 2>&1 | ForEach-Object { "$_" }
    [pscustomobject]@{ Code = $LASTEXITCODE; Text = ($lines -join "`n").Trim() }
}

function Invoke-Xtask {
    $arguments = $args
    Invoke-Native "xtask $($arguments[0])" { cargo run --quiet --package xtask -- @arguments }
}

function Read-Utf8([string]$Path) { [IO.File]::ReadAllText($Path, [Text.Encoding]::UTF8) }

function Reset-Directory([string]$Path) {
    if (Test-Path -LiteralPath $Path) { Remove-Item -LiteralPath $Path -Recurse -Force }
    New-Item -ItemType Directory -Force -Path $Path | Out-Null
}

function Read-ReleaseSettings {
    $file = Join-Path $root 'deploy\release.env'
    if (-not (Test-Path -LiteralPath $file)) {
        throw 'Falta deploy\release.env. Copie deploy\release.env.example e preencha.'
    }
    $text = Read-Utf8 $file
    $settings = @{}
    foreach ($line in $text -split '\r?\n') {
        if ($line -match '^\s*([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(.*?)\s*$') {
            $settings[$Matches[1]] = $Matches[2].Trim('"')
        }
    }
    foreach ($name in 'SALVE_IMAGE', 'SALVE_PUBLIC_URL') {
        if (-not $settings[$name]) { throw "Preencha $name em deploy\release.env." }
    }
    if ($settings.SALVE_IMAGE -notmatch '^[^/\s]+[.:][^/\s]*/[^:\s]+$') {
        throw "SALVE_IMAGE deve ser registry/nome, sem tag: $($settings.SALVE_IMAGE)"
    }
    $settings.SALVE_PUBLIC_URL = $settings.SALVE_PUBLIC_URL.TrimEnd('/')
    if ($settings.SALVE_PUBLIC_URL -notmatch '^(https://[^/\s]+|http://(localhost|127\.0\.0\.1)(:\d+)?)(/[^\s?#]*)?$') {
        throw "SALVE_PUBLIC_URL precisa usar https: $($settings.SALVE_PUBLIC_URL)"
    }
    if ($text -match 'A CONFIRMAR') {
        Write-Alert "o endereço $($settings.SALVE_PUBLIC_URL) ainda está marcado como A CONFIRMAR em deploy\release.env."
        Write-Alert 'Ele fica gravado no aplicativo do Windows: não distribua o instalador antes de confirmar.'
    }
    $settings
}

function Get-LockedVersion([string]$Crate) {
    $lock = Read-Utf8 (Join-Path $root 'Cargo.lock')
    if ($lock -notmatch "name = `"$([regex]::Escape($Crate))`"\r?\nversion = `"([^`"]+)`"") {
        throw "A dependência $Crate não está no Cargo.lock."
    }
    $Matches[1]
}

function Assert-Environment($Settings) {
    foreach ($name in 'cargo', 'rustup', 'git', 'wslc', 'dotnet', 'curl.exe') {
        if (-not (Get-Command $name -ErrorAction SilentlyContinue)) { throw "Programa não encontrado: $name" }
    }
    $targets = Get-NativeResult { rustup target list --installed }
    if ($targets.Text -notmatch 'wasm32-unknown-unknown') {
        Invoke-Native 'rustup target add' { rustup target add wasm32-unknown-unknown }
    }
    $images = Get-NativeResult { wslc images }
    if ($images.Code -ne 0) { throw "O wslc não respondeu: $($images.Text)" }

    if (-not $NoPush) {
        # Baixar uma tag inexistente mostra se o login vale sem transferir nada.
        $probe = Get-NativeResult { wslc pull "$($Settings.SALVE_IMAGE):preflight-inexistente" }
        if ($probe.Text -match '(?i)unauthorized|denied|authentication required') {
            $registry = $Settings.SALVE_IMAGE.Split('/')[0]
            throw "Sem acesso ao registry. Execute: wslc login $registry"
        }
    }
}

function Get-SourceState {
    $head = Get-NativeResult { git -C $root rev-parse --short HEAD }
    if ($head.Code -ne 0) {
        Write-Alert 'o repositório ainda não tem commit; a imagem será marcada como "semcommit".'
        return 'semcommit'
    }
    $status = Get-NativeResult { git -C $root status --porcelain }
    if ($status.Code -ne 0) { throw "git status falhou: $($status.Text)" }
    if (-not $status.Text) { return $head.Text }
    if (-not $AllowDirty) { throw 'Há alterações fora de um commit. Faça o commit ou use -AllowDirty.' }
    "$($head.Text)-dirty"
}

# Quem instala é o setup.ps1; aqui só se apontam os executáveis, pelas mesmas versões do Cargo.lock.
function Install-Tools {
    $setup = Join-Path $PSScriptRoot 'setup.ps1'
    Invoke-Native 'setup.ps1' { powershell -NoProfile -ExecutionPolicy Bypass -File $setup }
    $script:bindgenExe = Join-Path $tools "wasm-bindgen-$(Get-LockedVersion 'wasm-bindgen')\bin\wasm-bindgen.exe"
    $script:vpkExe = Join-Path $tools "vpk-$(Get-LockedVersion 'velopack')\vpk.exe"
}

function Invoke-Tests {
    Invoke-Native 'cargo fmt' { cargo fmt --all --check }
    Invoke-Native 'cargo clippy' { cargo clippy --workspace --all-targets -- -D warnings }
    Invoke-Native 'cargo clippy (Web)' {
        cargo clippy --package salve-web --target wasm32-unknown-unknown -- -D warnings
    }
    Invoke-Native 'cargo test' { cargo test --workspace }
}

# A versão vai para o Cargo.toml só durante a compilação; os dois arquivos voltam ao original.
function Set-WorkspaceVersion([string]$Version) {
    foreach ($name in 'Cargo.toml', 'Cargo.lock') {
        $path = Join-Path $root $name
        $script:originals[$path] = [IO.File]::ReadAllBytes($path)
    }
    $manifest = Join-Path $root 'Cargo.toml'
    $pattern = New-Object regex '(\[workspace\.package\][^\[]*?\bversion\s*=\s*")[^"]*(")'
    $text = Read-Utf8 $manifest
    if (-not $pattern.IsMatch($text)) { throw 'Não achei a versão em [workspace.package] do Cargo.toml.' }
    [IO.File]::WriteAllText($manifest, $pattern.Replace($text, "`${1}$Version`${2}", 1), $utf8)
}

# Traz o último pacote publicado, para o vpk gerar o delta, conferindo assinatura e SHA-256.
function Restore-PublishedRelease([string]$PublicUrl) {
    $feedName = "releases.$channel.json"
    if (Test-Path -LiteralPath (Join-Path $releases $feedName)) { return }

    $download = Join-Path $dist 'download'
    Reset-Directory $download
    $feed = Join-Path $download $feedName
    $result = Get-NativeResult {
        curl.exe --silent --show-error --location --max-time 60 --output $feed --write-out '%{http_code}' "$PublicUrl/releases/$feedName"
    }
    if ($result.Code -ne 0 -or $result.Text -match '404$') {
        Write-Alert "nenhuma publicação encontrada em $PublicUrl/releases; esta versão sai sem delta."
        return
    }
    if ($result.Text -notmatch '200$') { throw "O feed publicado respondeu: $($result.Text)" }
    if (-not (Test-Path -LiteralPath $publicKeyFile)) {
        throw "Já existe uma publicação em $PublicUrl, mas falta a chave em deploy\keys. Restaure a cópia: uma chave nova deixaria as instalações sem atualização."
    }
    Invoke-Native 'download da assinatura' {
        curl.exe --silent --show-error --fail --location --max-time 60 --output "$feed.minisig" "$PublicUrl/releases/$feedName.minisig"
    }
    Invoke-Xtask verify --feed $feed --pubkey $publicKeyFile --app $appId --channel $channel

    $published = (Read-Utf8 $feed).TrimStart([char]0xFEFF) | ConvertFrom-Json
    $latest = $published.Assets | Where-Object { $_.Type -eq 'Full' } |
        Sort-Object { [version]$_.Version } | Select-Object -Last 1
    New-Item -ItemType Directory -Force -Path $releases | Out-Null
    if ($latest) {
        $package = Join-Path $download $latest.FileName
        Invoke-Native 'download do último pacote' {
            curl.exe --silent --show-error --fail --location --max-time 900 --output $package "$PublicUrl/releases/$($latest.FileName)"
        }
        if ((Get-FileHash -LiteralPath $package -Algorithm SHA256).Hash -ne $latest.SHA256) {
            throw "O pacote baixado não confere com o feed: $($latest.FileName)"
        }
        Move-Item -LiteralPath $package -Destination $releases -Force
    }
    Copy-Item -LiteralPath $feed, "$feed.minisig" -Destination $releases
}

function Write-KeyWarning {
    Write-Host ''
    Write-Host '!!! FAÇA UMA CÓPIA DE deploy\keys AGORA, FORA DESTE COMPUTADOR !!!' -ForegroundColor Red
    Write-Host 'Sem essa chave, os aplicativos já instalados nunca mais recebem atualização.' -ForegroundColor Red
}

# Uma chave nova só serve antes da primeira publicação. O endereço público fora do ar (ou um proxy
# respondendo 404) não prova isso; o registry prova.
function Assert-FirstPublication([string]$Repository) {
    $probe = Get-NativeResult { wslc pull "$($Repository):latest" }
    if ($probe.Code -eq 0) {
        throw "O registry já tem $($Repository):latest, mas falta a chave em deploy\keys. Restaure a cópia: uma chave nova deixaria as instalações sem atualização."
    }
    if ($probe.Text -notmatch '(?i)manifest unknown|name unknown|WSLC_E_IMAGE_NOT_FOUND') {
        throw "Não deu para confirmar no registry que esta é a primeira publicação; a chave não foi criada.`n$($probe.Text)"
    }
}

function Initialize-SigningKey([string]$Repository) {
    if ((Test-Path -LiteralPath $keyFile) -and (Test-Path -LiteralPath $publicKeyFile)) {
        if ((Test-Path -LiteralPath $releasesKeyFile) -and
            (Read-Utf8 $releasesKeyFile).Trim() -ne (Read-Utf8 $publicKeyFile).Trim()) {
            throw 'A chave em deploy\keys não é a que assinou dist\releases. Restaure a chave certa.'
        }
        return
    }
    if (Test-Path -LiteralPath (Join-Path $releases "releases.$channel.json.minisig")) {
        throw 'Há publicações assinadas em dist\releases, mas falta a chave em deploy\keys. Restaure a cópia.'
    }
    Assert-FirstPublication $Repository
    Invoke-Xtask keygen --dir $keys
    $script:newKey = $true
    Write-KeyWarning
}

function Copy-Licenses([string]$Destination) {
    $folder = Join-Path $Destination 'licencas'
    New-Item -ItemType Directory -Force -Path $folder | Out-Null
    Copy-Item -LiteralPath (Join-Path $root 'design\fontes\OFL.txt') -Destination (Join-Path $folder 'Manrope-OFL.txt')
    Copy-Item -LiteralPath (Join-Path $root 'design\icones\LICENSE') -Destination (Join-Path $folder 'Lucide-LICENSE.txt')
}

function Build-Web([string]$Version) {
    $static = Join-Path $root 'apps\web\static'
    if (-not (Test-Path -LiteralPath (Join-Path $static 'index.html'))) {
        throw 'Falta apps\web\static\index.html.'
    }
    $env:CARGO_PROFILE_RELEASE_STRIP = 'false'   # o wasm-bindgen precisa da seção target_features
    try {
        Invoke-Native 'compilação Web' {
            cargo build --release --package salve-web --target wasm32-unknown-unknown
        }
    }
    finally { Remove-Item Env:CARGO_PROFILE_RELEASE_STRIP }

    Reset-Directory $webOut
    $assets = Join-Path $webOut "assets\$Version"
    $wasm = Join-Path $target 'wasm32-unknown-unknown\release\salve_web.wasm'
    Invoke-Native 'wasm-bindgen' {
        & $script:bindgenExe --target web --no-typescript --remove-name-section --remove-producers-section --out-dir $assets $wasm
    }
    Copy-Item -Path (Join-Path $static '*') -Destination $webOut -Recurse -Force
    # Sobra de uma compilação de desenvolvimento não vai para a imagem.
    $leftover = Join-Path $webOut 'pkg'
    if (Test-Path -LiteralPath $leftover) { Remove-Item -LiteralPath $leftover -Recurse -Force }
    # A página aponta para /pkg no desenvolvimento; publicada, aponta para a pasta imutável da versão.
    $index = Join-Path $webOut 'index.html'
    $page = Read-Utf8 $index
    $development = '/pkg/salve_web.js'
    if (-not $page.Contains($development)) { throw "apps\web\static\index.html não cita $development." }
    [IO.File]::WriteAllText($index, $page.Replace($development, "/assets/$Version/salve_web.js"), $utf8)
    # O worker de criptografia das chamadas é carregado pelo endereço fixo salve_calls::E2EE_WORKER_URL.
    $worker = Join-Path $root 'crates\salve-calls\js\dist\e2ee-worker.mjs'
    Copy-Item -LiteralPath $worker -Destination (Join-Path $webOut 'salve-e2ee-worker.mjs')
    Copy-Licenses $webOut
}

function Build-Windows([string]$PublicUrl) {
    $env:SALVE_PUBLIC_URL = $PublicUrl   # página informada no registro OAuth
    $env:SALVE_UPDATE_URL = "$PublicUrl/releases"
    $env:SALVE_UPDATE_PUBKEY = (Read-Utf8 $publicKeyFile).Trim()
    try {
        Invoke-Native 'compilação Windows' { cargo build --release --package salve-desktop }
    }
    finally { Remove-Item Env:SALVE_PUBLIC_URL, Env:SALVE_UPDATE_URL, Env:SALVE_UPDATE_PUBKEY }
    Reset-Directory $appOut
    Copy-Item -LiteralPath (Join-Path $target 'release\salve.exe') -Destination $appOut
    Copy-Licenses $appOut
}

function New-Installer([string]$Version) {
    New-Item -ItemType Directory -Force -Path $releases | Out-Null
    $feed = Join-Path $releases "releases.$channel.json"
    Invoke-Xtask check-version --version $Version --feed $feed
    Invoke-Native 'vpk pack' {
        & $script:vpkExe pack --packId $appId --packVersion $Version --packDir $appOut --mainExe salve.exe --packTitle Salve --packAuthors Salve --icon (Join-Path $root 'design\marca\salve.ico') --channel $channel --runtime win-x64 --outputDir $releases
    }
    Invoke-Xtask sign --key $keyFile --feed $feed --app $appId --channel $channel --pubkey $publicKeyFile
    # Registra quem assinou, para uma chave trocada não passar despercebida. O prune não publica este arquivo.
    Copy-Item -LiteralPath $publicKeyFile -Destination $releasesKeyFile
}

function New-ImageContext {
    Reset-Directory $context
    # A imagem compila só o servidor: o workspace dela tem um único membro.
    $manifest = Read-Utf8 (Join-Path $root 'Cargo.toml')
    $members = New-Object regex '(?m)^members\s*=\s*\[[^\]]*\]'
    if (-not $members.IsMatch($manifest)) { throw 'Não achei members no Cargo.toml.' }
    $manifest = $members.Replace($manifest, 'members = ["services/site"]', 1)
    $manifest = [regex]::Replace($manifest, '(?ms)^\[patch\.[^\]]*\].*?(?=^\[|\z)', '')
    [IO.File]::WriteAllText((Join-Path $context 'Cargo.toml'), $manifest, $utf8)
    Copy-Item -LiteralPath (Join-Path $root 'Cargo.lock') -Destination $context
    $site = Join-Path $context 'services\site'
    New-Item -ItemType Directory -Force -Path $site | Out-Null
    Copy-Item -LiteralPath (Join-Path $root 'services\site\Cargo.toml') -Destination $site
    Copy-Item -LiteralPath (Join-Path $root 'services\site\src') -Destination $site -Recurse
    Copy-Item -LiteralPath $webOut -Destination (Join-Path $context 'web') -Recurse
    Invoke-Xtask compress (Join-Path $context 'web')
    Invoke-Xtask prune $releases --out (Join-Path $context 'releases') --channel $channel
}

function Get-FreePort {
    $listener = New-Object Net.Sockets.TcpListener ([Net.IPAddress]::Loopback), 0
    $listener.Start()
    $port = $listener.LocalEndpoint.Port
    $listener.Stop()
    $port
}

function Get-Response([string]$Url, [string[]]$Options = @()) {
    $result = Get-NativeResult { curl.exe --silent --show-error --max-time 30 --include @Options $Url }
    if ($result.Code -ne 0) { throw "Sem resposta de $($Url): $($result.Text)" }
    $result.Text
}

function Assert-Match([string]$Text, [string]$Pattern, [string]$What) {
    if ($Text -notmatch $Pattern) {
        throw "Teste da imagem falhou: $What.`n$($Text.Substring(0, [Math]::Min(600, $Text.Length)))"
    }
}

function Test-Image([string]$Image, [string]$Version) {
    $name = "salve-dev-site-smoke-$PID"
    $port = Get-FreePort
    try {
        Invoke-Native 'wslc run' { wslc run -d --name $name -p "127.0.0.1:$($port):8080" $Image | Out-Null }
        $base = "http://127.0.0.1:$port"
        $deadline = (Get-Date).AddSeconds(40)
        do {
            Start-Sleep -Milliseconds 500
            $health = Get-NativeResult { curl.exe --silent --max-time 2 "$base/healthz" }
        } while ($health.Text -ne 'ok' -and (Get-Date) -lt $deadline)
        if ($health.Text -ne 'ok') {
            $log = (Get-NativeResult { wslc logs $name }).Text
            throw "A imagem não respondeu em /healthz.`n$log"
        }

        $index = Get-Response "$base/"
        Assert-Match $index '(?i)cache-control: no-store' 'o index.html não sai com no-store'
        Assert-Match $index '(?i)content-security-policy:' 'falta a CSP'
        Assert-Match (Get-Response "$base/sala/!a:matrix.org") '^HTTP/1\.1 200' 'rota do aplicativo com ponto'
        $wasm = Get-Response "$base/assets/$Version/salve_web_bg.wasm" '--head'
        Assert-Match $wasm '(?i)content-type: application/wasm' 'tipo do wasm'
        $worker = Get-Response "$base/salve-e2ee-worker.mjs" '--head'
        Assert-Match $worker '(?i)content-type: (text|application)/javascript' 'worker de criptografia das chamadas'
        $feed = Get-Response "$base/releases/releases.$channel.json"
        Assert-Match $feed ([regex]::Escape($Version)) 'o feed não contém a versão nova'
        Assert-Match (Get-Response "$base/releases/releases.$channel.json.minisig" '--head') '^HTTP/1\.1 200' 'assinatura do feed'
        $download = Get-Response "$base/download/windows" '--head'
        Assert-Match $download "(?i)location: /releases/$appId-$channel-Setup\.exe" 'redirecionamento do instalador'
        $range = Get-Response "$base/releases/$appId-$channel-Setup.exe" '--range', '0-1', '--output', 'NUL', '--dump-header', '-'
        Assert-Match $range '^HTTP/1\.1 206' 'download parcial do instalador'
        Write-Host 'Imagem aprovada.' -ForegroundColor Green
    }
    finally {
        $removed = Get-NativeResult { wslc rm -f $name }
        if ($removed.Code -ne 0) { Write-Alert "não removi o contêiner $($name): $($removed.Text)" }
    }
}

$originals = @{}
$newKey = $false
$code = 1
$started = Get-Date
Push-Location $root
try {
    Write-Step 'Conferindo o ambiente'
    $settings = Read-ReleaseSettings
    Assert-Environment $settings
    $commit = Get-SourceState

    Write-Step 'Preparando ferramentas'
    Install-Tools

    if ($SkipTests) { Write-Alert 'testes pulados (-SkipTests).' }
    else {
        Write-Step 'Testando'
        Invoke-Tests
    }

    $now = [DateTime]::UtcNow
    # SemVer sem zeros à esquerda, sempre crescente: ano.(mês*100+dia).(hora*100+minuto), em UTC.
    $version = '{0}.{1}.{2}' -f $now.Year, ($now.Month * 100 + $now.Day), ($now.Hour * 100 + $now.Minute)
    $tag = '{0}-{1}' -f $now.ToString('yyyy.MM.dd-HHmm', [Globalization.CultureInfo]::InvariantCulture), $commit
    $image = "$($settings.SALVE_IMAGE):$tag"
    $latest = "$($settings.SALVE_IMAGE):latest"
    Write-Host "Versão $version, imagem $image"
    Set-WorkspaceVersion $version

    Write-Step 'Buscando a última publicação'
    Restore-PublishedRelease $settings.SALVE_PUBLIC_URL
    Initialize-SigningKey $settings.SALVE_IMAGE

    Write-Step 'Compilando a versão Web'
    Build-Web $version

    Write-Step 'Compilando a versão Windows'
    Build-Windows $settings.SALVE_PUBLIC_URL

    Write-Step 'Gerando o instalador e o feed assinado'
    New-Installer $version

    Write-Step 'Montando a imagem'
    New-ImageContext
    Invoke-Native 'wslc build' {
        wslc build -f (Join-Path $root 'deploy\Dockerfile') -t $image -t $latest $context
    }

    Write-Step 'Testando a imagem'
    Test-Image $image $version

    if ($NoPush) {
        Write-Step "Pronto, sem envio (-NoPush): $image"
    }
    else {
        Write-Step 'Enviando ao registry'
        Invoke-Native "push de $image" { wslc push $image }
        Invoke-Native "push de $latest" { wslc push $latest }
        Write-Step "Publicado: $image"
    }
    Write-Host ('Instalador: {0}' -f (Join-Path $releases "$appId-$channel-Setup.exe"))
    Write-Host ('Tempo total: {0:hh\:mm\:ss}' -f ((Get-Date) - $started))
    if ($newKey) { Write-KeyWarning }
    $code = 0
}
catch {
    Write-Host "`nERRO: $($_.Exception.Message)" -ForegroundColor Red
}
finally {
    foreach ($path in @($originals.Keys)) { [IO.File]::WriteAllBytes($path, $originals[$path]) }
    Pop-Location
}
exit $code
