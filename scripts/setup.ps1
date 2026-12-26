#Requires -Version 5.1
<#
.SYNOPSIS
Prepara a máquina para compilar o Salve. Pode ser repetido: só faz o que falta.

.DESCRIPTION
Baixa o libwebrtc pré-compilado (conferido por SHA-256) para .tools\webrtc, um caminho curto por
causa do MAX_PATH do compilador da Microsoft, instala o alvo wasm, o wasm-bindgen-cli na mesma
versão do Cargo.lock e o vpk (empacotador da atualização do Windows).

.PARAMETER ToolsDir
Onde instalar. O .cargo\config.toml espera o padrão, .tools.

.PARAMETER WithSfu
Também baixa o livekit-server usado pelo teste de interoperabilidade das chamadas.
#>
[CmdletBinding()]
param(
    [string]$ToolsDir,
    [switch]$WithSfu
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2.0

$root = Split-Path -Parent $PSScriptRoot
if (-not $ToolsDir) { $ToolsDir = Join-Path $root '.tools' }

# Tem de acompanhar a versão do webrtc-sys no Cargo.lock (constante WEBRTC_TAG do webrtc-sys-build).
$webrtcTag = 'webrtc-a6e4448'
$webrtcUrl = "https://github.com/livekit/rust-sdks/releases/download/$webrtcTag/webrtc-win-x64-release.zip"
$webrtcSha = '464c2aff2ff84f78e08c205a21cff82ef093a2532cf0bd800bb34347a0f0360c'
$sfuUrl = 'https://github.com/livekit/livekit/releases/download/v1.14.1/livekit_1.14.1_windows_amd64.zip'
$sfuSha = 'e97e314cde8907ed0a99aebca43f569f9e1ddb0a04e995c37bd04c4acf202734'

function Write-Step([string]$Text) { Write-Host "==> $Text" -ForegroundColor Cyan }

# Programas nativos escrevem progresso em stderr; quem decide se houve falha é o código de saída.
function Invoke-Native([string]$What, [scriptblock]$Command) {
    $ErrorActionPreference = 'Continue'
    & $Command
    if ($LASTEXITCODE -ne 0) { throw "$What falhou (código $LASTEXITCODE)." }
}

function Get-LockedVersion([string]$Crate, [string]$Fallback) {
    $lock = [IO.File]::ReadAllText((Join-Path $root 'Cargo.lock'))
    $pattern = 'name = "' + [regex]::Escape($Crate) + '"\r?\nversion = "([^"]+)"'
    if ($lock -match $pattern) { return $Matches[1] }
    if ($Fallback) { return $Fallback }
    throw "A dependência $Crate não está no Cargo.lock."
}

# Baixa um zip, confere o SHA-256 e o extrai em uma pasta nova.
function Expand-Verified([string]$Url, [string]$Sha256, [string]$Destination) {
    $zip = "$Destination.zip"
    Invoke-Native "download de $Url" { curl.exe --fail --location --silent --show-error --retry 3 --output $zip $Url }
    $actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash
    if ($actual -ne $Sha256) {
        Remove-Item -LiteralPath $zip -Force
        throw "SHA-256 inesperado em $Url. Esperado $Sha256, recebido $actual."
    }
    if (Test-Path -LiteralPath $Destination) { Remove-Item -LiteralPath $Destination -Recurse -Force }
    New-Item -ItemType Directory -Force -Path $Destination | Out-Null
    # O tar do Windows (bsdtar) lê zip e é muito mais rápido que o Expand-Archive.
    Invoke-Native 'extração' { & "$env:SystemRoot\System32\tar.exe" -xf $zip -C $Destination }
    Remove-Item -LiteralPath $zip -Force
}

foreach ($name in 'cargo', 'rustup', 'curl.exe') {
    if (-not (Get-Command $name -ErrorAction SilentlyContinue)) { throw "Programa não encontrado: $name" }
}
if (-not (Get-Command sccache -ErrorAction SilentlyContinue)) {
    Write-Step 'sccache'
    # O .cargo\config.toml já pede o sccache, que ainda não existe.
    Invoke-Native 'instalação do sccache' {
        cargo install sccache --locked --config "build.rustc-wrapper=''"
    }
}
New-Item -ItemType Directory -Force -Path $ToolsDir | Out-Null

$webrtc = Join-Path $ToolsDir 'webrtc'
$marker = Join-Path $webrtc '.salve-sha256'
$installed = (Test-Path -LiteralPath (Join-Path $webrtc 'lib\webrtc.lib')) -and
    (Test-Path -LiteralPath $marker) -and
    ((Get-Content -LiteralPath $marker -TotalCount 1) -eq $webrtcSha)
if (-not $installed) {
    Write-Step "libwebrtc ($webrtcTag)"
    $staging = Join-Path $ToolsDir 'w'
    Expand-Verified $webrtcUrl $webrtcSha $staging
    if (Test-Path -LiteralPath $webrtc) { Remove-Item -LiteralPath $webrtc -Recurse -Force }
    Move-Item -LiteralPath (Join-Path $staging 'win-x64-release') -Destination $webrtc
    Remove-Item -LiteralPath $staging -Recurse -Force
    Set-Content -LiteralPath $marker -Value $webrtcSha -Encoding ASCII
}

$targets = & rustup target list --installed
if ($targets -notcontains 'wasm32-unknown-unknown') {
    Write-Step 'alvo wasm32-unknown-unknown'
    Invoke-Native 'rustup target add' { rustup target add wasm32-unknown-unknown }
}

$bindgen = Get-LockedVersion 'wasm-bindgen'
$bindgenRoot = Join-Path $ToolsDir "wasm-bindgen-$bindgen"
if (-not (Test-Path -LiteralPath (Join-Path $bindgenRoot 'bin\wasm-bindgen.exe'))) {
    Write-Step "wasm-bindgen-cli $bindgen"
    Invoke-Native 'instalação do wasm-bindgen' {
        cargo install wasm-bindgen-cli --version $bindgen --locked --root $bindgenRoot
    }
}

# A ferramenta precisa ter a mesma versão da biblioteca velopack do aplicativo.
$velopack = Get-LockedVersion 'velopack' '1.2.161'
$vpkRoot = Join-Path $ToolsDir "vpk-$velopack"
if (-not (Test-Path -LiteralPath (Join-Path $vpkRoot 'vpk.exe'))) {
    if (-not (Get-Command dotnet -ErrorAction SilentlyContinue)) {
        throw 'O vpk precisa do .NET SDK (dotnet). Instale-o e rode este script de novo.'
    }
    Write-Step "vpk $velopack"
    Invoke-Native 'instalação do vpk' { dotnet tool install vpk --version $velopack --tool-path $vpkRoot }
}

if ($WithSfu) {
    $sfu = Join-Path $ToolsDir 'livekit'
    if (-not (Test-Path -LiteralPath (Join-Path $sfu 'livekit-server.exe'))) {
        Write-Step 'livekit-server (somente para testes)'
        Expand-Verified $sfuUrl $sfuSha $sfu
    }
}

Write-Step "pronto: $ToolsDir"
