# Development

Use the repository root as your working directory. The examples use PowerShell. The app runs entirely on the client and talks to a Matrix homeserver. You can build it, explore the demo and run the default tests without a Matrix account.

## Choose what to install

| Goal | Requirements | Setup |
| --- | --- | --- |
| Offline UI demo | Stable Rust with a native Windows MSVC toolchain and Windows SDK | No additional setup |
| Windows client | Same, plus the pinned libwebrtc build | `./scripts/setup.ps1` |
| Web client only | Stable Rust via rustup and PowerShell. The first build compiles the matching wasm-bindgen CLI | `./scripts/setup.ps1 -WebOnly` |
| Windows and Web | Both toolchains above | `./scripts/setup.ps1 -Web` |
| Local release check | Windows prerequisites | `./scripts/setup.ps1` |
| Browser and integration tests | See [the test lab](../infra/dev/README.md) | `npm ci --prefix crates/salve-calls/tests/interop` |

The workspace requires Rust 1.101 or newer, as declared in [Cargo.toml](../Cargo.toml). The release profile uses [Cargo path trimming](https://doc.rust-lang.org/cargo/reference/profiles.html#trim-paths). Use the current stable compiler and commit [Cargo.lock](../Cargo.lock) with dependency changes. The native client targets x86-64 Windows. Windows scripts work with Windows PowerShell 5.1 or PowerShell 7. On Linux use `pwsh` for the Web scripts.

The setup script puts downloads under `.tools`. It checks the SHA-256 of the native archives, reads CLI versions from the lockfile and reuses existing tools. If Windows blocks a local script, review its contents first. You can launch a single process with `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/setup.ps1`.

## Run the app

```powershell
cargo run --locked -p salve-ui --example demo
cargo run --locked -p salve-ui --example demo -- watch light en
cargo run --locked -p salve-desktop
```

The demo has simulated events. See the [UI scenarios](../crates/salve-ui/README.md). A development build of the real desktop app disables updates. It normally uses `%APPDATA%\Salve`. To keep a development account separate, run the following in a separate terminal.

```powershell
$env:SALVE_HOME = Join-Path $env:TEMP "salve-dev-a"
cargo run --locked -p salve-desktop
```

Each data directory has a separate instance lock. Never share an active data directory between two processes or post its contents. Startup registration is disabled for a custom home.

Review the installer window without installing anything by rendering its frames to an existing directory. After changing the brand SVGs, regenerate the PNG and ICO files with the second command.

```powershell
$env:SALVE_SETUP_PNG = New-Item -ItemType Directory -Force target/setup-frames; cargo test --locked -p salve-setup scene
cargo run --locked -p xtask --features icons -- icons
```

## Build and serve the Web client

```powershell
./scripts/web.ps1 -Pages
python -m http.server 8080 --bind 127.0.0.1 --directory dist/pages
```

Open [the landing page](http://127.0.0.1:8080/) or [the client](http://127.0.0.1:8080/web/). Any static HTTP server that serves `.wasm` as `application/wasm` and `.mjs` as JavaScript works. Keep the trailing slash on directory URLs. Serve the `.wasm.gz` sidecar as an ordinary gzip file. The app decompresses that file while loading and falls back to the plain module in older browsers. Keep both files in a deployment. The offline worker caches only the selected variant. Rebuilding replaces only the generated `dist/pages` directory.

Use `./scripts/web.ps1` without `-Pages` for a local lab or a dedicated origin where password login is appropriate. The Pages build limits authentication to browser-based provider login and removes insecure lab endpoints from the content security policy. A Web build contains the application, the OAuth return page, the media encryption worker, local art and the licenses. No runtime environment file is required.

## Run checks

```powershell
cargo fmt --all --check
cargo check --locked --workspace --all-targets
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo test --locked -p salve-ui --example demo --features driver
cargo clippy --locked -p salve-web --target wasm32-unknown-unknown --features pages -- -D warnings
```

After building the Pages bundle, check the landing page and WebAssembly startup using Edge and Node.js. The site checks include 1.25× desktop scaling, a 3× phone, and rotation in both directions.

```powershell
npm ci --prefix crates/salve-calls/tests/interop
node scripts/test-site.mjs
node scripts/test-voice.mjs
```

Run `node scripts/test-offline.mjs` on either Web build to exercise offline startup, cache isolation and staged updates under a project subpath. With the [local lab](../infra/dev/README.md) and a development build, `node scripts/test-client.mjs --devices-only` creates and revokes a disposable session. Use `--touch-only` to check sign-in, long presses, scrolling, swipe replies and draft restoration at 2× density. Use `--filters-only` to check the microphone preferences and a voice note after a reload, `--talk-only` to test push to talk, `--offline-only` to exercise an authenticated page across a simulated network loss, or `--all` to run the full browser suite.

The [isolated Windows test](../infra/dev/README.md#isolated-windows-ui) runs the native binary twice and checks sign-in, read receipts, messages and a restored draft against the same lab. Add `--profile` to `node scripts/test-desktop.mjs` to check the profile editor and Busy. Run `node scripts/test-community.mjs` with the same driver to exercise the Windows channel panels, tag confirmation and the bird shortcut back to direct chats. Use `node scripts/test-client.mjs --profile-only` for the browser editor and `--recognition-only` for the difference between a community card and a global link. The [profile and presence checks](profile-presence-validation.md) use a separate loopback provider for optional features, device trust and traffic measurements.

Set `SALVE_SCREENSHOTS=1` to capture the test pages under `target`. Set `BROWSER_CHANNEL` to an installed Playwright Chromium channel if needed. Use [the lab guide](../infra/dev/README.md) to test messages, OAuth, recovery, calls and screen sharing. It also describes how to run the actual WebAssembly client with synthetic microphone input and phone-sized touch interactions against disposable Matrix accounts. Some tests deliberately need a real Windows desktop or media devices. Select them individually.

## GitHub Actions

Pushes to the default branch and pull requests run checks based on the files that changed. A README edit starts no builds. Superseded checks on the same branch or pull request are canceled.

| Change | Checks |
| --- | --- |
| Desktop, native media, installer or updater | [Windows](../.github/workflows/ci.yml) |
| Web client, landing page or its previews | [Web](../.github/workflows/pages.yml) |
| Shared Rust code, bundled art or the lockfile | Windows and Web |
| New or translated locale | [Translations](../.github/workflows/translations.yml) |
| Reference catalog or catalog generator | Translations, Windows and Web |

Windows CI uses [a test-only profile override](../.github/ci.toml) to skip dependency optimizations and debug symbols. The test job adds [its own settings](../.github/ci-tests.toml) for a faster linker. To reproduce its tests, run `./scripts/test-ci.ps1`. It skips linking the integration suites where every test needs the lab. Clippy still compiles them. Normal local builds and release profiles keep their existing settings. The Windows checks run in parallel jobs, and each job caches its compiled dependencies separately. Only the default branch saves caches. Pull requests can restore them.

The Web workflow runs lints and voice tests beside the bundle build and requires both before deploying. Pull requests build the client [without link-time optimization](../.github/web-quick.toml), and pushes to the default branch build and test the optimized client that is published. It also keeps a tested copy of the public browser client. When the build inputs match, it assembles the current site and runs the browser tests again without recompiling Rust. Keep the [input list](../.github/actions/web-client-key/action.yml) up to date with any new files the compiler or bundler reads. See [publishing](releases.md#publish-and-validate) before running the Web workflow manually.

## Optional compiler cache

Cargo reuses completed work under `target`. If you have [sccache](https://github.com/mozilla/sccache) installed, you can share dependency builds across checkouts and use half of your logical processors during this terminal session.

```powershell
$env:RUSTC_WRAPPER = "sccache"
$env:CARGO_BUILD_JOBS = [string][Math]::Max(1, [Math]::Floor([Environment]::ProcessorCount / 2))
cargo build --locked -p salve-desktop
sccache --show-stats
```

Cache settings are local to each contributor. On Windows, if Cargo repeats a connection error for `sccache ... rustc.exe -vV`, check `sccache --show-stats` and run `sccache (rustup which rustc) -vV` from the same terminal. If either fails, restore access to the local daemon first.

If both checks succeed and Cargo still repeats the old failure, close active builds and remove only the cached compiler probe with `Remove-Item -LiteralPath .\target\.rustc_info.json` in the workspace root. Use the configured target directory if you changed it. Retry `cargo run --locked -p salve-desktop`. Cargo regenerates the compiler metadata while keeping the compiled dependencies and sccache enabled.

## Related guides

- [Architecture](architecture.md) explains how the UI and Matrix SDK interact.
- [Translations](translations.md) describes the catalog checks and UI language picker.
- [Releases](releases.md) covers the static site, Windows installer and update signatures.
