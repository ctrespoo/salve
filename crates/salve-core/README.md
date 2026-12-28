# salve-core

The Matrix client behind [salve-api](../salve-api/src). Start it with `salve_core::start(Config)`. It returns a `Connected` containing a backend and an event stream. The Windows and Web front ends share this code. See [architecture](../../docs/architecture.md).

## Embedding the client

- Supply the app and device names, public OAuth client URL, data directory, secret store, redirect strategy, device privacy settings and optional media engine. The Web data directory is a prefix for IndexedDB.
- Windows uses `DpapiSecrets` and a loopback redirect. Web uses `BrowserSecrets` and a page redirect to `oauth.html`. When `SessionState::WaitingBrowser` arrives, open the provided URL. The callback page passes its URL through the named broadcast channel. A second Web tab cannot own the same session. It receives a signed-out state with `FailureKind::OpenInAnotherTab`.
- Match each request ID with one `Event::Finished`. Events may arrive ahead of the completion. A request accepted into a local send queue can still fail at the homeserver.
- Closing a verification dialog also uses `CancelVerification` after completion. Closing a call or shutting down should wait for the leave operation before terminating the process.

## How rooms are represented

A community is a Space. A category is a child Space. Ordering uses `m.space.child.order`. A voice channel uses the [MSC3417 call room type](https://github.com/matrix-org/matrix-spec-proposals/pull/3417). The client also recognizes compatible Element call room types. Text channels use ordinary Matrix rooms.

Announcement channels default to a send power level of 50 while allowing reactions. Community-wide moderation operations attempt to apply each change to categories and channels. Inspect partial results. A moderator in one room may lack authority in another. A new channel only appears in the room list once it is attached to the community. The UI supplies translated default channel names at creation.

Community-accessible channels use restricted membership through the parent Space. Private invite-only channels, private groups and new direct chats use encryption. Changing the join rule does not change encryption. Inspect each room's actual state before showing a lock.

## Message lifecycle

Queued messages can be retried or discarded after refusal. A refused item can block later sends in the same room. Edits, redactions, reactions and forwards wait for provider acceptance. Temporary failures can keep them pending. Incoming message notifications honor provider push actions independently of delivery acknowledgements.

Search and the shared content panel scan available decoded history on the device in bounded pages. Bookmarks reference message IDs in room account data. Resolving pins and bookmarks uses four concurrent lookups at most. Public directory queries are sent to the account provider on explicit submission. Use `from` to continue. A focused historical timeline is separate from the live view. Anchor selections and read receipts to `EventId` because `MessageId` can change across views. See [privacy and interoperability](../../docs/privacy.md) for delivery, reads, typing, public profiles and ballots.

## Provider requirements

- The homeserver must support sliding sync. A provider without it results in `ProviderUnsupported`. OAuth and password login depend on the provider and platform. Legacy SSO is unsupported.
- Presence is sampled for direct chats and watched members. A provider may disable it. Treat an unknown value as unknown.
- Without `Config::calls`, call commands return `CallsUnavailable`. The supported MatrixRTC flow uses `org.matrix.msc3401.call.member` and `/sfu/get` with a compatible provider. A service offering only sticky events or only provider-issued RTC tokens needs additional support.
- The host supplies [salve-calls](../salve-calls). The Web client serves the bundled encryption worker. Call protection follows the room's encryption state. After reconnection the camera and screen share need an explicit user action.

## Tests

```powershell
cargo test --locked -p salve-core --lib --test provider
```

The [local test lab](../../infra/dev/README.md) covers registration, browser redirects, encrypted messages, device restoration, search, attachments, receipts, polls, bookmarks, discovery, knocks, membership, moderation, queued and refused sends, reconnection and cross-platform calls. Use disposable accounts. Browser tests use Playwright with an installed Edge or compatible Chromium browser.
