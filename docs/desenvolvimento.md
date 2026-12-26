# Desenvolvimento

## Preparação

Precisa de Windows com as ferramentas de compilação do Visual Studio (MSVC), Rust estável pelo
`rustup` (1.101 ou mais novo) e, para empacotar, o .NET SDK.

```powershell
powershell -ExecutionPolicy Bypass -File scripts\setup.ps1
```

As dependências compiladas ficam no cache do `sccache`, que o script instala se faltar. O padrão é
10 GB em `%LOCALAPPDATA%\Mozilla\sccache`; mude com `SCCACHE_CACHE_SIZE` e `SCCACHE_DIR`.

O script baixa o libwebrtc para `.tools\webrtc` e instala o alvo wasm, o `wasm-bindgen` e o `vpk`
nas versões do `Cargo.lock`. Sem o libwebrtc o aplicativo para Windows não compila.

## Windows

```powershell
cargo run -p salve-desktop
```

A atualização automática fica desligada nas compilações de desenvolvimento.

- `SALVE_HOME=<pasta>` usa outra pasta de dados e permite abrir uma segunda conta ao lado.
- Sem `SALVE_HOME`, os dados ficam em `%APPDATA%\Salve`.
- Só a interface, sem contas: `cargo run -p salve-ui --example demo` (veja
  [crates/salve-ui](../crates/salve-ui/README.md)).

## Web

Monte uma pasta em `dist\web-dev` e sirva com o próprio servidor do site.

```powershell
$env:CARGO_PROFILE_RELEASE_STRIP = 'false'
cargo build --release -p salve-web --target wasm32-unknown-unknown
New-Item -ItemType Directory -Force dist\web-dev | Out-Null
Copy-Item apps\web\static\* dist\web-dev -Recurse -Force
Copy-Item crates\salve-calls\js\dist\e2ee-worker.mjs dist\web-dev\salve-e2ee-worker.mjs
$bindgen = Get-ChildItem .tools\wasm-bindgen-*\bin\wasm-bindgen.exe | Select-Object -Last 1
& $bindgen --target web --no-typescript --out-dir dist\web-dev\pkg target\wasm32-unknown-unknown\release\salve_web.wasm

$env:SALVE_WEB_DIR = 'dist\web-dev'
$env:SALVE_RELEASES_DIR = 'dist\releases'
cargo run -p salve-site
```

Abra <http://localhost:8080>. Microfone, câmera, tela e área de transferência exigem `https` ou
`localhost`. Alguns provedores Matrix recusam o login pelo navegador a partir de um endereço que
não seja `https`.

A ponte com o LiveKit (`crates/salve-calls/js`) é versionada já empacotada. Depois de mudar
`bridge.js`, rode `bun build.js` nessa pasta.

## Servidor do site

| Variável | Padrão | Uso |
| --- | --- | --- |
| `SALVE_PORT` | `8080` | Porta. |
| `SALVE_WEB_DIR` | `/srv/web` | Aplicativo Web. |
| `SALVE_RELEASES_DIR` | `/srv/releases` | Instalador e feed, publicados em `/releases/`. |
| `SALVE_CSP_CONNECT_EXTRA` | vazio | Origens a mais em `connect-src`, como um homeserver local em `http://`. |

## Verificações

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p salve-web --target wasm32-unknown-unknown -- -D warnings
cargo test --workspace
```
