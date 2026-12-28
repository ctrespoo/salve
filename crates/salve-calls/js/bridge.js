// Bridge between the Rust engine in src/web.rs and livekit-client. Methods are synchronous to preserve user
// activation. Events return through onEvent as JSON.
import {
  BaseKeyProvider,
  ConnectionErrorReason,
  ConnectionQuality,
  ConnectionState,
  DisconnectReason,
  Room,
  RoomEvent,
  Track,
  createLocalScreenTracks,
} from 'livekit-client';
import { VoiceMeters } from './activity.js';
import { Microphone } from './microphone.js';

// Same input format as Element Call. Pass 32 raw bytes of HKDF key material.
class MatrixKeyProvider extends BaseKeyProvider {
  constructor() {
    super({ ratchetWindowSize: 10, keyringSize: 256 });
  }
  async setRaw(identity, index, bytes) {
    const material = await crypto.subtle.importKey('raw', bytes, 'HKDF', false, ['deriveBits', 'deriveKey']);
    this.onSetEncryptionKey(material, identity, index);
  }
}

const SOURCES = {
  [Track.Source.Microphone]: 'microphone',
  [Track.Source.Camera]: 'camera',
  [Track.Source.ScreenShare]: 'screen',
  [Track.Source.ScreenShareAudio]: 'screenAudio',
};

// Keep the connection URL out of errors because it includes the token.
const detail = (error) =>
  `${error?.name ?? 'Error'}: ${error?.message ?? error}`.replace(/access_token=[^&\s"']+/g, 'access_token=..');

// Status message between Salve devices, matching src/engine.rs.
const STATE_TOPIC = 'salve.state';

const isScreen = (publication) => ['screen', 'screenAudio'].includes(SOURCES[publication.source]);

// Reject unencrypted media on an encrypted connection. Otherwise the SFU could inject media.
const trusted = (link, publication) => !link.encrypted || publication.isEncrypted;

function failureKind(error, denied) {
  if (error?.name === 'NotAllowedError' || error?.name === 'SecurityError') return denied;
  if (error?.name === 'NotFoundError' || error?.name === 'OverconstrainedError') return 'deviceNotFound';
  return 'unexpected';
}

export class Bridge {
  constructor(onEvent, workerUrl) {
    this.onEvent = onEvent;
    this.workerUrl = workerUrl;
    this.links = new Map();
    this.videos = new Map();
    this.meters = new VoiceMeters();
    this.processing = { echoCancellation: true, noiseSuppression: true, autoGainControl: true };
    this.selected = { audioinput: null, audiooutput: null, videoinput: null };
    this.senderIndex = 0;
    this.#reset();
  }

  #reset() {
    this.provider = new MatrixKeyProvider();
    this.keys = new Map();
    this.keyQueue = Promise.resolve();
    this.watched = new Set();
    this.volumes = new Map();
    this.deafened = false;
    this.senderIndex = 0;
    this.microphoneWanted = false;
    this.cameraWanted = false;
    this.share = null;
  }

  emit(event) {
    this.onEvent(JSON.stringify(event));
  }

  problem(kind, error) {
    this.emit({ type: 'problem', kind, detail: detail(error) });
  }

  get publishing() {
    return [...this.links.values()].find((link) => link.publish && link.connected);
  }

  // Connections

  connect(id, url, token, publish, encrypted) {
    this.#drop(id, null);
    this.#audioContext();
    const options = {
      adaptiveStream: false,
      dynacast: false,
      webAudioMix: { audioContext: this.audio },
      publishDefaults: { stopMicTrackOnMute: true },
      stopLocalTrackOnUnpublish: true,
    };
    const link = { id, publish, encrypted, worker: null, connected: false, meters: new Map() };
    try {
      if (encrypted) {
        link.worker = new Worker(this.workerUrl, { type: 'module' });
        // Encrypt media only. Enabling `encryption` for data would also hide deafen notices until keys
        // arrive.
        options.e2ee = { keyProvider: this.provider, worker: link.worker };
      }
      link.room = new Room(options);
    } catch (error) {
      link.worker?.terminate();
      this.emit({ type: 'disconnected', connection: id, failure: detail(error), duplicate: false });
      return;
    }
    // A missing or blocked worker would otherwise leave join pending indefinitely.
    link.worker?.addEventListener('error', (event) => {
      if (this.links.get(id) !== link) return;
      const failure = `E2EE worker: ${event.message || 'failed to load'}`;
      if (link.connected) this.problem('unexpected', failure);
      else this.#drop(id, failure);
    });
    this.links.set(id, link);
    this.#listen(link);
    this.#join(link, url, token).catch((error) => {
      // Distinguish service rejection from connectivity loss. The browser hides the WebSocket response.
      // `WebSocket` means the SFU answered the follow-up probe.
      const status = error?.status ?? error?.context?.status;
      const refused = status >= 400 || error?.reason === ConnectionErrorReason.WebSocket;
      if (this.links.get(id) === link) this.#drop(id, detail(error), false, refused);
    });
  }

  async #join(link, url, token) {
    if (link.encrypted) await link.room.setE2EEEnabled(true);
    await link.room.connect(url, token, { autoSubscribe: false });
    if (this.links.get(link.id) !== link) return link.room.disconnect();
    link.connected = true;
    // Announce existing participants first to avoid briefly displaying an empty call.
    for (const participant of link.room.remoteParticipants.values()) this.#joined(link, participant);
    this.emit({ type: 'connected', connection: link.id });
    // A missing audio device must not disconnect the call.
    if (this.selected.audiooutput) {
      await this.#switch(link, 'audiooutput').catch((error) => this.problem('deviceNotFound', error));
    }
    for (const participant of link.room.remoteParticipants.values()) {
      for (const publication of participant.trackPublications.values()) {
        this.#announce(link, publication, participant);
      }
    }
    if (link.publish) {
      // Apply the outbound key index last, after the worker has received the keys.
      await this.#applySenderKey();
      if (this.microphoneWanted) this.setMicrophone(true);
      if (this.cameraWanted) this.setCamera(true);
      this.#resumeShare(link);
    }
  }

  #listen(link) {
    const current = () => this.links.get(link.id) === link;
    const on = (event, handler) =>
      link.room.on(event, (...args) => {
        if (current()) handler(...args);
      });
    on(RoomEvent.ParticipantConnected, (participant) => this.#joined(link, participant));
    on(RoomEvent.ParticipantDisconnected, (participant) => {
      this.watched.delete(participant.identity);
      this.emit({ type: 'participantLeft', connection: link.id, participant: participant.identity });
    });
    on(RoomEvent.TrackPublished, (publication, participant) => this.#announce(link, publication, participant));
    const stopMeter = sid => {
      link.meters.get(sid)?.();
      link.meters.delete(sid);
    };
    on(RoomEvent.TrackUnpublished, (publication, participant) => {
      stopMeter(publication.trackSid);
      const source = SOURCES[publication.source];
      if (!source) return;
      if (source === 'screen') this.watched.delete(participant.identity);
      this.#removeVideo(publication.trackSid);
      const track = publication.trackSid;
      this.emit({ type: 'trackUnpublished', connection: link.id, participant: participant.identity, track, source });
    });
    on(RoomEvent.TrackSubscribed, (track, publication, participant) => {
      // Subscriptions can arrive after the user stopped watching.
      if (isScreen(publication) && !this.watched.has(participant.identity)) return publication.setSubscribed(false);
      if (track.kind === Track.Kind.Video) {
        this.#addVideo(publication.trackSid, track);
      } else {
        if (publication.source === Track.Source.Microphone) {
          const sid = publication.trackSid;
          stopMeter(sid);
          link.meters.set(sid, this.meters.watch(this.audio, track.mediaStreamTrack, active => {
            if (current()) this.emit({type: 'voiceActivity', track: sid, active});
          }));
        }
        const element = track.attach();
        element.dataset.salve = publication.trackSid;
        document.body.appendChild(element);
        this.#applyVolume(participant.identity);
      }
    });
    on(RoomEvent.TrackUnsubscribed, (track, publication) => {
      stopMeter(publication.trackSid);
      for (const element of track.detach()) element.remove();
      this.#removeVideo(publication.trackSid);
    });
    on(RoomEvent.TrackSubscriptionFailed, (sid) => this.problem('unexpected', `could not subscribe to track ${sid}`));
    const muted = (value) => (publication, participant) => {
      const source = SOURCES[publication.source];
      if (!source || participant === link.room.localParticipant) return;
      const track = publication.trackSid;
      this.emit({ type: 'trackMuted', participant: participant.identity, track, source, muted: value });
    };
    on(RoomEvent.TrackMuted, muted(true));
    on(RoomEvent.TrackUnmuted, muted(false));
    on(RoomEvent.ActiveSpeakersChanged, (speakers) => {
      this.emit({ type: 'speaking', connection: link.id, participants: speakers.map((one) => one.identity) });
    });
    on(RoomEvent.ConnectionQualityChanged, (quality, participant) => {
      if (!link.publish || participant !== link.room.localParticipant) return;
      const value = {
        [ConnectionQuality.Excellent]: 'good',
        [ConnectionQuality.Good]: 'fair',
        [ConnectionQuality.Poor]: 'poor',
        [ConnectionQuality.Lost]: 'poor',
      }[quality];
      this.emit({ type: 'quality', quality: value ?? 'unknown' });
    });
    on(RoomEvent.EncryptionError, (error, participant) => {
      const identity = participant?.identity ?? error?.participantIdentity;
      if (identity && identity !== link.room.localParticipant.identity) {
        this.emit({ type: 'missingKey', participant: identity });
      }
    });
    on(RoomEvent.LocalTrackPublished, (publication) => this.#localPublished(publication));
    on(RoomEvent.LocalTrackUnpublished, (publication) => this.#localUnpublished(publication));
    on(RoomEvent.MediaDevicesChanged, () => this.refreshDevices());
    // Signaling loss counts as an interruption even while media continues. New state cannot arrive yet.
    const reconnecting = () => this.emit({ type: 'reconnecting', connection: link.id });
    on(RoomEvent.SignalReconnecting, reconnecting);
    on(RoomEvent.Reconnecting, reconnecting);
    on(RoomEvent.Reconnected, () => {
      this.emit({ type: 'reconnected', connection: link.id });
      // Retry any screen share that could not be published during reconnection.
      if (link.publish) this.#resumeShare(link);
    });
    on(RoomEvent.DataReceived, (payload, participant, _, topic) => {
      if (topic !== STATE_TOPIC || !participant || !payload.length) return;
      this.emit({ type: 'deafened', participant: participant.identity, deafened: payload[0] !== 0 });
      if (payload.length > 1 && this.deafened) this.#sendState(link, [participant.identity]);
    });
    // Both peers can now receive messages. Sending earlier risks losing the newcomer's state.
    on(RoomEvent.ParticipantActive, (participant) => this.#sendState(link, [participant.identity], true));
    on(RoomEvent.Disconnected, (reason) => {
      const duplicate = reason === DisconnectReason.DUPLICATE_IDENTITY;
      // Before connection, `connect` reports failures with the SFU response.
      if (!link.connected && !duplicate) return;
      const failure = reason === DisconnectReason.CLIENT_INITIATED ? null : `disconnected (${reason})`;
      this.#drop(link.id, failure, duplicate);
    });
  }

  // Send `ask` to request the other device's state.
  #sendState(link, destinationIdentities, ask = false) {
    const state = this.deafened ? 1 : 0;
    link.room.localParticipant
      .publishData(new Uint8Array(ask ? [state, 1] : [state]), { reliable: true, topic: STATE_TOPIC, destinationIdentities })
      // The connection may have dropped in the meantime.
      .catch((error) => console.warn(detail(error)));
  }

  #joined(link, participant) {
    this.emit({ type: 'participantJoined', connection: link.id, participant: participant.identity });
  }

  #announce(link, publication, participant) {
    const source = SOURCES[publication.source];
    if (!source) return;
    this.emit({
      type: 'trackPublished',
      connection: link.id,
      participant: participant.identity,
      track: publication.trackSid,
      source,
      muted: publication.isMuted,
      encrypted: publication.isEncrypted,
    });
    const wanted = !isScreen(publication) || this.watched.has(participant.identity);
    if (wanted && trusted(link, publication)) publication.setSubscribed(true);
  }

  disconnect(id) {
    this.#drop(id, null);
  }

  #drop(id, failure, duplicate = false, refused = false) {
    const link = this.links.get(id);
    if (!link) return;
    this.links.delete(id);
    for (const stop of link.meters.values()) stop();
    link.meters.clear();
    for (const participant of link.room.remoteParticipants.values()) {
      for (const publication of participant.trackPublications.values()) {
        for (const element of publication.track?.detach() ?? []) element.remove();
        this.#removeVideo(publication.trackSid);
      }
    }
    if (link.publish) {
      this.#stopLocal(link);
      // Keep sharing through temporary disconnections. End it on leave or connection replacement.
      if (failure === null) this.stopShare();
      else this.#interruptShare();
    }
    link.room.disconnect().finally(() => link.worker?.terminate());
    this.emit({ type: 'speaking', connection: id, participants: [] });
    this.emit({ type: 'disconnected', connection: id, failure, duplicate, refused });
  }

  #stopLocal(link) {
    link.microphone?.stop();
    for (const publication of link.room.localParticipant.trackPublications.values()) {
      publication.track?.stop();
      this.#removeVideo(publication.trackSid);
    }
    if (this.microphoneWanted) this.emit({ type: 'microphone', on: false });
    if (this.cameraWanted) this.emit({ type: 'camera', track: null });
    this.microphoneWanted = false;
    this.cameraWanted = false;
  }

  // The published copies ended with the connection. The capture is still running.
  #interruptShare() {
    const share = this.share;
    if (!share) return;
    share.interrupted = true;
    // A copy still being published has no publication yet, so nothing else would stop it.
    for (const track of share.published) track.stop();
    share.published = [];
    if (share.track) this.#removeVideo(share.track);
    share.track = null;
    this.emit({ type: 'shareInterrupted' });
  }

  leave() {
    this.stopShare();
    for (const id of [...this.links.keys()]) this.#drop(id, null);
    for (const track of [...this.videos.keys()]) this.#removeVideo(track);
    this.#reset();
  }

  // The engine has been dropped. Stop all callbacks into Rust.
  close() {
    this.leave();
    this.onEvent = () => {};
    this.audio?.close().catch(() => {});
  }

  // Media keys

  setKey(identity, index, bytes) {
    // Copy the wasm-bindgen memory view before the first await.
    const key = bytes.slice();
    this.keys.set(`${identity}|${index}`, key);
    const own = this.publishing?.room.localParticipant.identity;
    // Storing another local key index must not change the active sending index.
    if (identity === own && index !== this.senderIndex) return;
    this.#importKey(identity, index, key).then(() => {
      // LiveKit does not signal successful decryption after failure. A wrong key will trigger another
      // error.
      if (identity !== own) this.emit({ type: 'keyRecovered', participant: identity });
    });
  }

  #importKey(identity, index, key) {
    this.keyQueue = this.keyQueue
      .then(() => this.provider.setRaw(identity, index, key))
      .catch((error) => this.problem('unexpected', error));
    return this.keyQueue;
  }

  useSenderKey(index) {
    this.senderIndex = index;
    this.#applySenderKey();
  }

  #applySenderKey() {
    const own = this.publishing?.room.localParticipant.identity;
    const key = own && this.keys.get(`${own}|${this.senderIndex}`);
    return key ? this.#importKey(own, this.senderIndex, key) : this.keyQueue;
  }

  // Local media

  #audioContext() {
    this.audio ??= new AudioContext();
    // Browsers may silently ignore this operation outside a user gesture.
    this.audio.resume().catch(() => {});
  }

  #capture(kind) {
    const deviceId = this.selected[kind];
    return deviceId ? { deviceId } : {};
  }

  #microphoneConstraints() {
    return { ...this.processing, ...this.#capture('audioinput') };
  }

  setMicrophoneProcessing(echoCancellation, noiseSuppression) {
    this.processing = { echoCancellation, noiseSuppression, autoGainControl: true };
    const link = this.publishing;
    link?.microphone?.configure(this.#microphoneConstraints());
  }

  setMicrophone(on) {
    this.microphoneWanted = on;
    this.#audioContext();
    const link = this.publishing;
    if (!link) {
      if (!on) this.emit({ type: 'microphone', on: false });
      return;
    }
    const capture = this.#microphoneConstraints();
    link.microphone ??= new Microphone(
      link.room.localParticipant,
      Track.Source.Microphone,
      async audio => {
        const stream = await navigator.mediaDevices.getUserMedia({ audio });
        const [track] = stream.getAudioTracks();
        if (!track) throw new DOMException('No microphone track', 'NotFoundError');
        return track;
      },
      (enabled, error) => {
        if (this.links.get(link.id) !== link) return;
        if (error) {
          this.microphoneWanted = false;
          this.problem(failureKind(error, 'microphoneDenied'), error);
        }
        this.emit({ type: 'microphone', on: enabled });
      },
      track => this.meters.watch(this.audio, track, active => {
        if (this.links.get(link.id) === link) this.emit({ type:'voiceActivity', track:null, active });
      }),
      error => {
        if (this.links.get(link.id) === link) this.problem('microphoneProcessingUnavailable', error);
      },
    );
    link.microphone.set(on, capture);
  }

  setCamera(on) {
    this.cameraWanted = on;
    const link = this.publishing;
    if (!link) {
      if (!on) this.emit({ type: 'camera', track: null });
      return;
    }
    this.#applyCamera(link).catch((error) => {
      if (this.links.get(link.id) !== link) return;
      this.cameraWanted = false;
      this.problem(failureKind(error, 'cameraDenied'), error);
      this.emit({ type: 'camera', track: null });
    });
  }

  async #applyCamera(link) {
    const local = link.room.localParticipant;
    const current = () => this.links.get(link.id) === link;
    if (this.cameraWanted) {
      const capture = { resolution: { width: 1280, height: 720, frameRate: 30 }, ...this.#capture('videoinput') };
      await local.setCameraEnabled(true, capture);
      // The user may have cancelled during the browser permission prompt.
      if (this.cameraWanted && current()) return;
    } else if (!local.getTrackPublication(Track.Source.Camera)?.track) {
      // Wait for any pending publication before removing it.
      await local.setCameraEnabled(false);
      if (this.cameraWanted) return;
    }
    // Unpublish and stop the track so the camera indicator turns off.
    const track = local.getTrackPublication(Track.Source.Camera)?.track;
    if (track) await local.unpublishTrack(track, true);
    if (current() && !this.cameraWanted) this.emit({ type: 'camera', track: null });
  }

  refreshShareSources() {
    const supported = Boolean(navigator.mediaDevices?.getDisplayMedia);
    // Chromium-based browsers can capture audio with a shared screen.
    const audio = Boolean(navigator.userAgentData);
    this.emit({ type: 'sharePicker', supported, audio });
  }

  startShare(audio) {
    if (!this.publishing) return this.problem('connectionLost', 'join a call before sharing');
    this.stopShare();
    // Call while the user gesture is active.
    const capture = createLocalScreenTracks({
      audio: audio ? { echoCancellation: false, noiseSuppression: false, autoGainControl: false } : false,
      resolution: { width: 1920, height: 1080, frameRate: 60 },
      contentHint: 'motion',
      selfBrowserSurface: 'exclude',
      surfaceSwitching: 'include',
      systemAudio: audio ? 'include' : 'exclude',
      suppressLocalAudioPlayback: false,
    });
    // Keep `media` as the capture source. Publish clones because a disconnect ends published tracks.
    const share = { audio: 'none', media: [], published: [], track: null, interrupted: false };
    this.share = share;
    this.emit({ type: 'shareStarting' });
    this.#captured(share, capture, audio).catch((error) => {
      if (this.share !== share) return;
      this.stopShare();
      this.problem(failureKind(error, 'captureDenied'), error);
    });
  }

  async #captured(share, capture, wantedAudio) {
    const media = (await capture).map((track) => track.mediaStreamTrack);
    if (this.share !== share) {
      for (const track of media) track.stop();
      return;
    }
    const video = media.find((track) => track.kind === 'video');
    if (media.some((track) => track.kind === 'audio')) {
      // Browser tab audio belongs to that tab. Full-screen audio includes the system mix.
      share.audio = video.getSettings().displaySurface === 'monitor' ? 'system' : 'application';
    } else if (wantedAudio) {
      this.problem('captureDenied', 'no shared audio from the browser');
    }
    share.media = media;
    // Handle the browser's own stop-sharing button.
    video.addEventListener('ended', () => {
      if (this.share === share) this.stopShare();
    });
    const link = this.publishing;
    if (link) await this.#publishOrHold(link, share);
  }

  // A dropped or reconnecting link rejects the publication. Keep capturing and republish after recovery.
  async #publishOrHold(link, share) {
    try {
      await this.#publishShare(link, share);
    } catch (error) {
      if (this.share !== share) throw error;
      // The drop already interrupted the share.
      if (this.links.get(link.id) !== link) return;
      if (link.room.state === ConnectionState.Connected) throw error;
      // Remove whatever did get published, so recovery republishes video and audio together.
      this.#unpublishShare(link, share);
      this.#interruptShare();
    }
  }

  async #publishShare(link, share) {
    const current = () => this.share === share && this.links.get(link.id) === link;
    for (const media of share.media) {
      const copy = media.clone();
      share.published.push(copy);
      const publication = await link.room.localParticipant.publishTrack(copy, {
        source: copy.kind === 'video' ? Track.Source.ScreenShare : Track.Source.ScreenShareAudio,
        simulcast: false,
        videoCodec: 'vp8',
        screenShareEncoding: { maxBitrate: 8_000_000, maxFramerate: 60 },
        degradationPreference: 'maintain-framerate',
        dtx: false,
        red: false,
      });
      // If capture stopped while publishing, remove the announcement too.
      if (!current()) return void (await link.room.localParticipant.unpublishTrack(publication.track, true));
    }
  }

  #resumeShare(link) {
    const share = this.share;
    // `#join` can get here after its link has already dropped.
    if (this.links.get(link.id) !== link || !share?.media.length || share.published.length) return;
    this.#publishOrHold(link, share).catch((error) => {
      if (this.share !== share) return;
      this.stopShare();
      this.problem('shareLost', error);
    });
  }

  stopShare() {
    const share = this.share;
    if (!share) return;
    this.share = null;
    if (share.track) this.#removeVideo(share.track);
    const link = this.publishing;
    if (link) this.#unpublishShare(link, share);
    for (const track of [...share.media, ...share.published]) track.stop();
    this.emit({ type: 'shareOff' });
  }

  #unpublishShare(link, share) {
    const local = link.room.localParticipant;
    for (const publication of local.trackPublications.values()) {
      if (share.published.includes(publication.track?.mediaStreamTrack)) {
        local.unpublishTrack(publication.track, true).catch((error) => this.problem('unexpected', error));
      }
    }
  }

  #localPublished(publication) {
    if (publication.source === Track.Source.Camera) {
      this.#addVideo(publication.trackSid, publication.track);
      this.emit({ type: 'camera', track: publication.trackSid });
    } else if (
      publication.source === Track.Source.ScreenShare &&
      this.share?.published.includes(publication.track?.mediaStreamTrack)
    ) {
      this.share.track = publication.trackSid;
      this.#addVideo(publication.trackSid, publication.track);
      this.emit({ type: 'shareOn', track: publication.trackSid, audio: this.share.audio });
    }
    this.#applySenderKey();
  }

  #localUnpublished(publication) {
    this.#removeVideo(publication.trackSid);
  }

  // Incoming audio

  setWatching(track, watching) {
    for (const link of this.links.values()) {
      for (const participant of link.room.remoteParticipants.values()) {
        if (!participant.trackPublications.has(track)) continue;
        if (watching) this.watched.add(participant.identity);
        else this.watched.delete(participant.identity);
        for (const publication of participant.trackPublications.values()) {
          if (isScreen(publication)) publication.setSubscribed(watching && trusted(link, publication));
        }
      }
    }
  }

  setVolume(identity, share, percent) {
    this.volumes.set(`${identity}|${share}`, percent);
    this.#applyVolume(identity);
  }

  setDeafened(deafened) {
    this.deafened = deafened;
    for (const key of this.#remoteIdentities()) this.#applyVolume(key);
    for (const link of this.links.values()) {
      if (link.connected) this.#sendState(link);
    }
  }

  #remoteIdentities() {
    return new Set([...this.links.values()].flatMap((link) => [...link.room.remoteParticipants.keys()]));
  }

  #applyVolume(identity) {
    for (const link of this.links.values()) {
      const participant = link.room.remoteParticipants.get(identity);
      for (const publication of participant?.trackPublications.values() ?? []) {
        const share = publication.source === Track.Source.ScreenShareAudio;
        const percent = this.volumes.get(`${identity}|${share}`) ?? 100;
        publication.track?.setVolume?.(this.deafened ? 0 : percent / 100);
      }
    }
  }

  // Device selection

  refreshDevices() {
    this.#devices().catch((error) => this.problem('unexpected', error));
  }

  async #devices() {
    // Device names can be hidden. Do not request permission just to list them.
    const all = await navigator.mediaDevices.enumerateDevices();
    const list = (kind) =>
      all
        .filter((device) => device.kind === kind && device.deviceId && !['default', 'communications'].includes(device.deviceId))
        .map((device) => ({ id: device.deviceId, name: device.label || device.deviceId.slice(0, 6) }));
    this.emit({
      type: 'devices',
      microphones: list('audioinput'),
      speakers: list('audiooutput'),
      cameras: list('videoinput'),
      microphone: this.selected.audioinput,
      speaker: this.selected.audiooutput,
      camera: this.selected.videoinput,
    });
  }

  selectDevice(kind, id) {
    this.selected[kind] = id ?? null;
    if (kind === 'audioinput') {
      if (this.microphoneWanted) this.setMicrophone(true);
      this.refreshDevices();
      return;
    }
    for (const link of this.links.values()) {
      this.#switch(link, kind).catch((error) => this.problem(failureKind(error, 'permissionDenied'), error));
    }
    this.refreshDevices();
  }

  async #switch(link, kind) {
    const id = this.selected[kind];
    // Treat 'default' as a preference when no device is selected. Some cameras lack a default device ID.
    await link.room.switchActiveDevice(kind, id ?? 'default', id !== null);
  }

  // Video overlays

  #addVideo(id, track) {
    this.#removeVideo(id);
    const element = document.createElement('video');
    element.muted = true;
    element.autoplay = true;
    element.playsInline = true;
    element.dataset.salve = id;
    Object.assign(element.style, {
      position: 'fixed',
      display: 'none',
      objectFit: 'contain',
      pointerEvents: 'none',
      zIndex: '10',
    });
    // Attaching through the SDK moves the element to the new capture when a device switch restarts the track.
    track.attach(element);
    document.body.appendChild(element);
    element.play().catch(() => {});
    this.videos.set(id, { element, track });
  }

  #removeVideo(id) {
    const video = this.videos.get(id);
    if (!video) return;
    video.track.detach(video.element);
    video.element.remove();
    this.videos.delete(id);
  }

  videoWidth(track) {
    return this.videos.get(track)?.element.videoWidth ?? 0;
  }

  videoHeight(track) {
    return this.videos.get(track)?.element.videoHeight ?? 0;
  }

  hideVideo(track) {
    const element = this.videos.get(track)?.element;
    if (element) element.style.display = 'none';
  }

  // `covers` holds [x, y, width, height, ...] rectangles where the video must be hidden.
  placeVideo(track, x, y, width, height, clipX, clipY, clipWidth, clipHeight, radius, covers) {
    const element = this.videos.get(track)?.element;
    if (!element) return;
    // The remaining area is a union of disjoint rectangles relative to the video element.
    let visible = [[
      Math.max(0, clipX - x),
      Math.max(0, clipY - y),
      Math.min(width, clipX + clipWidth - x),
      Math.min(height, clipY + clipHeight - y),
    ]];
    for (let i = 0; i < covers.length; i += 4) {
      const left = covers[i] - x;
      const top = covers[i + 1] - y;
      const right = left + covers[i + 2];
      const bottom = top + covers[i + 3];
      visible = visible.flatMap(([x1, y1, x2, y2]) => {
        if (right <= x1 || left >= x2 || bottom <= y1 || top >= y2) return [[x1, y1, x2, y2]];
        const [from, to] = [Math.max(y1, top), Math.min(y2, bottom)];
        return [
          [x1, y1, x2, from],
          [x1, to, x2, y2],
          [x1, from, left, to],
          [right, from, x2, to],
        ].filter(([a, b, c, d]) => c > a && d > b);
      });
    }
    const path = visible.map(([x1, y1, x2, y2]) => `M${x1} ${y1}H${x2}V${y2}H${x1}Z`).join('');
    Object.assign(element.style, {
      display: 'block',
      left: `${x}px`,
      top: `${y}px`,
      width: `${width}px`,
      height: `${height}px`,
      borderRadius: `${radius}px`,
      clipPath: `path('${path || 'M0 0Z'}')`,
    });
  }
}
