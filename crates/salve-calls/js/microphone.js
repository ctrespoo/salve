// Each publishing connection owns a capture and a serialized LiveKit queue.
// A mute or a release must cancel work even while permission or publication is pending.
function mismatch(track, constraints) {
  const actual = track.getSettings?.();
  if (!actual) return;
  return ['echoCancellation', 'noiseSuppression'].find(name =>
    typeof constraints?.[name] === 'boolean' && typeof actual[name] === 'boolean' &&
    actual[name] !== constraints[name]);
}

export class Microphone {
  #request;
  #track;
  #queue = Promise.resolve();
  #unwatch;

  constructor(local, source, acquire, report, watch, unsupported) {
    this.local = local;
    this.source = source;
    this.acquire = acquire;
    this.report = report;
    this.watch = watch;
    this.unsupported = unsupported;
  }

  #closeTrack() {
    this.#unwatch?.();
    this.#unwatch = undefined;
    if (this.#track) {
      this.#track.enabled = false;
      this.#track.stop();
      this.#track = null;
    }
  }

  stop() {
    this.#request = null;
    this.#closeTrack();
  }

  #enqueue(request, change) {
    this.#queue = this.#queue.then(() => {
      if (this.#request === request) return change();
    }).catch(error => {
      if (request !== this.#request) return;
      this.stop();
      this.report(false, error);
    });
    return this.#queue;
  }

  configure(constraints) {
    const request = this.#request;
    if (!request?.on) return Promise.resolve();
    request.constraints = constraints;
    const current = () => request === this.#request && request.constraints === constraints;
    return this.#enqueue(request, async () => {
      if (!current() || !this.#track) return;
      const track = this.#track;
      try {
        await track.applyConstraints(constraints);
        if (!current() || !mismatch(track, constraints)) return;
      } catch (error) {
        if (!current()) return;
        if (error.name === 'NotAllowedError' || error.name === 'SecurityError') {
          this.unsupported?.(error);
          return;
        }
      }
      // Chromium can resolve applyConstraints without actually changing the filters.
      // Release this input first, or it may reuse the old processing graph. Reuse the
      // published sender so other participants stay subscribed to the same track.
      this.#closeTrack();
      await this.#publish(request);
    });
  }

  async #publish(request) {
    const constraints = request.constraints;
    const current = () => request === this.#request;
    const track = await this.acquire(constraints);
    if (!current()) {
      track.stop();
      return;
    }
    this.#track = track;
    const ended = () => {
      if (!current() || track !== this.#track) return;
      this.stop();
      this.report(false, new DOMException('Microphone disconnected', 'NotFoundError'));
    };
    track.addEventListener?.('ended', ended, {once:true});
    if (track.readyState === 'ended') return ended();

    const publication = this.local.getTrackPublication(this.source);
    if (publication?.audioTrack) {
      // A user-provided track keeps LiveKit from opening another device when unmuting.
      await publication.audioTrack.replaceTrack(track, {userProvidedTrack:true});
      if (!current()) return;
      await publication.unmute();
    } else {
      await this.local.publishTrack(track, {source:this.source, red:false});
    }
    if (!current()) return;
    this.report(true);
    this.#unwatch = this.watch?.(track);
    const name = mismatch(track, constraints);
    if (name && request.constraints === constraints) {
      this.unsupported?.(new Error('This device could not change ' + name));
    }
  }

  set(on, constraints) {
    this.stop();
    const request = this.#request = {on, constraints};
    if (!on) this.report(false);
    return this.#enqueue(request, () => on
      ? this.#publish(request)
      : this.local.getTrackPublication(this.source)?.mute());
  }
}
