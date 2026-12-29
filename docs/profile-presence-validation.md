# Profile and presence validation

Use only disposable accounts in the [local lab](../infra/dev/README.md#profile-and-presence-lab).
The lab runs Synapse with native presence disabled. Its counter advertises
`m.profile_fields.enabled = false`. An independent PUT of online presence
followed by GET returned offline. Port 18019 reaches the same server without
the capability override. Do not use public providers for load tests.

## Controlled results

Checked on Windows x86-64 with Rust 1.101.0, Node 26 and headless Edge. The browsers and native driver used disposable profiles. The Web bundles used the repository's `.github/web-quick.toml` release configuration in isolated output directories.

| Surface | Passed in the local lab |
| --- | --- |
| Windows core | Targeted Olm and delayed sync, supplemental availability, both profile audiences, DPAPI reload and invalid data, contact removal and unknown contact schema, ignore, media limits and failure responses, v11/v12 Space state, idle and one-sided traffic |
| Windows GPUI | Sign-in, invitation, receipts, outgoing message and draft after restart, Busy observed as online by another client, style preview, public save, explicit removal and Space administration |
| Web core in Edge | Two independent IndexedDB contexts, session restore, a rejected second tab, provider refusal, GIF upload and download, invalid and slow media, optional encrypted signals, blocking, badge issue and revocation |
| Windows GPUI with Web core in Edge | Manual provider switch, previously joined encrypted direct chat, explicit opt-in, Busy, first GIF frame with reduced motion, cached card and loss of both signals on contact removal |
| Web GPUI in Edge | Public banner upload, legacy profile edit, denied write and retry, separate device copy, availability and quiet timer, contacts and cards, scoped community recognition, encrypted delivery, offline reconnect and touch navigation |
| Pages build | Both locales, five widths, high-density phone rotation, fractional desktop scaling, offline cache updates and removal, local voice with a simulated input |

The workspace run passed 290 tests and skipped 78 tests marked ignored. Six UI demo tests also passed. A separate run of 30 integration tests covered chat, verification, threads, receipts, availability, community management, profiles, tags and encrypted traffic. All passed. Formatting, workspace checks, Clippy with warnings denied, and the wasm32 Pages check and Clippy passed.

All 36 Web UI scenarios passed across the main run and two individual reruns. Push-to-talk and simulated screen sharing needed a running local LiveKit server. The sharing test checked alert suppression and restoration after the browser stopped sharing.

The Web core signed in through a local Matrix Authentication Service. The browser UI also passed cancellation, a late response, registration, callback, closing the tab and restoring the session. The normal local lab uses password login for the other scenarios.

With both extensions off and native presence disabled, two Windows clients and one Edge client joined an encrypted call on local LiveKit. A fourth Windows client received the call snapshot without joining. Both Windows receivers decrypted video and detected speech from Edge's simulated camera and microphone. The run checked ringing, muted native microphones, leaving and signing out during a call. This was a subset of the call suite. It did not exercise screen sharing or physical devices.

External federation, production OAuth providers, independently implemented clients and physical phones remain release checks. The plain SDK experiment cannot establish the notification behavior of every Matrix app. No production account or public load test was used.

## Transport experiment

Windows x86-64, matrix-sdk 0.21.0, two local users and three sessions.
`targeted_olm_round_trip` selects a device by the SDK's authenticated Olm
sender, checks its Curve25519 key against the current device list, excludes
an unsigned session, then signs that session and repeats the targeting test.
The same two signed devices are used with a simulated partial failure list.
Only a successfully addressed device is retained as a possible responder.
No account IDs, payloads, device IDs or keys are recorded in the counters.

| Operation | Total HTTP | Key queries | Key claims | Encrypted PUTs | User / device deliveries addressed | PUT body bytes | Encrypted events received |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Three syncs without extension | 5 | 1 | 0 | 0 | 0 / 0 | 0 | 0 |
| Three syncs with cold request and reply | 11 | 2 | 2 | 2 | 2 / 2 | 3,909 | 2 |
| Queued reply followed by sync | 2 | 0 | 0 | 1 | 1 / 1 | 1,874 | 1 |
| Selected reply after signing second device | 7 | 2 | 0 | 1 | 1 / 1 | 1,874 | 1 |
| Request to a signed device with no Salve handler | 3 | 0 | 0 | 1 | 1 / 1 | 2,015 | 1 |
| Request to both signed devices | 3 | 0 | 0 | 1 | 1 / 2 | 3,820 | 2 |

A standard SDK session with no custom handlers received the encrypted request.
It created no room, timeline update, notification or answer. This tests a plain
SDK session. A third-party app can have its own notification behavior.

This is one controlled sample. The baseline uses the same SDK sync calls with
no additional events. Total HTTP includes normal background key maintenance.
Bytes exclude HTTP headers and transport framing. Received events count
appearances in sync responses, including possible redelivery. A batch to two devices cost
almost twice as many bytes as one targeted reply. The SDK can claim keys for
all devices of a user even when addressing one. Salve skips accounts with more
than five known devices for this extension. The SDK returns failed recipients
for some send failures without the underlying HTTP status. Salve backs off on
those failures and uses retry hints when the SDK exposes them.

## Interest and idle traffic

One Windows run used six Salve sessions, five real direct chats and 95 additional simulated contact IDs. The five-contact step keeps the first contact in focus. Counts are deltas from the preceding step. Each user / device count includes the request and the reply. No key query occurred during these intervals. HTTP includes unrelated Matrix sync, native presence and other work.

| Step | HTTP | Key claims | Encrypted PUTs | User / device deliveries addressed | PUT body bytes | Encrypted events received |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Disabled with five in focus | 0 | 0 | 0 | 0 / 0 | 0 | 0 |
| Enabled with no focus targets | 2 | 0 | 0 | 0 / 0 | 0 | 0 |
| First contact | 6 | 1 | 2 | 2 / 2 | 4,058 | 2 |
| Same focus again | 1 | 0 | 0 | 0 / 0 | 0 | 0 |
| Extend to five contacts | 24 | 4 | 8 | 8 / 8 | 16,232 | 8 |
| Repeat all five | 0 | 0 | 0 | 0 / 0 | 0 | 0 |
| No focus for 123 seconds | 188 | 0 | 0 | 0 / 0 | 0 | 0 |
| Five mode changes after expiry | 19 | 0 | 0 | 0 / 0 | 0 | 0 |

A repeat with a one-sided address book sent zero requests to an unsaved user. The account that had saved the other sent two requests (one for each extension), with no reply. After restarting in Appear offline, opening the card issued no supplemental request. With both contacts saved, the two incoming requests to that invisible device received no answer. The fixture verifies that all counted sends were encrypted and addressed one eligible device each.

A direct chat test kept the card open and both contacts saved. After the other person left, both the availability and the shared style disappeared. Rejoining the same room during the original window and switching to Away did not restore either signal. The counter recorded five ordinary HTTP requests and zero to-device sends during the final check.

The focused selector test compares two paths over the same map of 100 native observations. The first loop visits every entry and filters it by focus. The second looks up only the focused peers. The results below are medians of 11 Windows runs of `roster_size_does_not_expand_interest`, each with 1,000 polls and `salve-core` at optimization level 2. The test asserts the selected states and lookup counts. Times measure only local selection, excluding network and rendering.

| Supplied targets | Focused lookups per poll | Full loop over 1,000 polls | Focused loop over 1,000 polls |
| ---: | ---: | ---: | ---: |
| 0 | 0 | 261.9 µs | 4.1 µs |
| 1 | 1 | 365.6 µs | 33.4 µs |
| 5 | 5 | 1,393.8 µs | 146.4 µs |
| 100 | 5 | 1,458.9 µs | 148.0 µs |

A separate member-list test supplies 10,000 IDs and counts how many the native presence selector reads. It stops at 50. Member lists never become supplemental targets. The inbound queue test submits 1,000 packets without a consumer and accepts only 32. Oversized bodies and untrusted envelopes do not consume a slot. These tests do not simulate a federated room of that size.

## Client checks

```powershell
./infra/dev/social.ps1
$env:SALVE_E2E = '127.0.0.1:18018'
cargo test --locked -p salve-core --lib targeted_olm_round_trip -- --ignored --nocapture
cargo test --locked -p salve-core --test social -- --ignored --test-threads=1
cargo test --locked -p salve-core --test recognition -- --ignored --test-threads=1
cargo test --locked -p salve-core --test social_traffic -- --ignored --test-threads=1 --nocapture
cargo test --locked -p salve-core --lib -- social:: presence:: profile:: profile_media:: recognition::
cargo test --locked -p salve-core --config 'profile.test.package.salve-core.opt-level=2' --lib roster_size -- --nocapture
./scripts/test-web.ps1 -Profile
cargo build --locked -p salve-desktop --features driver
./scripts/test-web.ps1 -Profile -Desktop -NoBuild
./infra/dev/social.ps1 -Stop
```

The two-client test exercises a real encrypted direct room through the shared
Salve API. It checks Busy and Away with no native signal, no final signal on
Appear offline, contact removal and unchanged timelines, notifications and
unread counts. The deterministic tests in `social/windows` inject both wall
and monotonic time. The real server test does not move the machine clock.

The normal development lab on port 18008 provides native presence and public fields. Build a development Web client using `./scripts/web.ps1` and run `node scripts/test-client.mjs --profile-only`. It edits a legacy profile in the GPUI canvas, uses the file picker to upload a PNG banner, refuses the first public write, retries the draft and verifies the saved extension against Synapse. It checks the separate device copy without issuing a public write. It opens the sender card from a community, compares the first visible banner on reopening and checks that there are no extra profile or media reads. Use `--availability-only` to check the native status and independent notification timer.

The isolated Windows driver also exercises Busy, public profile publication and removal. Build `salve-desktop` with `--features driver`, use a disposable local lab on port 18008 and run `node scripts/test-desktop.mjs --profile`. See the [Windows lab](../infra/dev/README.md#isolated-windows-ui) before using the driver. Keep the driver out of distributed builds.

The optional `-Profile -Desktop` test pairs a headless Web device in Edge with the real Windows UI on an isolated desktop. Both use the same disposable Synapse on port 18018. Run it alone while the traffic counter is idle. The test checks zero supplemental sends before opt-in and before focusing the chat. Opening the chat and then the card should each produce two encrypted sends to one device each. The test checks the Busy indicator and the first frame of the shared GIF in the rendered window. Reopening the card and removing the contact should produce no further sends. The open card must revert to the basic profile. All screenshots used for assertions are temporary. Set `SALVE_SCREENSHOTS=1` to also save selected test windows in `target`.

### Windows provider switch

Run `./scripts/test-web.ps1 -SwitchProvider` with ports 18008, 18018, 18019 and 18190 free. This standalone run builds the Web client and the Windows driver, then starts and cleans up two disposable Synapse instances. It selects **Advanced**, replaces `localhost:18008` with `127.0.0.1:18018` and waits for the second provider to answer discovery before entering credentials. It then checks that the destination account gained a device. The rest of the checks match the direct-login test above.

The fixture changes the topic as the viewer after the peer joins. This makes the viewer the sender of the last event. With lazy membership, the first sync can describe a two-person direct chat without supplying the peer's `m.room.member`. The previous Windows build signed in successfully but timed out waiting for the first encrypted availability exchange. In one trace the member list arrived 12 ms after the unsuccessful lookup. The task had already reserved its 120-second window. Opening a card in the same interval could also mark it visited without sending anything.

The same test passed after moving reservation behind membership confirmation and waking the focused task on the existing member load. In a separate timing check, delaying both sources of membership by 1.85 seconds produced zero early sends, four encrypted sends after confirmation (one request and one reply per feature), and zero on reopening the card. With a 3.3-second delay, removing the contact in the Windows card before confirmation prevented all four sends. Closing only the card while keeping the conversation active allowed the presence exchange and deferred the profile exchange until the next open. The core test `fresh_sign_in_can_focus_a_card_before_members_are_loaded` focuses the card before starting the member watch or opening the timeline. It covers both load paths independently.

## Profile checks

Use the same disposable lab for the native and browser tests. The `-Profile`
switch uses a temporary Edge context and IndexedDB. The counter simulates a
truncated GIF, a response larger than 1 MiB without a Content-Length header,
a redirect and a stalled download. The real media route covers an uploaded
two-frame GIF and a missing file. These fixtures serve only the local tests.

For an interactive check on each platform, save a conventional photo. Choose
a small two-frame GIF in the animation field and a PNG or animated GIF banner.
Check the warning before choosing the file. Cancel once, then save. Open the
card, scroll its header out of view, switch windows or tabs and return. Check
that lists, reduced motion and the editor show a still image. Remove the
references and save again. Inspect the ordinary avatar in another Matrix
client. For the device copy, compare two authorized contacts with an ignored
account, then reload and sign out. Confirm that a public save never includes
the device-only details.

## Community checks

In the same lab, an administrator could set the empty identity key in both v11 and v12 Spaces. The server returned `M_FORBIDDEN` when that administrator used another user's raw Matrix ID as a state key. The prefixed key `member:<Matrix ID>` succeeded. With the two event thresholds set to 100, an ordinary member could write neither event. This behavior matches the [state-key rules](https://spec.matrix.org/latest/rooms/v12/#authorization-rules).

In the Windows UI, cancelling the proposed policy left the event thresholds unset. After confirmation both thresholds were 100. Publishing a tag and granting Mentor updated the open card. Revocation by another session removed the badge, and leaving the Space removed recognition. A separate run compared the shared contact link with the sender's avatar in the same channel.

Run `node scripts/test-client.mjs --recognition-only` against the port 18008 development lab to repeat the comparison in Edge. The global link makes zero recognition reads. Opening the sender's card checks the Space. The test compares the exact ID via a simulated clipboard. It simulates blur and focus, checks the visible labels and counts state reads on quick reopen. It verifies a live revocation and a new grant that arrives while the card is closed.

Run `node scripts/test-client.mjs --badges-only` to test custom badges in Edge. The browser picks a local image, checks there is no upload before confirmation and downloads the published PNG to check its dimensions. Both UI tests create a badge, assign it, edit its name and color, verify the assignment and image survive, cancel deletion and finally confirm it. The Windows script uses an initial instead of an image. For a native picker check, select a PNG in the editor and compare the preview with the published badge.

On Windows, run `node scripts/test-community.mjs` with the driver build and the same lab. This opens Members, Search, Pins and Threads and enters a query in both channel and global search. It edits a tag, grants two badges and revokes them. It checks that review alone leaves the state untouched and that the writes preserve room permissions. The reader's second session checks that a channel with two members and a stale `m.direct` entry still uses `m.read.private`. The other participant then sends a direct message while the channel is open. The test clicks the bird, opens the direct chat and checks the reply at the recipient. In a separate isolated desktop run, switching to another Win32 window and back produced identical screenshots before, during and after the switch.

The Windows panel regression previously stopped GPUI with `hover style already set`. The selected button now registers its hover style once. An additional check used the regular desktop build with `cargo run --locked -p salve-desktop`, a temporary profile and the tray disabled. Native window hit tests identified the maximize, restore, minimize and close controls. The window changed state on each action and exited with code 0.

The Windows integration test compares the power-level JSON before opening the card and after explicit confirmation, grants and revokes two badges, rejects an unauthorized editor and a stale edit, then checks loss of access, rejoining and a weaker policy. Unit tests reject forged issuers, content-only responses, redacted events, mismatched Spaces, unknown badges, changed memberships and stale policies. The browser test creates a Space in two independent Edge contexts and checks issuance, visibility and revocation.

For a visual check, open a member from the Space's member list, confirm the exact Space ID and compare with the same person's global card. In a private test Space, inspect the administration warning, cancel, and verify that no state changed. Confirm, publish a tag, issue a badge and revoke it from another device. Compare another community with the same name and tag. Leave the first Space with the card still open. The badge should disappear. Confirm the member's room permissions are unchanged.
