# Product direction

Salve is a free, open-source Matrix client for everyday conversations and communities. A person should be able to start with one private chat, invite a few friends to a group, and later organize channels and join voice rooms with the same account. People who only use direct messages can ignore communities entirely.

The reference experience is the familiarity of WhatsApp chats and Discord voice channels. Salve has its own identity, inspired by the rooftops, coast, gardens, colors and conversation of Brazil. Artwork and examples can be local to Brazil while navigation, names, typography and layouts should work across languages. The interface ships in Brazilian Portuguese and English. [New translations are welcome](translations.md).

## The experience to protect

Opening the app starts with matrix.org. Keep server selection under **Advanced** and show the actual provider whenever the person chooses a different one.

Two friends arrange a game in a direct chat. One sends a voice note. Later, they open their community, see who is in voice and join without ringing every member. A friend shares the game window. They choose to watch, keep talking and reply to a text channel alongside the stream. When the stream stops, the call continues. Everyone can come back to the same room tomorrow.

Use this journey to evaluate changes. Check the following details on Windows and the Web.

- **Chat.** Starting Salve should leave the inbox unread. Users can pin chats, filter favorites and include a chat in multiple personal lists. People can search across chats, channels and saved items while keeping search terms on their device. The active conversation, composer and pending messages stay accessible. A read indicator reflects what a client actually reported. A private chat needs no phone number from Salve. Providers may still set their own registration requirements.
- **Group.** People can return to a discussion from the group's thread list, invite friends, record voice notes, share files, decide with a poll, pin messages and return to a search result. Distinguish a private saved message from a pin shared with the room. Archiving keeps unread counts and notification preferences intact.
- **Community.** A Matrix Space groups rooms. Permissions belong to each room. A category, channel name or community role alone never grants access. Keep administrators informed when only some channels were updated.
- **Calls.** Show who is present in the channel list. Joining and watching are user choices. Distinguish connecting, opening a microphone, being muted and losing permission. Show speech activity from the audio path as soon as possible. A person scrolling through a text chat should see persistent call controls only when involved in a call. Capture always requires an explicit action. A push-to-talk press must end on release or loss of focus. Canceling a picker or losing a window should leave the voice conversation intact.
- **Profile.** Let members choose a nickname for each group or channel and keep the Matrix ID available. Show a useful identity card with a name, avatar and Matrix ID. Offer public bios and cover art where the provider accepts extended profile fields. Name, ID and membership remain useful when those fields are missing. Make it easy to open a profile from a Matrix link, find groups in common, save someone to an account-wide address book and share a public profile by QR code.
- **Privacy.** Explain encryption, verification and recovery in context. Background operation and sign-in startup are separate opt-ins. Keep the choice to display notification contents independent of those preferences.

## Boundaries

The project ships a client. Users choose compatible Matrix homeservers, and federation follows the policies of those servers. Creating a community does not require running a server. Changing the server part of a Matrix ID changes the identity. Salve does not promise account migration, access to encrypted history without the keys or a bridge to other networks.

Messages should still work when a provider has no compatible MatrixRTC service. Group media depends on the provider's authorization service and LiveKit infrastructure. Indicate limitations before screen sharing, particularly when capturing program audio is unavailable. See [architecture](architecture.md) and [privacy](privacy.md).

## Real-world validation

The local integration suite uses disposable accounts, a controlled network and synthetic media. It is useful for reproducing changes. Record real-world validation separately.

1. Use three or four consenting testers, including at least two independently operated, federated providers. Check login, cross-device verification and history recovery.
2. Create a Space with text and voice channels. Invite the group, test restricted access with a member lacking permission, then change a role and check every affected room.
3. Start a call from Windows and join from the Web. Test microphone, headphones, camera, late join, device switching, ending a call and leaving other participants connected.
4. Share a moving game window with at least two viewers. Compare preview and remote readability. Check whether both hear speech and program audio, whether headphones change echo and how the preview behaves when hidden and restored.
5. Stop and restart sharing, close the source window and interrupt the network. Check that capture never resumes unexpectedly. Exercise denial of capture permission.
6. Repeat from different Brazilian residential and mobile networks. Record visible delay, freezes, intelligibility, frame rate, resolution and provider limits. Avoid publishing performance promises based on lab fixtures.
7. Test an upgrade from a signed previous Windows build, opt-in tray behavior after reboot, browser storage on a dedicated HTTPS origin, narrow screens, keyboard navigation and both locales. Use accounts and machines reserved for testing.

## After desktop and Web

Native Android and iOS apps remain future work. Reuse the Matrix contracts and localized content. Evaluate the rendering layer, OS call integration, locked-screen notifications, store distribution and background capture on each platform first. A responsive Web layout alone does not establish native mobile support. Any new dependency on a notification gateway needs a separate privacy and hosting decision.
