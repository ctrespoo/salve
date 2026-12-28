<p align="center">
  <img src="design/brand/te.png" width="270" alt="Tê, the great kiskadee, calling from a tiled roof with wings spread">
</p>

<h1 align="center">Salve</h1>
<p align="center"><strong>Alpha</strong> · No stable release yet</p>
<p align="center">
  <a href="https://ctrespoo.github.io/salve/">Website</a> ·
  <a href="https://ctrespoo.github.io/salve/web/">Open in your browser</a> ·
  <a href="CONTRIBUTING.md">Contribute</a>
</p>

Salve is an open-source [Matrix](https://matrix.org/) client for Windows and the Web. It supports direct messages, group chats, voice notes, Matrix Spaces, calls and screen sharing. Both targets share a Rust core and a GPUI interface.

> [!WARNING]
> Microsoft Defender has quarantined the Windows installer for v2026.1228.1. The detection is under investigation. Please avoid running that installer and keep your security protections enabled.

![Salve running a direct chat with a voice note, photo and reply](design/previews/chat-en.png)

## Build from source

Run commands from the repository root with stable Rust and PowerShell. Keep the workspace lockfile in place. See the [development guide](docs/development.md) for prerequisites, optional tools and platform-specific troubleshooting.

### Windows

Install the MSVC C++ build tools and a Windows SDK. The setup script downloads the pinned WebRTC library into `.tools/` and checks its SHA-256.

```powershell
./scripts/setup.ps1
cargo run --locked -p salve-desktop
```

To work on the UI without signing in or running a homeserver, start the [demo](crates/salve-ui/README.md) with fictional accounts and local media.

```powershell
cargo run --locked -p salve-ui --example demo -- en
```

### Web

The build script installs the WebAssembly toolchain and bundles the static site. Serve `dist/pages/` on localhost or a dedicated HTTPS origin. The client is under `/web/`.

```powershell
./scripts/web.ps1 -Pages
python -m http.server 8080 --bind 127.0.0.1 --directory dist/pages
```

Open [the local client](http://127.0.0.1:8080/web/). The Pages build delegates sign-in to the account provider. For a local homeserver with password authentication, omit `-Pages` and follow the [integration guide](infra/dev/README.md).

## Architecture

Salve connects directly to a Matrix homeserver with sliding sync. Calls use the provider’s MatrixRTC infrastructure and a LiveKit SFU. Messaging works independently of the calling service. The site and browser application are static files.

| Component | Responsibility |
| --- | --- |
| [Desktop](apps/desktop/) and [Web](apps/web/) | Application startup, storage, permissions, media devices and OS integration |
| [salve-api](crates/salve-api/) | Commands, events and platform interfaces |
| [salve-core](crates/salve-core/) | Matrix sessions, sync, encryption, rooms, timelines and call signaling |
| [salve-calls](crates/salve-calls/) | Real-time media, screen capture, playback and audio processing |
| [salve-ui](crates/salve-ui/) and [salve-i18n](crates/salve-i18n/) | Shared GPUI views, interaction and locale catalogs |
| [salve-update](crates/salve-update/) and [xtask](xtask/) | Windows updates, signing and package verification |

The [architecture guide](docs/architecture.md) traces commands from the UI through the Matrix SDK. [Privacy and interoperability](docs/privacy.md) covers storage, encryption, device delivery acknowledgments and public read receipts.

## Tests and contributions

On a configured Windows checkout, run the workspace checks before opening a pull request.

```powershell
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

See [Contributing](CONTRIBUTING.md) for targeted tests, the [local lab](infra/dev/README.md) for integration fixtures and [Releases](docs/releases.md) for distribution and verification. Report sensitive issues through the [security policy](SECURITY.md).

[Product direction](docs/product.md) · [Design](design/README.md) · [Translations](docs/translations.md) · [Code of conduct](CODE_OF_CONDUCT.md)

## License

Salve is distributed under the [MIT License](LICENSE). Bundled dependencies and assets retain their own [licenses and notices](THIRD_PARTY.md).
