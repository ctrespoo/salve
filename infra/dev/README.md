# Local Matrix integration lab

Only for development on this computer. The fixtures use well-known credentials, open registration and relaxed rate limits. Never expose them publicly, use a personal account here, or reuse the configuration in production. The released clients and static site do not require these services.

The Windows scripts use the WSL container CLI (`wslc`), PowerShell and a local LiveKit binary. The Web tests need Node.js and Edge. Run commands from the repository root. See the [development guide](../../docs/development.md) for prerequisites.

```powershell
./scripts/setup.ps1 -Web -WithSfu
npm ci --prefix crates/salve-calls/tests/interop --ignore-scripts --no-audit --no-fund
./infra/dev/up.ps1 -Mas
```

Omit `-Mas` to skip the OAuth provider. Starting the lab removes any existing `salve-dev-core-*` test containers created by this fixture. Test accounts are disposable. Rust fixtures remove their profiles after the last device closes. The browser call harness cleans up the temporary native profiles and generated modules when the run finishes. A forced process kill can bypass cleanup. Stop the lab with `./infra/dev/down.ps1`. Temporary files, generated certificates and configuration under `.data/` must stay out of version control. Local test profiles can contain active tokens. Keep them out of issue reports.

| Service | Address | Purpose |
| --- | --- | --- |
| Synapse | `http://localhost:18008` | Account provider for most tests. Use `localhost:18008` in Salve. |
| lk-jwt-service | `http://localhost:18070` | Authorization for the test SFU |
| LiveKit | `ws://salve-livekit.localhost:17980` | Media on the host, TCP 17981 and UDP 17982 |
| Synapse with MAS | `http://localhost:18009` | Browser authentication via `http://localhost:18090` |

Synapse publishes the SFU through RTC transport discovery and a compatible well-known entry. The host handles the media ports. The internal container with the same local test credentials serves the authorization service. No real signing key is needed.

## Profile and presence lab

Run `./infra/dev/social.ps1` for a separate Synapse with native presence disabled.
Only use disposable local accounts. The counter on `127.0.0.1:18018` forwards to
Synapse and overrides the profile field capability. Port 18019 bypasses that
counter. Both ports are published on loopback. Run one experiment at a time.

```powershell
$env:SALVE_E2E = '127.0.0.1:18018'
cargo test --locked -p salve-core --lib targeted_olm_round_trip -- --ignored --nocapture
cargo test --locked -p salve-core --test social -- --ignored --test-threads=1
cargo test --locked -p salve-core --test recognition -- --ignored --test-threads=1
cargo test --locked -p salve-core --test social_traffic -- --ignored --test-threads=1 --nocapture
./scripts/test-web.ps1 -Profile
```

The traffic test needs exclusive access to the fixture for about three minutes.
For the cross-platform test, first build the [isolated Windows driver](#isolated-windows-ui).
After the Web test above, run `./scripts/test-web.ps1 -Profile -Desktop -NoBuild` by itself.
It pairs Edge and the Windows client on port 18018 and checks encrypted sends,
the visible contact card and its removal when contact access changes.
See the [measurements and manual checks](../../docs/profile-presence-validation.md).
The transport experiment uses two accounts and a second session. It compares the same three
sync calls with and without Olm traffic, then checks queued delivery, device
selection and fan-out. GET /metrics returns aggregate HTTP body sizes in bytes
and counters since the last reset. DELETE /metrics reads and resets them.
Never log headers, paths, keys, IDs or bodies. Stop only this fixture with
`./infra/dev/social.ps1 -Stop`.

### Manual provider selection on Windows

From the repository root run `./scripts/test-web.ps1 -SwitchProvider` with the Windows and Web prerequisites installed and ports 18008, 18018, 18019 and 18190 free. Run it separately from the other labs. The script builds the Web test and Windows driver, starts two independent loopback Synapse instances and removes them after the test. It uses **Advanced** on the sign-in screen, verifies login on the second server and opens an existing chat with lazy membership. Expect `WEB OK` after the encrypted exchange, card, cache and contact removal checks. Use `-NoBuild` only when both test builds are current. Run `cargo run --locked -p salve-desktop` for the normal client.

## Matrix and browser tests

```powershell
$env:SALVE_E2E = 'localhost:18008'
$env:SALVE_E2E_OAUTH = 'localhost:18009'
cargo test --locked -p salve-core --test receipts --test polls --test organization --test directory --test threads --test devices --test spaces --test stickers --test availability --test activity --test selection --test contacts --test finder -- --ignored --test-threads=1
cargo test --locked -p salve-core --test chat --test extras --test scenario --test offline -- --ignored --test-threads=1
cargo test --locked -p salve-core --test listing --test regressions --test refusals -- --ignored --test-threads=1
cargo test --locked -p salve-core --test browser_login -- --ignored --test-threads=1
./scripts/test-web.ps1
```

The tests of delayed responses, unavailable providers and refused sends intentionally take several minutes. Do not run the same suite concurrently on shared test ports. `browser_login` and the Web OAuth tests require `-Mas`. Pass `-WithoutOAuth` to `test-web.ps1` for a session without MAS. The loopback-only MAS [registration limit](https://element-hq.github.io/matrix-authentication-service/reference/configuration.html#rate_limiting) allows three disposable accounts and recovers one slot per minute. A repeated form stops the driver. Space out reruns if a registration is declined. Never deploy the test configuration publicly.

To drive the actual WebAssembly UI, build the development site and run the browser test. This creates new local accounts, sends a direct message, checks the read receipt without typing, inspects rich text after Undo and a thread reply, records a synthetic voice note in a group and checks the downloaded Ogg/Opus file and waveform. The default scenarios use unencrypted rooms for independent HTTP inspection. The delivery scenario runs two instances of Salve Web in a separate encrypted conversation. The core suite also covers encrypted chats. The Pages variant deliberately disallows the local endpoints used here.

```powershell
./scripts/web.ps1
node scripts/test-client.mjs
```

The same test opens a touch-enabled browser at phone width, accepts an invitation, saves a message with a long press, scrolls and starts a reply with a swipe. It reloads the app to check that the draft returns without broadcasting typing and reloads again after sending to check that it cleared. A second account checks the reply relation. Run `node scripts/test-client.mjs --touch-only` for that path alone. A simulated browser is useful for regression tests. Check an actual phone and its on-screen keyboard before release.

Run `node scripts/test-client.mjs --all` to include every scenario, including both ways to open the inbox. Each uses fresh local accounts and its own browser context. Run `--help` for a list or choose one option below.

| Option for `node scripts/test-client.mjs` | Coverage |
| --- | --- |
| `--filters-only` | Set echo cancellation and noise suppression separately, reload the app, record and discard two synthetic voice notes, and check the input settings. |
| `--invite-only` | Open a Web invitation before login and after session restoration. Cancel, join explicitly, switch the room QR code to a Web link, dismiss a simulated share sheet and open the link in the current tab. |
| `--cycle-only` | Check keyboard navigation, unread receipts and draft isolation across two conversations. |
| `--guide-only` | Open the quick guide, go to New chat and send a personal note. Verify its encryption and membership on the server. |
| `--location-only` | Use a simulated position and a fake map opener to verify confirmation, late permissions, the Matrix geo URI and draft preservation. |
| `--photos-only` | Check the phone camera request, gallery cancellation, photo preview, local metadata removal, oversized attachments and sending one captioned file. |
| `--back-only` | Use browser Back from a menu and a conversation, restore a draft, check read receipts and return to the landing page. |
| `--appearance-only` | Change theme and chat colors in a narrow window and reload the client. |
| `--finder-only` | Search across two rooms and filter saved messages. Check that queries stay local and unopened conversations stay unread. |
| `--keywords-only` | Add, reopen and remove a keyword rule. Confirm that an unsaved phrase, duplicates and other accounts have no effect. |
| `--nickname-only` | Publish a group nickname, read the membership from a different account and restore the public name. |
| `--record-only` | Resolve a delayed microphone grant after leaving and reopening the same conversation. Check cancellation and explicit resume. |
| `--playback-only` | Play a real Ogg/Opus note recorded with a fake microphone. Check pause, speed, resume, return to the message and cleanup. |
| `--shield-only` | Share a moving canvas, then end capture. Check privacy, unread counts and alert restoration with a second chat. |
| `--talk-only` | Check muted join, delayed permissions, F8, mouse and touch releases with simulated audio and the local MatrixRTC service. |
| `--lists-only` | Create a personal chat list, check its Matrix user tag from both accounts and edit it in a narrow viewport. |
| `--calendar-only` | Browse dates, cancel locally and jump using midnight on the device in a narrow viewport. |
| `--captions-only` | Upload a local test icon, send a spoiler caption and check that editing it preserves the original upload. |
| `--spoilers-only` | Mark a spoiler with the keyboard, inspect the fallback and HTML, reveal it and hide it again. |
| `--profile-only` | Edit a legacy profile, upload a banner, retry a rejected public save, preserve unknown fields and check that saving the separate device copy issues no public writes. |
| `--recognition-only` | Compare a global link and the sender's card in the same channel, check the exact Space ID and revoke a badge on the open card. |
| `--cards-only` | Check cancel, share a Matrix profile, preserve a draft and open a received card in a narrow window. |
| `--contacts-only` | Open a profile, save a contact, check a QR link and distinguish local filtering from Matrix directory queries. |
| `--identity-only` | Check a mismatched Matrix ID before sign-in, then select the correct provider with the full ID. |
| `--shortcuts-only` | Browse bilingual shortcuts, cancel a poll, send and edit a Matrix action, escape a slash and publish a room nickname. |
| `--selection-only` | Select two messages with touch in reverse order, check private bookmarks and verify forwarded messages from the other account. |
| `--inbox-only` | Inspect the notification inbox, filter mentions and verify the receipt appears only after opening the conversation. Add `--shortcut` to exercise the keyboard route. |
| `--availability-only` | Confirm the status from a second account and simulate notification delivery, quiet time, restart, clearing unread badges and click navigation. |
| `--stickers-only` | Send a built-in sticker, pick one from a pack published by a second account and send a photo with a description. |
| `--devices-only` | Review devices and revoke a different session. |
| `--offline-only` | Save the app files from Settings, go offline and reopen a conversation. |
| `--delivery-only` | Compare sent, delivered and read indicators between two Salve Web clients in an encrypted direct chat. Delay the encrypted delivery response and keep the recipient on the inbox until the delivery indicators change. |
| `--direct-only` | Check formatted replies, automatic reading, live checkmarks in the bubble and chat list, private receipts and privacy on reopening. |
| `--touch-only` | Check invitations, touch gestures, reading and draft restoration at phone width. |
| `--group-only` | Check a group conversation, a synthetic voice note, the list of threads you joined and a draft in a thread. |

Set `SALVE_SCREENSHOTS=1` for optional screenshots in `target`. The independent deployment test, `node scripts/test-site.mjs`, runs against `./scripts/web.ps1 -Pages` without a Matrix server.

### Browser authorization

Run `node scripts/test-oauth.mjs` on the development Web build with the local lab started using `-Mas`. The test cancels one attempt and simulates a late answer before creating a disposable account on the local Matrix Authentication Service. It checks that only the current tab can complete sign-in and that the callback page closes and the session survives a reload. Production builds restrict connections to secure providers, so the loopback lab uses the development build.

## Voice and screen sharing

The following tests use a generated window with a moving marker. The browser uses fake camera and audio input. Choose only the named tests. Other ignored tests and the separate [hardware interoperability runner](../../crates/salve-calls/tests/interop/run.mjs) may access real microphones, cameras or screen thumbnails.

```powershell
cargo test --locked -p salve-calls --lib preview_changes_at_source_resolution -- --ignored
cargo build --locked -p salve-core --example call_client
./scripts/test-web.ps1 -BuildOnly
$env:SALVE_VOLUME = '0'
node crates/salve-core/tests/calls/run.mjs
```

The call check observes the actual settings on the fake browser microphone. It switches both filters in a live encrypted call, checks that no two inputs are held, and verifies that changing settings while deafened leaves the microphone closed. It also checks activity on both sides and local screen preview movement. The test clients restrict the source picker to the synthetic window and query existing permission without asking for new consent.

For a second pass with the local TLS proxy, put OpenSSL on `PATH` and set `SALVE_TLS=1` in the test process. The proxy creates its own test CA in `.data/tls`, limits its listeners to loopback, tests HTTPS and WSS for media authorization and SFU connections, and refuses delayed events. The local homeserver connection stays on HTTP. The fixture does not require installing a CA into the Windows trust store.

For the full latency, presence, interruption and simultaneous sharing matrix, run the following script separately. Individual scenario names also work. Keep `handoff` last because it starts a second copy of a synthetic device. The relay uses local ports 18761 through 18765.

```powershell
node crates/salve-core/tests/calls/presence.mjs --all
node crates/salve-core/tests/calls/presence.mjs --help
```

## Isolated Windows UI

The optional GPUI driver runs in a separate Windows desktop. It handles clicks, typing and screenshots without interacting with the main desktop. Use the demo for layout checks. Window snapping and real notification delivery need an interactive Windows session.

```powershell
cargo build --locked -p salve-ui --example demo --features driver
$env:SALVE_DEMO = 'poll en'
'wait 1500', 'screenshot target/demo.png', 'quit' | powershell -NoProfile -File infra/dev/headless.ps1 target/debug/examples/demo.exe
```

To test the actual Windows client against the local Synapse instance, run these commands from the project root.

```powershell
cargo build --locked -p salve-desktop --features driver
node scripts/test-desktop.mjs
node scripts/test-community.mjs
```

Add `--profile` to check Busy from the other Matrix account and publish a cover with a gradient and decoration. The other account confirms that only saving the reset removes the style.

This test starts the app on a separate desktop with a fresh `SALVE_HOME` under `target`, local Matrix accounts, notifications off and the message sound muted. The other account checks the public read receipt before the driver types or clicks. The test then sends a message, restarts the process and sends a restored draft. Set `SALVE_SCREENSHOTS=1` to save test windows in `target`. The harness removes its own profile when finished. Never use a personal profile with the driver or distribute this build.
