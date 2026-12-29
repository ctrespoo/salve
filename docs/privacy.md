# Privacy and interoperability

This describes what the clients in this repository do. The Matrix account provider, other participants' providers, media services and the host of a Web deployment have their own policies. Check those policies before sharing sensitive information.

## Which services see what

| Service | When it is contacted | Information involved |
| --- | --- | --- |
| Website host | Loading the landing page, client and static assets | Normal Web requests including network address and requested files. The site has no advertising, analytics or third-party font scripts. |
| Matrix homeserver and identity provider | Discovery, login, sync, profile changes, messages, files and calls | Account and device identifiers, room membership, timestamps, activity, state, message ciphertext in encrypted rooms and plaintext in unencrypted rooms. Other servers can participate through federation. |
| MatrixRTC service | Joining or participating in calls | Authorization, call membership, connection information and media traffic. Check the call's protection indicator before speaking or sharing. |
| GitHub | Source links, downloads and installed Windows update checks | Standard repository and release requests. Chat history is not submitted to the release service. |
| Operating system and browser | Notifications, recording, playback, files and storage | The selected content and permissions. A device may retain notification history or downloaded files after sign-out. |

The default account provider is matrix.org. Use **Advanced** at sign-in or registration to enter another provider’s domain, its HTTPS base URL or your full Matrix ID. The provider picker extracts the domain on this device. A different domain in the username field requires confirmation and clears the password before switching providers. Salve checks the provider address, the destination returned during discovery and saved addresses before restoring a session. HTTP is reserved for local development on `localhost` and `127.0.0.1`. Avoid entering credentials on a shared or untrusted site.

[Browser sign-in](https://spec.matrix.org/latest/client-server-api/#authorisation-code-flow) opens a provider page to handle authorization. The callback page removes the response from the displayed URL and passes it back to the original tab. A separate browser channel is created for each attempt and closed on completion or cancellation. The Matrix SDK checks the response. Use a dedicated Web origin and avoid sharing authorization URLs or browser logs.

Use the room's lock indicator. New private conversations use end-to-end encryption. Existing rooms can be unencrypted. Encryption cannot prevent a participant from copying messages, recording a call or taking a screenshot. Verify devices you recognize. Set up recovery before losing the last device with access to your keys. For protocol details see [Matrix end-to-end encryption](https://spec.matrix.org/latest/client-server-api/#end-to-end-encryption).

## Signed-in devices

Open **Settings → Security and devices** to review device names, identifiers, verification status and the last activity reported by the provider. Check the identifier on another device before revoking it. A name alone does not prove who has access. Use the refresh button after making changes outside Salve.

With password sign-in, **Sign out device** asks the homeserver to [revoke the selected device](https://spec.matrix.org/latest/client-server-api/#post_matrixclientv3delete_devices). Salve asks for your password only if the provider requests password reauthentication. For browser sign-in or additional authentication steps, use the provider's account page. Use **Sign out** to leave the current session.

Revoking a device invalidates its Matrix tokens. It cannot erase local files or guarantee removal of cached history and keys. Confirm access to your encrypted history on another device before removing a trusted one.

## Activity and read indicators

**Settings → Privacy** controls public read receipts, delivery acknowledgements and typing indicators. These switches default to on and are local to this installation or browser origin. Apply the settings on every device you use. Disabling a switch cannot recall an event already sent. If saving settings fails, check the warning and retry before restarting.

Salve sends and displays public read receipts only in individual direct chats. Groups (even with two people), community channels, notes and their threads use private receipts to clear unread counts. This also applies to **Mark as read**.

- The clock indicates an outgoing message in progress. In a direct chat one check means the homeserver accepted it.
- Two plain checks indicate that a compatible recipient device reported the direct message. This can happen during background sync without opening the conversation.
- Two highlighted checks indicate a public Matrix read receipt covering the message. Opening the inbox alone leaves chats unread. Automatic reads target an event visible at the live end of the focused conversation. On a wide screen, Escape returns to the inbox after you close any open panel or reply. Marking a chat read explicitly also advances the receipt.
- In a direct chat, open **Message info** for the send time and the other person's latest public receipt. An earlier message can be covered by a later receipt. Its timestamp is the time of the receipt, so it may be later than when the person first saw that message. Salve only shows public receipts recorded by the Matrix SDK. Typing, replies and locally inferred positions do not count.
- Turning off public receipts keeps the account's unread position in sync with a private receipt. The homeserver and your own sessions can still see it. Other clients may have independent behavior. See [Matrix receipts](https://spec.matrix.org/latest/client-server-api/#receipts).
- The absence of a check never establishes that a person did not receive or read something. A delayed sync, unavailable keys, a privacy setting or a different Matrix client can skip a stage. Read receipts report a client's position, not a person's attention.

### Device delivery extension

Matrix does not supply a universal WhatsApp-style device delivery signal. Salve sends an encrypted Olm to-device event named `io.github.ctrespoo.salve.delivered` to the sender's devices for eligible recent direct messages. Its content contains a `room_id` and up to 64 `event_ids`. The signal is separate from room history and from `m.read`. It conveys activity even with public reads disabled. It is best effort and is not proof of identity or human attention.

A newly signed-in device can receive a message before it knows the sender’s devices. A room key can also arrive after the encrypted event. When an incoming message first becomes readable in the inbox, Salve can acknowledge delivery without opening the chat. This check only considers new messages from the current session. The live event and the inbox preview share a record of processed events to avoid duplicate signals. When delivery acknowledgements are enabled and its device list for that contact is empty, Salve can request the list from Matrix without opening the chat or issuing a read receipt. It limits repeated lookups and checks privacy and membership again before sending.

The receiver checks the encrypted sender information and the direct-chat relationship. It retains up to 2,048 delivery fingerprints in memory and keeps the newest 512 in the current Matrix account store for restarts. These are keyed, account-specific fingerprints of room and event IDs. The cache does not contain message bodies or a plaintext list of IDs. A missing, evicted or unreadable entry can revert to one check until a public read receipt arrives.

## Spoilers

Select text and use **Spoiler** in the formatting bar or press `Ctrl+Shift+Y`. You can also type `||the ending||` outside code. Salve uses [Matrix spoiler markup](https://spec.matrix.org/latest/client-server-api/#spoiler-messages). A recipient can reveal the hidden parts in one message at a time. Switching conversations or moving focus to another window hides them again.

The plain text fallback uses `[Spoiler]`. Salve does not upload an extra copy of the hidden text as a file. Clients that only understand plain text will see the placeholder. Rich text contains the original content. Recipients, other clients and providers of unencrypted rooms can still read it. Never rely on spoiler formatting for confidentiality.

## Discussion threads

Salve keeps thread replies visible in chronological chat history. Open the reply count or select **Start thread** on an eligible message to see its discussion separately. Sending from the side panel attaches the [Matrix thread relationship](https://spec.matrix.org/latest/client-server-api/#threading) to the room message. Everyone with access to the room can read it under the same rules as the rest of the chat. Even in an encrypted room, the provider can see the relationship and event IDs. Closing the panel keeps unsent thread text in memory for the current session.

Open **Threads** in a group or channel to see recent discussions, including those whose first message is outside the current timeline. **Participated** asks for discussions where you started the thread or replied. The provider handles the [thread list](https://spec.matrix.org/latest/client-server-api/#get_matrixclientv1roomsroomidthreads) request and sees the selected filter. Previews depend on the history and keys available to the current device.

Viewing the end of the panel can advance its thread receipt. The main conversation still uses an unthreaded receipt when its latest message is visible, including replies visible in that timeline. Only direct chats use the public read setting.

## Personal notes

Choose **New chat → Message myself** to open an encrypted, invite-only room with no other participants. Salve uses a [namespaced room type](https://spec.matrix.org/latest/client-server-api/#types), `io.github.ctrespoo.salve.notes`, with federation disabled and history limited to joined members. The provider can see the room type and metadata. Devices need the appropriate keys to decrypt messages, including previously sent notes. A new device may need verification and key recovery.

Another Matrix client using your account can change access or invite other people on the same provider. Once Salve sees an invitation, another member or incompatible access settings, it stops accepting new notes there. Previously queued sends may still go through. Check the member list and your account sessions after an unexpected change. **Message myself** opens an isolated room again. Sending from multiple devices before the first sync can create separate notebooks. Leaving can remove access to your notes across devices.

## Chat lists, pins, favorites, archives and saved messages

**Chat lists** group conversations using [Matrix user tags](https://spec.matrix.org/latest/client-server-api/#room-tagging) such as `u.Family`. The provider and your other signed-in clients can read the names and membership of each list. The people you chat with cannot see them. Salve displays user labels up to 32 characters. A chat can appear in several lists. Archived chats stay in **Archived**. Deselect every chat and choose **Delete list** to remove the tags without deleting chats. Each change is independent, so check the selection and retry after an interrupted save.

Favorites use the Matrix `m.favourite` tag. Pinning a chat adds `io.github.ctrespoo.salve.pinned` and keeps it at the top of your list. Archiving adds `io.github.ctrespoo.salve.archived`. A chat stays in the archive until you move it back. These tags are stored by your homeserver for your account. They preserve unread counts and notification preferences. Pinning a message in a room is a separate action visible to other members.

**Text drafts** are stored in the current account's local Matrix SDK database after a short pause in typing. A draft contains unsent text and the event ID of any reply target. An active edit, attachments, voice recordings and mention selections stay in memory. Check recipients, mentions and any files before sending a restored draft. Sending or clearing a draft removes it locally. It is never synced to other devices. A sudden shutdown can lose recent changes.

**Select messages** lets you copy, privately save or forward up to 32 messages in conversation order. Copying several messages includes names and times. The system clipboard may sync across devices. Forwarding sends new messages to every chosen destination. Review the list and the encryption notice before sending. If only some forwards fail, Salve shows their positions for each affected chat. Retrying everything can create duplicates.

**Save for me** adds a message reference to `io.github.ctrespoo.salve.bookmarks` in your room account data. **Pin** updates room state visible to other participants. Your saved list syncs across Salve devices and holds up to 200 references per room. It contains event IDs, without the messages or files. The Matrix provider can see this metadata, even in encrypted rooms. Two devices updating the list simultaneously can overwrite one another's changes.

Opening **Saved messages** resolves the references using your current access and decryption keys. Edited messages can change. Deleted or unavailable content may no longer appear. Removing a reference leaves the original message intact.

## Sharing a location

Choose **+ → Location** or type `/location`. Paste latitude and longitude, such as `-22.91, -43.17`, or a [geo URI](https://datatracker.ietf.org/doc/html/rfc5870). A semicolon separates two numbers written with decimal commas. Type a place name if you like. Review the room, its encryption status and the coordinates before choosing **Send**.

Only the Web client offers **Use my approximate position**. This asks the browser for [one reading](https://developer.mozilla.org/en-US/docs/Web/API/Geolocation/getCurrentPosition) using the device's location service. Its provider may use network services. Salve rounds both coordinates to three decimal places before filling the form. Rounding can still reveal an address. Granting permission does not send a message. Closing the form discards a late result. A pasted point can be more precise.

The [Matrix location message](https://spec.matrix.org/latest/client-server-api/#mlocation) remains in history and can be forwarded. It contains a label and one point, with no live updates or route. The inbox shows a generic location label. Salve can copy coordinates without loading any maps. Choosing **Open map** and confirming opens [OpenStreetMap](https://wiki.openstreetmap.org/wiki/Browsing#Other_URL_tricks) in a browser. Its URL includes the coordinates and can appear in browser history. Salve sends no room ID or chat text to that site.

## Files and photos

Choosing, pasting or dropping a file into a chat prepares a local draft. Sending is a separate action. Each draft can hold up to 32 files totaling 200 MiB on the Web or 512 MiB on Windows. The provider can impose a smaller limit per file. On narrow Web screens, the **+** menu includes **Camera** and **Photos & videos**. The browser decides whether to [open the rear camera](https://developer.mozilla.org/en-US/docs/Web/HTML/Reference/Attributes/capture) or an image picker.

By default the recipient gets the original file, including its name and any embedded metadata such as GPS coordinates. For a supported image, open **Preview → Use a copy without metadata**. Salve applies the camera orientation and creates a still JPEG or PNG up to 2,560 pixels on its longest side, with a generic name. The copy replaces only the previewed file in the draft. Undo while the preview is open to restore the original. A failed or canceled conversion leaves the original selected. Check the file before sending.

Visible information in the picture, other files, captions, sender and message time remain visible to recipients. Videos and files without an image preview stay in their original format.

## Stickers

When you choose **Stickers → From a photo**, Salve previews the file locally. Sending creates a still PNG up to 512 pixels on its longest side, without the original filename or embedded photo metadata. Everything visible in the picture and the description you enter will be shared. The built-in drawings also ship locally. For either choice Salve uploads encrypted image bytes in encrypted rooms. Support for encrypted [sticker events](https://spec.matrix.org/latest/client-server-api/#msticker) varies between Matrix clients.

[Matrix image packs](https://spec.matrix.org/latest/client-server-api/#image-packs) are shared room data. Opening a pack requests its preview images from Matrix. Enabling one across your chats stores a reference in your account data. A pack sticker reuses the existing media address, including when sent in an encrypted room. Treat the pack images themselves as shared.

Forwarding a sticker or attachment from a private chat to an unencrypted room makes its content available to the destination. Salve uploads a decrypted copy for that room when the original file was encrypted.

## Searching and discovering rooms

**Search** and **Shared content** scan the available history on this device. Search terms stay on the device. The homeserver handles history requests and serves attachments, so it can observe traffic and the room being browsed. The Links tab matches visible HTTP and HTTPS links without requesting the linked sites. Media previews use available thumbnails. Missing decryption keys or limited history access can leave gaps.

Use `Ctrl+F` inside the current chat. **Search messages** (`Ctrl+Shift+F`) can also search all joined conversations, just chats or just channels. This includes archived conversations. **Saved** can browse saved messages across rooms even when the search box is empty. The initial search and each additional step request up to 64 history events or up to six saved references per conversation in at most four conversations. Salve starts with recently active conversations, then checks earlier pages. Changing the query or closing the search discards the results and cancels pending work. Requests already sent can still reach the provider. Browsing results does not mark those conversations as read.

**Jump to date** (`Ctrl+G`) opens a local calendar. Only confirming a date sends the room ID and the timestamp for the start of the day in your local time zone to the [Matrix timestamp lookup](https://spec.matrix.org/latest/client-server-api/#get_matrixclientv1roomsroomidtimestamp_to_event). Salve looks forward for an available message, which may be on a later day. A server without timestamp lookup, missing keys or a long stretch of non-message events may prevent this jump.

**Explore public rooms** asks your Matrix provider for its public directory. Submitting the search box sends that query to the provider, just as a people search uses the provider's user directory. Room names, addresses, topics and member counts come from the directory. Review the room and its address before joining. A public join rule alone does not publish the room in the directory. See [Matrix public rooms](https://spec.matrix.org/latest/client-server-api/#post_matrixclientv3publicrooms).

**Organize channels** changes the shared [Matrix Space hierarchy](https://spec.matrix.org/latest/client-server-api/#ordering-of-children-within-a-space). Moving a channel can make its existence visible to people who can see the destination category. Membership, history and access settings belong to the channel itself. Salve adds the destination before removing the old link. If a network failure leaves a channel listed twice, retry the same move from the original location.

**Room settings → Directory** separates listing, address registration and the primary address shown to members. A room open to everyone or to requests can be listed after confirmation if the provider permits. This exposes its name, topic, picture, address and approximate membership count. Removing a listing affects only that provider. An address still works while it is registered, even when the room is unlisted. Releasing an address allows someone else to reuse it. Check old links before sharing. See [directory visibility](https://spec.matrix.org/latest/client-server-api/#put_matrixclientv3directorylistroomroomid) and [Matrix room aliases](https://spec.matrix.org/latest/client-server-api/#room-aliases).

**Create group with this contact** starts a separate room and leaves the earlier messages in the original chat. Other Matrix clients may invite people to the original room. Salve shows a group when the provider reports more than two active participants or a public join rule, even if the account still marks that room as direct. Check the membership and encryption indicators before sending sensitive information.

A room link or QR code can reveal the room ID, alias and routing servers to anyone who sees it. It does not grant access. When you follow a link from chat to an unfamiliar room, Salve asks before joining. The provider may then contact the routing servers in the link. Joining a community may also add your account to its open channels.

Requesting an invitation sends a Matrix knock. Room members may see your account ID and profile. Approval sends an invitation that you can accept or decline. Withdrawing a request does not erase events already received by other people.

## Profiles, presence and polls

**Save contact** keeps up to 200 Matrix IDs in `io.github.ctrespoo.salve.contacts`, a [Matrix account data](https://spec.matrix.org/latest/client-server-api/#client-config) entry. Your homeserver can see these IDs. Other users do not receive the list, an invitation or a notification. Simultaneous edits on separate devices can overwrite one another. Ignoring someone hides the entry in the picker. Remove it from the profile to forget it.

The **Contacts** tab filters saved IDs and known names on this device. The **Matrix directory** tab sends searches to the homeserver. A full Matrix ID or profile link can trigger a federated profile lookup. Salve never imports the system address book. The **In common** tab only includes memberships already known to the device.

The **Share contact** picker filters your saved contacts and existing direct chats locally. Review the destination and encryption status before sending. The message contains a public Matrix profile link. It does not include your address book, the local display name or a copy of the photo. Recipients can open the profile or forward the link. Salve displays a standalone profile link using data available locally and requests the public profile when you open it.

**Open in Salve Web** changes both the room QR code and the link you copy. Without this option the link uses [matrix.to](https://spec.matrix.org/latest/appendices/#matrixto-uri). The Web link uses the same room address and routing hints after the `#` in the client URL. Browsers omit that fragment from the HTTP request. The hosting origin still serves the client code. Use a host you trust. On startup Salve removes the fragment from the current history entry, holds the address in memory through sign-in, then asks before joining. A copied URL, browser history or a QR scanner could retain the original link. Closing or reloading Salve before confirming can discard the pending address.

In compatible browsers, **Share via…** on a room or profile QR code opens the [system sharing menu](https://developer.mozilla.org/en-US/docs/Web/API/Navigator/share). It passes only the displayed link. The system and the app you choose can then process that address. Dismissing the menu leaves the code available and does not copy the link.

A profile QR code is generated on your device. It contains a public [matrix.to link](https://spec.matrix.org/latest/appendices/#matrixto-uri) with the account ID. Anyone with the code can open that profile. Scanning a profile code does not verify your contact's identity. Use the separate verification action to compare devices.

In a joined group or channel, choose **Room settings → My nickname**. Saving changes your [room membership](https://spec.matrix.org/latest/client-server-api/#mroommember). Other members and the provider can see that name, even when the room encrypts messages. The user ID stays the same. Changing the account's public profile later can overwrite a nickname. **Use profile name** copies the current name into the draft. Save to publish it. Salve appends the Matrix ID to a name when the SDK reports a [name collision](https://spec.matrix.org/latest/client-server-api/#calculating-the-display-name-for-a-user).

Treat the Matrix display name and avatar as public. On supporting providers, saving the public style writes `io.github.ctrespoo.salve.profile`. It includes a bio, built-in cover, palette, gradient, personal decoration and up to two extra plain-text details. Clients can ignore this field. Public profile data can be copied and cached. Salve keeps recent public styles in memory for quick reopening. Saving your public profile replaces that preview. Device drafts and styles received from contacts stay separate. See the [Matrix profile fields capability](https://spec.matrix.org/latest/client-server-api/#mprofile_fields-capability).

The **device copy** is a separate style in this Matrix account's local SDK store. Salve protects the copy with Windows DPAPI before writing it to SQLite. The Web client uses the SDK's encrypted IndexedDB storage. Scripts on the same origin can also access the session record. Salve opens that editor if the server explicitly lacks support. A capability error leaves the public save unavailable. Changing capabilities never publishes a local draft. A new device or fresh sign-in does not automatically recover a device copy. Restoring defaults and saving removes Salve's known style settings. Salve keeps unknown extensions when editing.

**Share local style with contacts** starts off separately from availability. Turn it on in **Settings → Privacy** or in the device copy editor to request and answer requests from eligible contacts. Both people need to opt in and meet the same contact, direct chat, device and block checks described below. If Salve can no longer read the contact list, the last readable copy can still appear on screen but cannot authorize either extension. Opening a card with no public style can reveal that you are using Salve. One encrypted request can reach several signed devices. The newest valid reply stays in memory for at most two minutes. Salve does not subscribe to future changes. Blocking someone, losing the direct chat, signing out or turning sharing off discards that cache. A contact can keep a copy outside Salve. Appear offline stops both requests and replies on this device.

Selecting a photo, GIF or banner uploads the file immediately to the Matrix media repository, even before saving an edited style. The provider receives the file and any embedded metadata. A public style publishes the media references. A contact-only copy limits who gets the references from Salve. People can pass on those references and files. Cancelling an edit or removing a link leaves the uploaded file on the provider. Use the built-in art if you want to avoid uploading media. Viewing a card can request its files from your provider, which can fetch remote media through federation.

In **My profile → Availability**, choose Online, Away, Busy or Appear offline. Busy requests Online on Matrix and has no effect on notifications or Do Not Disturb. Salve restores this device’s selection before starting sync. Your Matrix server and other devices can report a different state. **Appear offline** requests offline presence and clears the status message. It does not hide activity such as sending messages, joining calls, typing or sending receipts.

Treat a [Matrix presence message](https://spec.matrix.org/latest/client-server-api/#presence) as visible to people who share rooms with you. It is separate from the bio. Salve asks your provider for it while connected and does not save its text with the login. The app refreshes presence for up to 50 recent direct contacts and up to 50 members per open member list on supporting providers. A profile lookup can also request presence.

### Optional contact availability

**Settings → Privacy** offers contact availability, off by default on each device. Both people must save the other contact, opt in and have a joined invite-only direct chat with each other. Saving someone alone does not confirm a friendship. An ignored user is ineligible. Opening a focused chat or card can send a request even with native presence, so compatible contacts can show Busy. A request reveals use of Salve. It can reach an account that has not opted in. Ineligible recipients send no reply or reason.

Requests and replies use encrypted [Matrix device messages](https://spec.matrix.org/latest/client-server-api/#send-to-device-messaging). The server sees routing, device IDs, timing and volume. A request names the existing direct room inside the encrypted payload. Availability replies carry the manual selection without the Matrix status text. The receiving client requires an Olm device authenticated by the SDK, signed by its owner's identity and currently eligible. Owner signing does not establish that you personally verified the identity. Verify contacts separately.

Interest lasts at most two minutes. Closing the view stops renewals. The app does not poll the contact list or publish availability in a room. A focused device can reply while open, then send changes to the requesting device within its window. Appear offline suppresses supplementary requests and replies, without a final update. A previous signal can remain until expiry. One invisible device does not clear other devices' signals. Silence can mean a closed app, unavailable keys, a privacy choice or an incompatible client. It never establishes offline status. Delivery receipts, messages, typing and voice work independently.

### Polls

Polls use the [MSC3381 event family](https://github.com/matrix-org/matrix-spec-proposals/pull/3381) supported by the Matrix SDK. A ballot identifies its sender. Hiding results until closure is a display choice. Other clients or participants with access to the events can count votes earlier. Changing or withdrawing a vote changes the current count and does not erase previously transmitted events.

## Community tags and badges

Open a member's card from a community to see the community name, its tag and that person's verified badges. Select the community row to check its exact Matrix ID or learn what a badge means. Names and tags can repeat. Badges describe contributions and grant no permissions. Global profile links and direct chats omit these affiliations.

Administrators can open a card from **Members**, edit the tag shared by everyone or choose **Badges** for that member. Review the proposed changes before confirming. If the Space permits ordinary members to publish these events, enabling tags and badges requires a separate confirmation to raise the two event thresholds to 100. The client preserves stricter thresholds and unrelated settings. Check who can edit the Space's power levels first.

After publishing a tag, administrators can select **Badges → Create badge**. Each Space can have 24 custom badges alongside the three built-in ones. Give each a name (up to 24 characters), a description (up to 96 characters) and one of six colors. Without an image the badge shows its initial. The editor accepts PNG or JPEG files up to 4 MiB and 4096 pixels per side. It crops the center square locally and sends a static 192 × 192 PNG without the original filename or metadata only after confirmation. This image is unencrypted Matrix media. Anyone with access can copy it and servers can retain it after deletion.

Creating a badge does not give it to anyone. Select one or more badges on a member's card and review the changes. Editing a design updates it for everyone who has it. Deleting it removes it from current profiles. Reusing its name creates a new badge with no recipients. If permissions change, Salve can no longer verify the previous catalog. After republishing the tag, an administrator can explicitly reset that catalog. This discards all custom designs.

The tag, catalog and assignments are [Matrix state events](https://spec.matrix.org/latest/client-server-api/#put_matrixclientv3roomsroomidstateeventtypestatekey). They are visible to the provider and to anyone with access to that state, including through federation, even if chat messages are encrypted. An assignment identifies the recipient and its sender. Removing the tag, revoking a badge or leaving does not erase earlier events or copies. Avoid issuing a badge if it could expose a sensitive affiliation.

Salve hides unverified recognition, including after loss of access or an issuer leaving. Changing the power levels requires publishing the tag again. Publishing a new tag invalidates earlier badges. A new membership event, including a rejoin or a name or photo update in that Space, requires issuing that member's badges again. Offline or incompatible clients can still display ordinary profiles.

## Voice notes

Select the microphone in a chat to record. Canceling the prompt or leaving that chat invalidates pending microphone access. Leaving a recording, switching to another window or joining a call pauses an active recording. Returning leaves the recorder paused until you choose to resume. Review the destination before sending. A paused recording stays in memory and may keep the system's microphone indicator visible. Use the trash button to discard it.

Playing a voice note can download the file from your provider. The playback controls follow you to other chats. Select the sender to return to the message or close the player to release the audio. Joining a call or starting a recording interrupts playback. Playback speed is a device preference. Closing the player cannot remove the original message or any copies in the Matrix cache.

## Microphone and push to talk

The options in **Settings → Voice and video** apply to this device. **Join calls muted** keeps your microphone off until you turn it on. **Push to talk** starts each call muted and lets you speak by holding the microphone button or F8 in the focused Salve window. Release to mute. A press ends after one minute, on focus loss, on deafening or if the call disconnects. Switching the mode during a call leaves the microphone muted. Your screen or program audio is a separate capture.

If the browser asks for microphone access, let go, answer the prompt and press again. Permission can be granted after a key release. Salve discards a late track before publishing it. Other tabs and apps can still use the same hardware.

**Echo cancellation** and **Noise suppression** start enabled. On Windows, WebRTC uses the audio Salve plays during a call to reduce speaker echo at the microphone. Windows calls use local WebRTC and RNNoise filters to reduce steady noise and short clicks. Voice notes use WebRTC noise suppression. In a browser, Salve requests the selected filters from the audio device. Support varies. If the browser cannot change a live filter, Salve can briefly restart the input on the existing call. A muted microphone stays off. These settings leave screen-share audio alone.

The speaking indicator uses short audio samples from the current input and received voices. The client falls back to activity reported by the media service when local measurements are unavailable. The indicator does not confirm another participant heard you.

## Screen sharing privacy

In **Settings → Privacy**, **Screen sharing privacy** is on by default. When you share through Salve, the app pauses new message and incoming call alerts, clears the external unread count and replaces chat list previews with a hidden label. This also covers drafts, typing and pending uploads in that list. The protection follows your own capture during startup and reconnection. Watching another person's stream leaves your alerts alone.

The Windows client asks the system for permission to hide the capture border when you start sharing. If the OS requires a border or you decline, the share can continue with the border. Browser and system capture indicators follow their own rules. Check the in-call sharing controls to see what Salve is broadcasting.

Stopping capture restores your normal notification settings, including any active Do not disturb timer. Messages continue to arrive. Previously displayed notifications, names, avatars, in-app unread numbers, open conversations, other windows and alerts from other programs can still be seen. Share one window when possible. The client cannot detect screen sharing started in another app.

To hide chat list content even when you are not streaming, turn on **Hide previews in the chat list**. Notification content outside the app has a separate preference under **Notifications**.

## Notification inbox and system alerts

In **Settings → Notifications → Keyword alerts**, choose up to 32 words or phrases, each up to 50 characters. Salve creates [Matrix content push rules](https://spec.matrix.org/latest/client-server-api/#push-rules) for this account. The provider and your other signed-in clients can read the phrases, including words you want to hear about in encrypted conversations. Avoid adding secrets. In encrypted chats, Salve can match after local decryption. The server's notification history can differ from the alerts shown on the device.

The list shows enabled Salve rules. Removing an entry leaves other clients' rules intact. Changes can take a sync cycle to reach another device. Wildcards are unavailable. A muted chat, Do not disturb or disabled operating system permission can still suppress an alert.

Open the bell (`Ctrl+Shift+Space`) for recent [Matrix notifications](https://spec.matrix.org/latest/client-server-api/#get_matrixclientv3notifications). The provider decides which notifications to keep. Salve looks up message references using current room access, decrypts on the device where possible and filters the current page. Merely browsing does not send read receipts. The read flag comes from the provider. Opening the original chat or thread applies normal read behavior.

**Show unread count outside Salve** puts a number in the tab or window title. Windows also shows it on the tray icon’s tooltip, and compatible installed Web apps use the [Badging API](https://developer.mozilla.org/en-US/docs/Web/API/Navigator/setAppBadge). It includes messages in joined conversations and channels, including archived chats. Muted rooms contribute nothing and mentions-only rooms count highlights. Marking a chat unread by hand adds no message. The number is visible to anyone who can see the device. This preference is on by default and independent of notification previews. Turn it off in **Settings → Notifications** to hide it. External counts can lag behind when a browser is suspended or closed.

**Do not disturb** pauses message and incoming call alerts on this installation. It does not decline calls, change presence or stop delivery. Timed pauses expire even if Salve was closed. The external count disappears until alerts resume. Use the bell with a slash to turn an active pause off. On Windows, right-click the tray icon to pause alerts for an hour or resume any existing pause.

While the app is running, a notification click can open the corresponding conversation. Salve keeps a short-lived association with the most recent 20 notifications. The click cannot start or answer a call. It brings Salve forward without switching chats during a prompt or recording. Signing out clears the association and requests dismissal of retained alerts.

Notification previews can reveal names and messages on a lock screen. Turn off previews to use a generic message. Muting a room affects notifications independently of sync and delivery. The Web client requests permission through an explicit action. It needs a running page for incoming events. Salve operates no push gateway for closed browsers.

## On this device

**Windows.** Preferences, session data, SDK databases and rotating diagnostic logs normally live under `%APPDATA%\Salve`. The Windows log file records the build version, time, log level, source module, line and static application messages. It omits formatted runtime values and third-party logs. Older versions and other tools can have different logging policies. The SDK uses a passphrase for its local stores. The session record and database passphrase use [Windows DPAPI](https://learn.microsoft.com/en-us/windows/win32/api/dpapi/nf-dpapi-cryptprotectdata). Anyone controlling the signed-in Windows account may still access that account's data. A custom `SALVE_HOME` changes the storage location. The installer lives separately. Do not assume that uninstalling removes account data or revokes a session.

By default, closing the window on Windows keeps Salve, sync and calls running in the notification area. You can disable this in Settings. Use the tray menu to quit. Startup at Windows sign-in is a separate per-user setting. The installer turns it on and you can disable it in Salve or in Windows Settings. Take special care with active microphone, camera and screen shares before hiding the window. Choose a single window when that is all you want to share.

**Web.** The client uses IndexedDB for its Matrix stores and browser local storage for settings and the session record, including credentials needed to restore the session. Any script allowed to run on the same origin can potentially read that storage. A different URL path on the same domain does not isolate it. Prefer a dedicated HTTPS origin controlled only by trusted maintainers. The Pages build uses the provider's browser login. This avoids entering a Matrix password in the app but cannot isolate the returned session from other scripts on its origin. See [MDN's same-origin policy](https://developer.mozilla.org/en-US/docs/Web/Security/Defenses/Same-origin_policy).

**Offline Web files.** On a supported browser, **Settings → About Salve → Save app offline** registers a [service worker](https://developer.mozilla.org/en-US/docs/Web/API/Service_Worker_API/Using_Service_Workers) scoped to this Web deployment. The browser saves a versioned copy of the client, including one WebAssembly variant for your browser. The worker checks an exact list of static resources. It does not add Matrix requests, message attachments, credentials or OAuth callbacks to its cache. Messages and keys have their own storage as described above.

**Remove offline copy** unregisters the worker and removes that deployment's application caches. This keeps the Matrix session and its local data. Closing all Salve tabs allows a staged update to take over. Browsers can evict cached files, and saving the application is not a backup of encrypted history. The browser can still offer [installation](https://developer.mozilla.org/en-US/docs/Web/Progressive_web_apps/Guides/Making_PWAs_installable) separately.

Sign out on a shared machine. Sign-out attempts to invalidate the remote session and delete the local session store. If the provider is unreachable, review active devices at the provider. Removing a local session does not delete the Matrix account, other people's copies, downloads or server-side history. Check recovery first if you need access to encrypted conversations on a new device.

## Reporting problems

Use the [security reporting instructions](../SECURITY.md). Reproduce issues with a disposable account if possible. Review log extracts and screenshots before sharing. Remove identifiers, provider URLs containing parameters, access tokens, recovery keys, invite links, email addresses and private conversations. Never attach a profile folder or browser database.
