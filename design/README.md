# Designing Salve

[Current demo](previews/) · [Design tokens](tokens.json) · [Sound map](sounds/events.json) · [Asset sources and licenses](ASSETS.md)

![Salve’s smiling speech bubble, wordmark, type and colors](brand/identity.png)

Salve takes its name from a greeting. Imagine someone on a rooftop waving to a neighbor. The two rays above the speech bubble echo that gesture. The yellow action color, rooftop silhouettes, sea, gardens and party lanterns carry that identity across languages.

The four conversation styles pair an outgoing bubble color with optional [line art](art/). Backyard uses the original gold. Coast pairs a fishing raft and waves with blue, Forest uses leaves and green, and Festival brings pennants and bonfires to a purple background. The setting changes private and group conversations. Preserve the contrast of timestamps and the read indicator in both themes.

## Start with the running client

Look at [a private chat](previews/chat-en.png), [a community](previews/community-en.png) and [a shared screen with chat](previews/stream-en.png). These are captures of the [GPUI demo](../crates/salve-ui/README.md) with fictional participants. Use the demo to review interactions. Use the [local lab](../infra/dev/README.md) to check actual messages and calls.

The [original gallery](index.html) contains 29 static studies in two themes. Open it locally, use the arrow keys to change scenes, and press T to switch themes. When designs differ, follow the [current product direction](../docs/product.md) and [privacy behavior](../docs/privacy.md).

| Flow | Gallery scenes |
| --- | --- |
| Sign-in, provider selection, registration, browser authorization | 01, 02, 21, 28 |
| Direct messages, groups and incoming calls | 03, 20, 22, 29 |
| Community channels, voice and watching a stream | 04–06 |
| Picking a source, sharing audio and recovering from a stopped stream | 07–09, 25, 26 |
| Membership and moderation | 10, 11 |
| Appearance, device verification, recovery and sound | 12–14, 27 |
| Empty, syncing, offline, failed and updating states | 15–19 |
| Localized sign-in and stream layouts | 23, 24 |

## Interaction principles

- A list of chats should let people recognize the sender, preview, time and unread state at a glance. Opening that list should keep conversations unread. Give pinned chats priority and provide separate filters for favorites and personal lists.
- Use bubbles for conversations and a clear author line in channels. A single check, a double check and a highlighted double check distinguish sent, delivered and read. Keep a readable label or explanation available for each state.
- Keep a topic beside the main history where space permits. On a narrow display the topic owns the screen until the user goes back. Preserve both drafts independently.
- Identify active voice participants and broadcasts in the channel list. Leave the bottom controls for the user's own call. Watching a broadcast, joining voice and sharing a screen each need an explicit choice.
- On touch screens, opening a chat keeps the keyboard closed. Long pressing a message opens its actions. Sliding to reply must coexist with vertical scrolling.
- Use short, direct language. Keep permission prompts and recovery warnings literal. Preserve people's names, room titles and messages in their original language. See [adding a locale](../docs/translations.md).

## Layout and motion

The design studies use a four-pixel grid. Leave 8 logical pixels between an icon and its label, 12–16 inside a control and 20–24 between sections. In the wide reference layout the navigation rail takes 80 pixels, the list 326 and the conversation fills the remainder. Limit long bubbles to a readable measure. At narrow widths, prioritize the active conversation, its header and the composer. Test the virtual keyboard, landscape orientation and increased pixel density.

Use distinct labels for leaving a call, stopping a local share and closing a remote stream. Stopping a share keeps the conversation open. If a shared window disappears, remove the frame and explain how to choose a new one.

Keep keyboard focus visible. On dismissal, return it to the control that opened the overlay. Use short transitions and respect reduced motion. Reserve the space occupied by a button label during a pending request so surrounding actions stay put.

## Color and type

Use the sRGB values in [tokens.json](tokens.json). Yellow marks the primary action and current destination. Leave room for photos, avatars and video to carry most of the color. Pair status colors with shape, text or an icon. The design targets a contrast ratio of 4.5 to 1 for normal text and 3 to 1 for functional outlines.

| Role | Dark | Light |
| --- | --- | --- |
| Rail, sidebar, conversation | `#14151B` · `#1C1D25` · `#22232C` | `#F0EFF3` · `#F9F9FB` · `#FFFFFF` |
| Panel, control, hover | `#2B2D38` · `#333541` · `#393B49` | `#F2F2F6` · `#E9E9F0` · `#E2E2EB` |
| Text and secondary text | `#F7F7FA` · `#B2B4C4` | `#191A22` · `#56596B` |
| Selection text and surface | `#FFD052` · `#463C27` | `#845100` · `#FFF2C6` |
| Outgoing message | `#514329` | `#FFE9A4` |
| Speaking or success | `#64DFB0` | `#096849` |
| Error | `#FF9394` | `#B01E38` |
| Field outline | `#696D80` | `#858593` |
| Focus | `#9EC8FF` | `#215BBB` |

Set `#17181E` text on the `#FFCA38` primary action. Use [Manrope](fonts/Manrope.ttf) with system fallbacks for other scripts and emoji. The [brand assets](brand/) include wordmarks for both themes and small-size variants of the app icon. Use round avatars for people and chats, rounded squares for communities, and a consistent stroke weight for [icons](icons/).

## Sound and review

Keep the [sound cues](sounds/) brief and distinguish messages, incoming calls and call controls. Every important cue needs a visible equivalent when sounds are muted.

Review changes in both themes and both bundled languages. Include a narrow window, keyboard-only operation, touch, reduced motion, silent mode, long names, slow synchronization and a disconnected provider. A screenshot can establish layout. Verify media, encryption and cross-device behavior with separate clients.
