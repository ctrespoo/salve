// Ponte entre o motor em Rust (src/web.rs) e o livekit-client. Pedidos entram por métodos
// síncronos (para valer o gesto da pessoa); tudo que acontece volta como um JSON em onEvent.
import {
  BaseKeyProvider,
  ConnectionErrorReason,
  ConnectionQuality,
  DisconnectReason,
  Room,
  RoomEvent,
  Track,
  createLocalScreenTracks,
} from 'livekit-client';

// Mesmo formato do Element Call: 32 bytes crus usados como material HKDF.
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

// O token vai na URL de conexão; não pode sair em mensagens de erro.
const detail = (error) =>
  `${error?.name ?? 'Error'}: ${error?.message ?? error}`.replace(/access_token=[^&\s"']+/g, 'access_token=..');

// Aviso entre aparelhos do Salve, como em src/engine.rs.
const STATE_TOPIC = 'salve.state';

const isScreen = (publication) => ['screen', 'screenAudio'].includes(SOURCES[publication.source]);

// Em uma conexão cifrada, mídia em claro não é recebida: o SFU poderia forjá-la.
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

  // --- conexões ---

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
    const link = { id, publish, encrypted, worker: null, connected: false };
    try {
      if (encrypted) {
        link.worker = new Worker(this.workerUrl, { type: 'module' });
        // Só a mídia: com `encryption` os dados também são cifrados, e o aviso de quem deixou de
        // ouvir se perderia enquanto a chave não chega.
        options.e2ee = { keyProvider: this.provider, worker: link.worker };
      }
      link.room = new Room(options);
    } catch (error) {
      link.worker?.terminate();
      this.emit({ type: 'disconnected', connection: id, failure: detail(error), duplicate: false });
      return;
    }
    // Um trabalhador que não carrega (404, CSP) deixaria a entrada esperando para sempre.
    link.worker?.addEventListener('error', (event) => {
      if (this.links.get(id) !== link) return;
      const failure = `trabalhador de E2EE: ${event.message || 'não carregou'}`;
      if (link.connected) this.problem('unexpected', failure);
      else this.#drop(id, failure);
    });
    this.links.set(id, link);
    this.#listen(link);
    this.#join(link, url, token).catch((error) => {
      // Um SFU que respondeu com recusa ou erro não é falta de internet. O navegador não mostra a
      // resposta ao WebSocket: `WebSocket` quer dizer que o SFU atendeu a consulta feita em seguida.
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
    // Quem já está lá é anunciado antes: ninguém pode parecer ausente por um instante.
    for (const participant of link.room.remoteParticipants.values()) this.#joined(link, participant);
    this.emit({ type: 'connected', connection: link.id });
    // Uma saída de som que sumiu não derruba a conexão.
    if (this.selected.audiooutput) {
      await this.#switch(link, 'audiooutput').catch((error) => this.problem('deviceNotFound', error));
    }
    for (const participant of link.room.remoteParticipants.values()) {
      for (const publication of participant.trackPublications.values()) {
        this.#announce(link, publication, participant);
      }
    }
    if (link.publish) {
      // O índice de envio precisa ser o último aplicado depois de o trabalhador receber as chaves.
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
    on(RoomEvent.TrackUnpublished, (publication, participant) => {
      const source = SOURCES[publication.source];
      if (!source) return;
      if (source === 'screen') this.watched.delete(participant.identity);
      this.#removeVideo(publication.trackSid);
      const track = publication.trackSid;
      this.emit({ type: 'trackUnpublished', connection: link.id, participant: participant.identity, track, source });
    });
    on(RoomEvent.TrackSubscribed, (track, publication, participant) => {
      // A assinatura da tela pode chegar depois de a pessoa já ter desistido de assistir.
      if (isScreen(publication) && !this.watched.has(participant.identity)) return publication.setSubscribed(false);
      if (track.kind === Track.Kind.Video) {
        this.#addVideo(publication.trackSid, track);
      } else {
        const element = track.attach();
        element.dataset.salve = publication.trackSid;
        document.body.appendChild(element);
        this.#applyVolume(participant.identity);
      }
    });
    on(RoomEvent.TrackUnsubscribed, (track, publication) => {
      for (const element of track.detach()) element.remove();
      this.#removeVideo(publication.trackSid);
    });
    on(RoomEvent.TrackSubscriptionFailed, (sid) => this.problem('unexpected', `faixa ${sid} não recebida`));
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
    // Só a sinalização caída também conta: nada de novo chega enquanto ela não volta.
    const reconnecting = () => this.emit({ type: 'reconnecting', connection: link.id });
    on(RoomEvent.SignalReconnecting, reconnecting);
    on(RoomEvent.Reconnecting, reconnecting);
    on(RoomEvent.Reconnected, () => {
      this.emit({ type: 'reconnected', connection: link.id });
      // Uma transmissão que não pôde ser publicada durante a reconexão.
      if (link.publish) this.#resumeShare(link);
    });
    on(RoomEvent.DataReceived, (payload, participant, _, topic) => {
      if (topic !== STATE_TOPIC || !participant || !payload.length) return;
      this.emit({ type: 'deafened', participant: participant.identity, deafened: payload[0] !== 0 });
      if (payload.length > 1 && this.deafened) this.#sendState(link, [participant.identity]);
    });
    // Só agora os dois lados se conhecem: antes, um dado de quem chega se perde.
    on(RoomEvent.ParticipantActive, (participant) => this.#sendState(link, [participant.identity], true));
    on(RoomEvent.Disconnected, (reason) => {
      const duplicate = reason === DisconnectReason.DUPLICATE_IDENTITY;
      // Antes de conectar quem avisa é o `connect`, que traz a resposta do SFU.
      if (!link.connected && !duplicate) return;
      const failure = reason === DisconnectReason.CLIENT_INITIATED ? null : `desconectado (${reason})`;
      this.#drop(link.id, failure, duplicate);
    });
  }

  // Com `ask`, pede o estado do outro.
  #sendState(link, destinationIdentities, ask = false) {
    const state = this.deafened ? 1 : 0;
    link.room.localParticipant
      .publishData(new Uint8Array(ask ? [state, 1] : [state]), { reliable: true, topic: STATE_TOPIC, destinationIdentities })
      // A conexão pode ter caído no caminho.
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
    for (const participant of link.room.remoteParticipants.values()) {
      for (const publication of participant.trackPublications.values()) {
        for (const element of publication.track?.detach() ?? []) element.remove();
        this.#removeVideo(publication.trackSid);
      }
    }
    if (link.publish) {
      this.#stopLocal(link);
      // Uma queda não encerra a transmissão; sair ou trocar de conexão, sim.
      if (failure === null) this.stopShare();
      else this.#interruptShare();
    }
    link.room.disconnect().finally(() => link.worker?.terminate());
    this.emit({ type: 'speaking', connection: id, participants: [] });
    this.emit({ type: 'disconnected', connection: id, failure, duplicate, refused });
  }

  #stopLocal(link) {
    for (const publication of link.room.localParticipant.trackPublications.values()) {
      publication.track?.stop();
      this.#removeVideo(publication.trackSid);
    }
    if (this.microphoneWanted) this.emit({ type: 'microphone', on: false });
    if (this.cameraWanted) this.emit({ type: 'camera', track: null });
    this.microphoneWanted = false;
    this.cameraWanted = false;
  }

  // A captura continua; só as cópias publicadas foram embora com a conexão.
  #interruptShare() {
    const share = this.share;
    if (!share) return;
    share.interrupted = true;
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

  // O motor foi descartado: nada mais pode chamar de volta o Rust.
  close() {
    this.leave();
    this.onEvent = () => {};
    this.audio?.close().catch(() => {});
  }

  // --- chaves ---

  setKey(identity, index, bytes) {
    // wasm-bindgen entrega uma visão da memória do wasm: copiar antes de qualquer espera.
    const key = bytes.slice();
    this.keys.set(`${identity}|${index}`, key);
    const own = this.publishing?.room.localParticipant.identity;
    // Guardar uma chave própria de outro índice não pode mudar o envio.
    if (identity === own && index !== this.senderIndex) return;
    this.#importKey(identity, index, key).then(() => {
      // O livekit-client não avisa quando volta a decifrar; uma chave ainda errada volta a dar erro.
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

  // --- o que este aparelho publica ---

  #audioContext() {
    this.audio ??= new AudioContext();
    // Só funciona dentro de um gesto; fora dele é ignorado sem erro visível.
    this.audio.resume().catch(() => {});
  }

  #capture(kind) {
    const deviceId = this.selected[kind];
    return deviceId ? { deviceId } : {};
  }

  setMicrophone(on) {
    this.microphoneWanted = on;
    this.#audioContext();
    const link = this.publishing;
    if (!link) {
      if (!on) this.emit({ type: 'microphone', on: false });
      return;
    }
    const capture = { echoCancellation: true, noiseSuppression: true, autoGainControl: true, ...this.#capture('audioinput') };
    const local = link.room.localParticipant;
    local
      .setMicrophoneEnabled(on, capture, { red: false })
      .then(async () => {
        if (this.links.get(link.id) !== link) return;
        // O pedido pode ter sido desfeito enquanto o navegador pedia a permissão.
        if (on && !this.microphoneWanted) await local.setMicrophoneEnabled(false);
        this.emit({ type: 'microphone', on: this.microphoneWanted });
      })
      .catch((error) => {
        if (this.links.get(link.id) !== link) return;
        this.microphoneWanted = false;
        this.problem(failureKind(error, 'microphoneDenied'), error);
        this.emit({ type: 'microphone', on: false });
      });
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
      // O pedido pode ter sido desfeito enquanto o navegador pedia a permissão.
      if (this.cameraWanted && current()) return;
    } else if (!local.getTrackPublication(Track.Source.Camera)?.track) {
      // Espera uma publicação ainda pendente antes de retirá-la.
      await local.setCameraEnabled(false);
      if (this.cameraWanted) return;
    }
    // Desligar retira a faixa, o que apaga a luz da câmera.
    const track = local.getTrackPublication(Track.Source.Camera)?.track;
    if (track) await local.unpublishTrack(track, true);
    if (current() && !this.cameraWanted) this.emit({ type: 'camera', track: null });
  }

  refreshShareSources() {
    const supported = Boolean(navigator.mediaDevices?.getDisplayMedia);
    // Só os navegadores baseados em Chromium entregam som junto com a tela.
    const audio = Boolean(navigator.userAgentData);
    this.emit({ type: 'sharePicker', supported, audio });
  }

  startShare(audio) {
    if (!this.publishing) return this.problem('connectionLost', 'entre na chamada antes de transmitir');
    this.stopShare();
    // Precisa ser chamado ainda dentro do gesto da pessoa.
    const capture = createLocalScreenTracks({
      audio: audio ? { echoCancellation: false, noiseSuppression: false, autoGainControl: false } : false,
      resolution: { width: 1920, height: 1080, frameRate: 60 },
      contentHint: 'motion',
      selfBrowserSurface: 'exclude',
      surfaceSwitching: 'include',
      systemAudio: audio ? 'include' : 'exclude',
      suppressLocalAudioPlayback: false,
    });
    // `media` é a captura; publicam-se cópias, porque a queda da conexão encerra o que foi publicado.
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
      // Som de uma aba é só daquele programa; de uma tela inteira é o do sistema.
      share.audio = video.getSettings().displaySurface === 'monitor' ? 'system' : 'application';
    } else if (wantedAudio) {
      this.problem('captureDenied', 'o navegador não entregou o som desta fonte');
    }
    share.media = media;
    // Botão "parar de compartilhar" do próprio navegador.
    video.addEventListener('ended', () => {
      if (this.share === share) this.stopShare();
    });
    const link = this.publishing;
    if (link) await this.#publishShare(link, share);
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
      // Encerrada durante a publicação: a faixa não pode ficar anunciada.
      if (!current()) return void (await link.room.localParticipant.unpublishTrack(publication.track, true));
    }
  }

  #resumeShare(link) {
    const share = this.share;
    if (!share?.media.length || share.published.length) return;
    this.#publishShare(link, share).catch((error) => {
      if (this.share !== share) return;
      // Caiu de novo no meio: fica para a volta.
      if (this.links.get(link.id) !== link) return;
      this.stopShare();
      this.problem('shareLost', error);
    });
  }

  stopShare() {
    const share = this.share;
    if (!share) return;
    this.share = null;
    if (share.track) this.#removeVideo(share.track);
    const local = this.publishing?.room.localParticipant;
    for (const publication of local?.trackPublications.values() ?? []) {
      if (share.published.includes(publication.track?.mediaStreamTrack)) {
        local.unpublishTrack(publication.track, true).catch((error) => this.problem('unexpected', error));
      }
    }
    for (const track of [...share.media, ...share.published]) track.stop();
    this.emit({ type: 'shareOff' });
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

  // --- o que se ouve ---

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

  // --- aparelhos ---

  refreshDevices() {
    this.#devices().catch((error) => this.problem('unexpected', error));
  }

  async #devices() {
    // Sem permissão o navegador esconde os nomes; não pedir só para listar.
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
    for (const link of this.links.values()) {
      this.#switch(link, kind).catch((error) => this.problem(failureKind(error, 'permissionDenied'), error));
    }
    this.refreshDevices();
  }

  async #switch(link, kind) {
    const id = this.selected[kind];
    // Sem escolha, 'default' é só uma preferência: nem toda câmera tem um aparelho com esse nome.
    await link.room.switchActiveDevice(kind, id ?? 'default', id !== null);
  }

  // --- vídeo sobre a interface ---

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
    element.srcObject = new MediaStream([track.mediaStreamTrack]);
    document.body.appendChild(element);
    element.play().catch(() => {});
    this.videos.set(id, element);
  }

  #removeVideo(id) {
    const element = this.videos.get(id);
    if (!element) return;
    element.srcObject = null;
    element.remove();
    this.videos.delete(id);
  }

  videoWidth(track) {
    return this.videos.get(track)?.videoWidth ?? 0;
  }

  videoHeight(track) {
    return this.videos.get(track)?.videoHeight ?? 0;
  }

  hideVideo(track) {
    const element = this.videos.get(track);
    if (element) element.style.display = 'none';
  }

  // `covers` são retângulos [x, y, largura, altura, ...] em que o vídeo não aparece.
  placeVideo(track, x, y, width, height, clipX, clipY, clipWidth, clipHeight, radius, covers) {
    const element = this.videos.get(track);
    if (!element) return;
    // O que sobra é uma união de retângulos sem sobreposição, relativos ao próprio elemento.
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
