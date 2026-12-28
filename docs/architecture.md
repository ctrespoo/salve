# Architecture

Salve is a Rust workspace. The Windows executable and the WebAssembly bundle each connect directly to Matrix. The landing page consists of static files. There is no Salve API endpoint, account database or relay.

```text
               Windows / Web
           apps/desktop    apps/web
                 |            |
                 +------+-----+
                        |
          salve-ui  <-------  salve-i18n
              |
          salve-api  <------  salve-core  <---->  Matrix homeserver
              ^                  |
              |               salve-calls  <---->  MatrixRTC media service
        salve-update
         (Windows)
```

## Workspace map

| Location | Responsibility |
| --- | --- |
| [salve-api](../crates/salve-api/src) | Shared commands, events, data and platform traits. No SDK or GPUI types cross this boundary. |
| [salve-core](../crates/salve-core) | Account lifecycle, Matrix synchronization, room management, encryption, chat, receipts, poll events, media access and call signaling. |
| [salve-calls](../crates/salve-calls) | Windows capture, playback and WebRTC. The Web version delegates to the bundled LiveKit client and its encryption worker. |
| [salve-ui](../crates/salve-ui) | GPUI rendering and interaction. The demo backend can exercise the same views without connecting to Matrix. |
| [salve-i18n](../crates/salve-i18n) | Validated locale catalogs, language selection, localized dates and verification symbols. |
| [salve-update](../crates/salve-update) | Update checks, signature verification and package downloads on installed Windows clients. |
| [salve-package](../crates/salve-package) | Windows package format and installation layout shared by the installer, updater and release tools. |
| [setup](../apps/setup) | Windows installer, update helper and uninstaller. |
| [desktop](../apps/desktop) | Window, instance lock, OS notifications, background mode, preferences, local files, voice messages and process lifecycle. |
| [web](../apps/web) | WebAssembly startup, media devices, notifications, browser storage and OAuth callback. |
| [site](../apps/site) | Bilingual static landing page, product tour and privacy summary. |
| [design](../design) | Brand, illustrations, type, icons, demo media and previews. |
| [scripts](../scripts) and [xtask](../xtask) | Tool setup, bundling, release checks, offline signing and test helpers. |
| [infra/dev](../infra/dev) | Disposable local test services and fixtures. These are excluded from client builds. |

## A request from click to screen

The UI sends a typed `Command` through `Backend`. The actor dispatches it to the current session. Each accepted request completes with `Event::Finished` and a request ID. Room, timeline and call changes also arrive as events, including changes initiated on another device. Treat those snapshots as authoritative. A successful command can arrive before the remote change is visible.

The desktop uses a dedicated core thread. The Web client runs on the page's main thread without requiring a shared WebAssembly memory buffer. `Platform` supplies local operations such as preferences, file selection, clipboard, audio, notifications and updates. Keep OS-specific handles out of shared message data.

For a new feature, add a typed command or model in `salve-api`, handle it in `salve-core` and the demo service, then wire up UI and localization. Include unsupported-provider and error states. Exercise the interaction with a second local account if it affects another device.

## Chat and spaces

The Matrix SDK synchronizes membership, room state, timelines, profiles and receipt events. A direct conversation is a room associated with a Matrix ID. A community is a Space with child rooms and optional nested categories. The UI derives available actions from room permissions. Creating channels or changing several rooms can partially succeed, so the client reports incomplete operations.

The send queue provides local echoes for text, attachments, voice messages and poll starts. Live ballots and poll closure target the active poll and are sent online. Message search walks paginated history on the client, including locally decrypted events. Search results depend on the history and keys available to that account.

A cross-room search is scoped to the active Matrix session. `FindRequest::Start` receives a list of eligible rooms and a source. Each step checks up to four rooms, rotates unfinished rooms to the back and returns a continuation ID. `Next` consumes that ID. Closing the finder cancels the request and releases the history positions. The UI also drops completion events that belong to an old query. The [local tests](../infra/dev/README.md) cover edits, encrypted history and navigation without marking unopened chats read.

The thread list uses Matrix's room threads endpoint. The client resolves previews locally and can open a thread outside the current timeline. The thread panel and the main conversation have separate drafts and read positions.

Only the focused conversation at the live end advances its automatic read marker. A visible event ID bounds the receipt. A compatible Salve device can acknowledge receipt of a direct message separately over encrypted Matrix device messages. See [privacy and interoperability](privacy.md) for settings, semantics and failure cases.

## Voice, video and screen sharing

Matrix handles membership, authorization and call key exchange. Media travels over WebRTC through the provider's compatible LiveKit selective forwarding unit (SFU). Removing that component would remove the current multi-party media path. Text chat remains available independently. The Windows client uses the Rust LiveKit SDK and native capture. The Web bundle uses `wasm-bindgen` to reach browser APIs and its JavaScript media bridge.

The [audio engine](../crates/salve-calls/README.md) detects activity in microphone audio on the device. A short hold keeps the light steady between syllables. The call actor uses the SFU speaker list only when a track has no local measurement. The device's echo cancellation and noise suppression settings travel separately from microphone on/off commands.

On Windows, local screen preview reads a recent frame from the capture pipeline. It does not subscribe to a second network stream. Frame conversion can pause when the preview is hidden. A remote stream is selected explicitly from the call or the channel list.

## Build and distribution

The Windows installer and its packaging are part of this workspace. A Web build needs a `wasm-bindgen` CLI version matching the lockfile. See [development](development.md) and [releases](releases.md).

The native mobile plan is documented in [product direction](product.md). Shared Rust contracts allow reuse of session logic. A platform still needs working input, rendering, audio, camera, capture permissions and system integration.
