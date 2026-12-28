<p align="center">
  <img src="design/brand/icon-128.png" width="88" height="88" alt="Salve">
</p>

# Salve

[Português do Brasil](README.pt-BR.md) · [Contributing](CONTRIBUTING.md) · [Translations](docs/translations.md) · [Development](docs/development.md)

Chat with a friend, leave a voice note for the group and meet up in a community voice channel. Salve brings these conversations to one Matrix account on Windows and the Web. The artwork, sounds and Brazilian Portuguese interface grew out of everyday life in Brazil. English is included.

**[Open Salve Web](https://ctrespoo.github.io/salve/web/)** · **[Get Salve for Windows x64](https://github.com/ctrespoo/salve/releases/latest/download/Salve-win-Setup.exe)** · [Take the tour](https://ctrespoo.github.io/salve/) · [Release notes](https://github.com/ctrespoo/salve/releases/latest)

Choose **Create account** to get started with matrix.org. Already use another provider? Open **Advanced** and paste your Matrix ID. The hosted client opens your provider's sign-in page. For a provider that only accepts a password in the app, use Windows. On a phone, open Salve Web in your browser. Native Android and iOS apps are on the [roadmap](docs/product.md).

![A private chat in Salve with a photo, voice note and reply, using fictional accounts](design/previews/chat-en.png)

## What you can do

New to Matrix? Select **Quick guide** at sign-in or press `F1` in Salve. It covers accounts, chats, communities and privacy without opening another site.

### Messages and groups

- **Talk to someone** in a direct chat or start a group. Reply, react, edit and format text. Hide a spoiler with `||double bars||`. Select up to 32 messages to copy, save or forward.
- **Send a voice note** from your computer. Keep listening while you switch chats. Share photos and files, then add or edit a caption without uploading again. In the preview, you can create a [copy without camera metadata](docs/privacy.md#files-and-photos). Send stickers from Salve or a community pack, or turn a photo into a sticker.
- **Type `/` for shortcuts** such as `/poll`, `/nick` and `/date`. Use `/me waves` for a [Matrix action](https://spec.matrix.org/latest/client-server-api/#memote) or `//me waves` for literal text.
- **Make plans together** with polls, pinned messages and discussion threads. Filter the thread list to those you’ve joined.
- **Share a meeting point** with `/location`. Review the destination before sending. Maps open only on request.
- **Share a contact** with the **+** button. Check who will receive the profile link before sending. Save contacts to your Matrix account or show a QR code for a profile or room. Room links can take a friend straight to Salve Web for a join confirmation.

### Finding things again

- **Organize your inbox** with personal lists, pinned chats, favorites and archives. These choices and private bookmarks sync across your Salve devices. Drafts stay on the device where you wrote them.
- **Message yourself** to keep notes, links, recordings and files in an encrypted chat across your devices.
- **Switch conversations** with `Alt+↑/↓`. Add `Shift` to jump between unread chats or channels in the list. These shortcuts skip voice rooms and invitations.
- **Search locally** with `Ctrl+Shift+F` across chats, channels and saved messages. Use `Ctrl+F` in a conversation or jump to a date with `Ctrl+G`. Browse shared media and links or open a Matrix link with `Ctrl+K`.

### Communities and calls

- **Explore public rooms** on your Matrix provider and request invitations where supported. Organize a community with Matrix Spaces, categories, channels, roles and moderation. Reorder categories, move channels and manage short addresses and directory listings.
- **Share with fewer interruptions.** By default Salve pauses alerts and hides chat list previews during your screen share. Open conversations stay visible. See [screen sharing privacy](docs/privacy.md#screen-sharing-privacy).
- **Meet in a voice channel** with a compatible MatrixRTC provider. Share a window, choose a stream to watch or keep chatting alongside the call. The speaker indicator follows the microphone input. In **Settings → Voice and video**, adjust echo cancellation and noise suppression, join muted or use F8 for push to talk.

### Your profile and devices

- **Choose your look** with light and dark themes, four illustrated chat backgrounds and a nickname for each group or channel. Set a public name and photo. Add a bio and cover where supported.
- **Choose what gets your attention.** Check mentions in the notification inbox (`Ctrl+Shift+Space`), set keyword alerts and control notification previews and read receipts. Pause alerts with Do not disturb, or hide just the unread count on the window or tab. On Windows you can pause or resume alerts from the tray menu.
- **Use the Web app on your phone.** Install it from the browser menu where supported. Save the app files in **Settings → About Salve** for offline startup.
- **Keep Salve running in the background on Windows.** Enable the tray icon and sign-in startup separately. Quit from the tray to close the process.
- **Review your devices** and sign out another session on password-based accounts. Browser logins use the provider’s management page where available.

Salve connects directly to your Matrix provider. You need a homeserver with sliding sync. Voice, video and screen sharing also need a compatible MatrixRTC service with a LiveKit SFU. Salve does not operate a messaging service, route calls through GitHub or connect to WhatsApp or Discord accounts.

## Try it locally

On a Windows x64 machine with stable Rust, the MSVC C++ build tools and a Windows SDK, run the following in PowerShell.

```powershell
./scripts/setup.ps1
cargo run --locked -p salve-desktop
```

To explore with fictional people and local media, run `cargo run --locked -p salve-ui --example demo -- en`. Leave out `en` for Portuguese. The demo has no Matrix login.

For the static landing page and Web client, run `./scripts/web.ps1 -Pages`. Serve `dist/pages` over HTTP on localhost or HTTPS on a dedicated origin. The landing page is at `/` and the app is at `/web/` relative to that directory. Opening the HTML directly from disk will not load the app. The Pages build uses the provider's browser-based login.

Read the [build and test guide](docs/development.md) for prerequisites, local accounts, verification and optional tools. No Docker container is needed to run or distribute Salve.

## How message status works

| Indicator in a direct chat | Meaning |
| --- | --- |
| Clock | Queued or sending |
| One check | The Matrix homeserver accepted the message |
| Two checks | A compatible recipient device acknowledged the message |
| Two highlighted checks | The recipient sent a public read receipt |

Device delivery is a Salve extension. Other Matrix clients can jump directly from one check to a read receipt. Missing receipts never prove that a message was unseen. See [privacy and interoperability](docs/privacy.md) for the data exchanged and its limitations.

## Project guide

- [Product goals and validation](docs/product.md)
- [Architecture and workspace map](docs/architecture.md)
- [Running integration tests](infra/dev/README.md)
- [Static hosting and signed updates](docs/releases.md)
- [Reporting security issues](SECURITY.md)
- [Artwork and third-party notices](design/ASSETS.md)

## License

Salve is available under the [MIT License](LICENSE). Bundled third-party code, fonts, icons and data keep their own licenses. See [third-party notices](THIRD_PARTY.md).
