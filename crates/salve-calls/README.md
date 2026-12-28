# salve-calls

Media engine behind [CallEngine](src/engine.rs). The [Matrix core](../salve-core) owns membership, access tokens, key distribution and rotation.

| Target | Implementation |
| --- | --- |
| Windows | [Native engine](src/native) with the LiveKit Rust SDK, WebRTC, WASAPI, Windows Graphics Capture and Media Foundation |
| Web | [Rust bindings](src/web.rs) and a [JavaScript bridge](js/bridge.js) to the bundled LiveKit browser SDK |

## Integration

`Engine::new()` returns an engine and an event queue. Connect once per SFU and publish to one of them. Participant state such as deafening travels over the LiveKit data topic `salve.state`. Deliver remote media keys as soon as they arrive. A local key becomes active through `use_sender_key`.

Windows exposes `VideoMethod::Frames`. The local share preview samples the current captured frame without blocking publication. Viewers use the remote track. Web uses `Overlay` and requires a media encryption worker relative to the Web client directory. [The Web build](../../scripts/web.ps1) copies `js/dist/e2ee-worker.mjs` as `salve-e2ee-worker.mjs`, including on subpath deployments. The content security policy needs the WebAssembly, worker and secure SFU connection directives in the application HTML.

A momentary press is scoped to the connected room by the call actor. Windows checks a capture permit before handing each audio block to WebRTC. Muting revokes outstanding permits even when publication is blocked. The Web bridge [owns the microphone track](js/microphone.js) and reuses the published sender. A canceled permission request cannot publish a new track.

## Voice and capture

The [Windows audio processor](src/native/processing.rs) uses a playback reference for echo cancellation and processes the microphone in 10 ms frames. Voice notes use the noise filter without a playback reference. The [browser controller](js/microphone.js) verifies live constraints when the browser exposes their state. If needed, it restarts capture on the existing sender. A release invalidates a pending track immediately.

[Windows](src/native/voice.rs) and [Web](js/activity.js) report changes in activity from microphone audio. The detector ignores DC offsets and single-sample clicks. Hysteresis and a short hold bridge gaps between syllables. Screen audio never drives the speaking indicator. An unavailable measurement allows the call state to use the SFU speaker list.

[Windows capture](src/native/screen.rs) requests borderless capture only when someone starts a share and Windows supports the option. Denied access falls back to the system border. Keep Salve's own sharing and stop controls visible.

## Development

- Run `./scripts/setup.ps1` for the Windows SDK dependencies. Add `-WithSfu` for a local SFU.
- Run `node --test crates/salve-calls/js/bridge.test.js crates/salve-calls/js/microphone.test.js crates/salve-calls/js/activity.test.js` from the repository root to simulate delayed permissions, publication failures and connection drops without opening an audio device.
- Run `node scripts/test-voice.mjs` after installing the browser test dependencies. It exercises the compiled bridge with a synthetic Web Audio source and no media server.
- After changing the bridge, run `bun install --frozen-lockfile` and `bun run build` in `crates/salve-calls/js`. Commit the updated `dist` bundle. A normal contributor build uses those bundled files without Bun. Refresh [third-party notices](../../THIRD_PARTY.md) if dependencies change.
- Use [the local test lab](../../infra/dev/README.md) for synthetic cross-platform media and a generated screen-share fixture. [Optional hardware interop tests](tests/interop/run.mjs) access real devices. Run those only with explicit consent in an isolated session.
