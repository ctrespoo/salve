# Salve UI

Supply `salve_ui::Assets` to the GPUI application. Call `salve_ui::open(platform, connected, cx)` or use `open_with_window` to install a native window hook. The UI registers the fonts and themes, loads device preferences and consumes events from `Connected`. A stored language takes precedence over the host locale. See [translations](../../docs/translations.md).

On Windows the optional `open_splash(platform, poll, done, cx)` initializes GPUI Kit once. The callback polls for update state every 60 milliseconds on the UI thread. Download work belongs on a worker. The main window opens when the callback returns `SplashState::Done`. Closing the splash stops polling.

The static faces in `fonts/` are derived from [Manrope](../../design/fonts/OFL.txt), renamed Salve Text and Salve Display to distinguish weights on the host. The 600 and 800 instances use advances reduced by 0.008 and 0.032 em. The build rasterizes the brand and illustrations. Emoji names, keywords and tones come from `emojibase-data` 18.0.0 under its [MIT license](EMOJIBASE-LICENSE). Search terms are local. See [asset credits](../../design/ASSETS.md).

## Demo on Windows

From the repository root, try the following examples. No Matrix account is needed. Names and conversations are fictional. Combine scenario names with spaces or set `SALVE_DEMO`. Include a language tag from the [catalogs](../salve-i18n/locales) to preview a new translation on startup.

```powershell
cargo run --locked -p salve-ui --example demo -- en
cargo run --locked -p salve-ui --example demo -- login web en
cargo run --locked -p salve-ui --example demo -- poll en
cargo run --locked -p salve-ui --example demo -- watch light en
```

The demo starts on Home. Select Bia Santos to open a direct chat. Open a group or the first community from the sidebar. Check the participant card, create a group, attach a file from the plus menu, paste an image, record a voice message or create a poll. Escape should return to the draft. Play the voice note, switch to another conversation and check that the compact player takes you back to the message. Press `Alt+Down` and `Alt+Up` to move between visible chats. Include `Shift` to visit only unread targets. In a community, check that collapsed categories, voice channels and rooms you have not joined are skipped. Launch with `sharing`, open the inbox and check that previews are hidden. Compare to `watch`, where only a remote participant is sharing. The demo simulates contacts and service replies. Test network behavior separately in the [local lab](../../infra/dev/README.md).

In **My profile**, try the style preview, two short details, reset and revert. Compare the public and device editors. Select Busy in Availability and confirm that Do Not Disturb stays unchanged. Open a member's card from a community and compare it with a global contact card. The demo simulates a read-only badge. Use the [two-account checks](../../docs/profile-presence-validation.md) for encrypted exchange, media, administration and revocation.

### Layout, input and accessibility

| Flags | What to check |
| --- | --- |
| `en`, `light`, `reduced`, `200` | English, light theme, reduced motion and large messages. Resize the window and try combinations. |
| `names`, `initials`, `long`, `consecutive` | Long names, initials, long messages and consecutive messages from the same sender. |
| `coast`, `forest`, `festival` | Choose artwork in **Appearance and language**. Try `light`, switching off the pattern and narrowing the window. |
| `favorite` | Type a draft, change chats and resize the list. |
| `rich-text`, `markdown` | Headings, quotes, table, code, selection, emojis, multiline previews and links. |
| `links` | Open a Matrix link in the chat, paste it into an empty composer or use Ctrl+K. Repeat with an existing draft. |
| `threads` | Open the “Rooftop Crew” group. Try **Threads** and the **Participated** filter. Click a reply count, type a response, then switch between the discussion and the group. Check that each keeps its own input. |
| `typing` | Compare direct and group activity in the inbox with the indicator above the message field. |
| `notes-locked` | Open **New chat → Message myself**. Verify the warning and use its button to move to an isolated conversation. Without this flag the action opens a normal notebook. |
| `archived favorite`, `saved` | Check archives, favorites and privately saved messages. |
| `poll` | Vote, change or withdraw a vote in the direct chat and a channel. Create another poll with hidden results, duplicate or missing options and multiple answers. Check closing confirmation. |
| `pins`, `receipts pins marked` | Open pins, exercise the unread flag and compare the receipt positions. |
| `snippets anchor` | Search for `sabado` after an initial empty page. Open the older message, fetch newer messages or send from history. Check anchoring when local IDs change. |
| `read`, `voice-read` | Muted unread chat or a voice message with different preview and timeline timestamps. |
| `activity`, `initials new`, `unencrypted new public` | Expand community activity and review encryption notices. |
| `initials invitation`, `direct-invite late-sync` | Accept or reject an invite. Inspect the gap before room sync catches up. |
| `300` | Scroll members of a large community. Check avatar requests. |

### Accounts, settings and network

| Flags | What to check |
| --- | --- |
| `login password`, `browser web`, `session` | Password failure, external login and session restoration failure. |
| `device`, `unnamed`, `verify`, `emojis`, `key` | Protected history, unnamed device, verification and recovery key acknowledgement. |
| `no-storage` | Change a preference and verify the warning and retry path when a settings write fails. |
| `splash` | Simulate update check, download, restart and main window. Add `checking`, `indeterminate`, `downloading` or `restarting` to hold a stage. |
| `update` | An update is ready to install. |
| `empty`, `loading`, `error`, `offline` | Empty state, loading, retrying a failed chat and offline mode. |
| `slow`, `slow fail`, `slow file` | Delayed replies, a first action failure and CSV attachments. Retry without losing input. |
| `send-failure`, `slow send-failure`, `slow offline`, `server` | Failed send with automatic retry, pending items and queue management. |
| `network-drop`, `network-return` | Typing before a sync failure and reconnecting after a brief outage. |
| `media-failure`, `edit-failure`, `upload-failure` | Failed image fetch, edit or upload. |
| `echo slow`, `changes`, `refuse`, `refuse delete`, `slow-queue` | Local echoes, pending changes, delayed confirmations and refused edits, deletions or reactions. |
| `late-channels`, `partial` | A newly created community with delayed or missing channels. |

### Calls and streams

| Flags | What to check |
| --- | --- |
| `incoming`, `answered light`, `declined`, `timed-out` | Incoming call, answer timer, decline and timeout. |
| `missed`, `call-log` | Missed call in the list or call outcomes inside the conversation. |
| `call`, `call direct`, `call other`, `other-window` | Participant grid, private call, second device and handoff to another window. |
| `call connecting`, `call drop`, `call disconnect`, `call other reconnect` | Joining, failure, retry and reconnecting. |
| `call denied`, `call camera`, `call microphone`, `no-video direct` | Capture and device errors. Toggle the camera to recover video. |
| `call audio thumbnails`, `output` | Share picker, changing thumbnails, program audio and headset selection. |
| `sharing`, `share-failure`, `call publish`, `call resume`, `call lose`, `call unknown-mic` | Local capture, publish, resume, failure and a late participant. |
| `watch`, `watch end`, `watch first-frame` | Remote stream, side chat, end of stream while still in voice and a delayed first frame. |
| `watch web overlay` | Browser overlay occlusion diagnostics. This fixture reports rectangles without rendering video. |

## Checks

```powershell
cargo check --locked -p salve-ui -p salve-i18n --target wasm32-unknown-unknown
cargo test --locked -p salve-ui -p salve-i18n --lib
cargo test --locked -p salve-ui --example demo --features driver
cargo clippy --locked -p salve-ui -p salve-i18n --all-targets -- -D warnings
```

The optional `driver` feature accepts GPUI Kit commands from standard input with `GPUI_KIT_DRIVER=stdin`. See the [isolated desktop instructions](../../infra/dev/README.md). It is disabled by default.
