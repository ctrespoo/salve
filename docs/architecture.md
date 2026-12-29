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

Only the focused conversation at the live end advances its automatic read marker. A visible event ID bounds the receipt. The inbox classifies Space channels before direct chats. A public read requires a confirmed direct partner, current eligible membership and the sending preference. Other rooms use private receipts, including manual and threaded reads. Each open timeline tracks at most one direct reader. Verification requests stay in the SDK verification flow and are excluded from messages, previews, search and notifications. A compatible Salve device can acknowledge receipt of a direct message separately over encrypted Matrix device messages. See [privacy and interoperability](privacy.md) for settings, semantics and failure cases.

## Profile and presence extensions

The public profile uses the versioned `io.github.ctrespoo.salve.profile` field. Saving re-reads it to merge unknown keys. A separate copy lives in the account's local SDK state store. Only recognized fields from that copy can enter an encrypted `profile.snapshot`. Its matching `profile.request` is sent on an open card with no public style. A response never opens an interest window.

The UI keeps at most 12 public styles for up to five minutes per session. A saved public style updates the preview immediately. During the first 45 seconds the account owner can reopen it without fetching their own profile. Other cards still refresh identity, presence and shared rooms. The UI shows a neutral cover until it has an image or a known built-in style.

A card or editor can hold one decoded banner and one GIF photo. Only published public media is reusable for up to 45 seconds after closing. The core accepts only Matrix media references, uses the authenticated media route on the configured provider, refuses redirects and stops streaming at 1 MiB or 12 seconds. Up to two operations can run per session. JPEG and PNG banners are still. GIFs have up to 36 frames. Each image is limited to 768 pixels per side and 8 MiB of retained pixels. Windows decodes on the blocking pool. Web yields between animation frames. GPUI reuses these buffers and releases textures on eviction. Only the visible portion of the active card schedules animation. Lists continue to use ordinary avatar thumbnails.

The UI sends foreground and direct-room interest through `SocialFocus`. A session task owns expiring queries and observers. It reuses the contact and ignore snapshots, checks the live two-person room and reads membership from the SDK store without syncing member lists. On a fresh sign-in, a direct-room summary can arrive before the other person's membership. Until the store confirms their join, the task consumes no request window or send budget and leaves a new card unvisited. An existing member-list or timeline load for a focused room wakes the task to recheck access. The SDK encrypts custom ToDevice content with its identity-based sharing policy. No to-device payload can declare a sender or supply a missing sender device. Observations remain separate from native presence, room snapshots and call state. Only the focused views consume the supplemental snapshot. The [lab report](profile-presence-validation.md) describes the limits of the measurements.

Each social message uses the prefix `io.github.ctrespoo.salve.` and one of four ToDevice types. Requests carry the existing direct room ID. A `presence.snapshot` carries only `online`, `away` or `busy`. A `profile.snapshot` carries the validated style. Version 1 uses a random 16-byte request ID encoded as 32 hex digits, a millisecond issue time and an absolute expiry. The core rejects bodies over 4096 bytes, unknown fields, an issue time more than five seconds ahead, and intervals outside 1–120,000 ms. Both the wall clock and a monotonic deadline cap validity. Snapshots must match a live request, user, device ID and Olm key. The latest valid observation wins, with the device ID and key breaking ties. A newer explicit native observation takes precedence, except that Busy refines Matrix Online. A missing observation leaves the native result unchanged.

The worker keeps at most five focused contacts, ten device subscriptions and 32 queued messages. Per session, each 120-second window allows 20 outbound requests, 20 admitted requests and 40 sends including updates. Rate limits apply separately to presence and profile for each peer, with a shared upper bound. Rate-limit metadata can outlive focus but never crosses a sign-out. Updates coalesce for 300 ms. Failed operations back off with jitter, preserve longer server retry hints when available and never extend the lease. Profile replies are cached for at most the request window and opening another card can evict an older closed card. A profile left open never polls. The worker cancels in-flight work on suspension and emits only changes to the UI.

## Recognition in Spaces

Only a foreground card opened in a joined Space can request `WatchRecognition`. The member list, community settings and channel senders supply the originating room explicitly. Opening a global link or a shared contact never takes a Space from the screen behind it. A single subscription checks the affected membership, issuers, redactions, power levels and recognition state. The core requires original full events from the Space, including their real senders. Normal unconfigured Spaces need no extra HTTP requests. A configured Space uses directed state reads because the default sliding sync does not request custom state. An unavailable proof clears the card. No verification is copied into a global profile or chat list.

Losing focus pauses the watcher while keeping the open card and draft visible. Up to six recent results retain a passive cursor on the SDK's room updates for reuse within 30 seconds of validation. A quick reopen drains pending updates before displaying the cached result. A gap or relevant change requires fresh proof. Losing access, going offline or blocking the member invalidates the result. Editing always rechecks the current state.

| State type | State key | Content |
| --- | --- | --- |
| `io.github.ctrespoo.salve.community.identity` | Empty | Version 1, a 2–6 character tag from A–Z and 0–9, and the current power-level event ID |
| `io.github.ctrespoo.salve.community.badges` | `member:<Matrix ID>` | Version 1, identity and membership event IDs, and unique values from `mentor`, `artist`, `organizer` |

[Matrix authorization rules](https://spec.matrix.org/latest/rooms/v12/#authorization-rules) reserve a state key beginning with `@` for that user. An administrator cannot assign a badge to a different user with the raw Matrix ID as the key. The [lab](profile-presence-validation.md) checks this on room versions 11 and 12. Empty content revokes the current entry. Issuers must still be members and have effective administrator power and permission to write the relevant type. Both event thresholds must be at least 100 and the default user level must be lower. The SDK applies the room version's creator rules. Only an explicit, reviewed admin action may raise insufficient thresholds. Each write compares the reviewed state with fresh state. Matrix offers no atomic compare-and-swap across these events. Binding each grant to the exact identity, policy and membership makes stale combinations invalid.

## Voice, video and screen sharing

Matrix handles membership, authorization and call key exchange. Media travels over WebRTC through the provider's compatible LiveKit selective forwarding unit (SFU). Removing that component would remove the current multi-party media path. Text chat remains available independently. The Windows client uses the Rust LiveKit SDK and native capture. The Web bundle uses `wasm-bindgen` to reach browser APIs and its JavaScript media bridge.

The [audio engine](../crates/salve-calls/README.md) detects activity in microphone audio on the device. A short hold keeps the light steady between syllables. The call actor uses the SFU speaker list only when a track has no local measurement. The device's echo cancellation and noise suppression settings travel separately from microphone on/off commands.

On Windows, local screen preview reads a recent frame from the capture pipeline. It does not subscribe to a second network stream. Frame conversion can pause when the preview is hidden. A remote stream is selected explicitly from the call or the channel list.

## Build and distribution

The Windows installer and its packaging are part of this workspace. A Web build needs a `wasm-bindgen` CLI version matching the lockfile. See [development](development.md) and [releases](releases.md).

The native mobile plan is documented in [product direction](product.md). Shared Rust contracts allow reuse of session logic. A platform still needs working input, rendering, audio, camera, capture permissions and system integration.
