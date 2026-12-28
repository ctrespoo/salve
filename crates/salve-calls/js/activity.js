// Measure the existing microphone tracks. No extra capture, audio output or network messages.
// Keep native/voice.rs in sync: -48 dBFS onset, 6 dB hysteresis, 180 ms release.
export class VoiceActivity {
  active = false;
  until = 0;

  sample(samples, now) {
    let sum = 0;
    let energy = 0;
    let peak = 0;
    for (let i = 0; i < samples.length; i++) {
      const sample = samples[i];
      sum += sample;
      energy += sample * sample;
      peak = Math.max(peak, Math.abs(sample));
    }
    const power = (energy - sum * sum / samples.length) / samples.length;
    const threshold = this.active ? 0.002 : 0.004;
    // Ignore DC offsets and single-sample clicks.
    if (power >= threshold * threshold && peak * peak < power * 100) {
      this.until = now + 180;
    }
    this.active = now < this.until;
    return this.active;
  }
}

// One timer for all microphone tracks. Notify only on edges and when the browser suspends audio.
// A null sample lets the application fall back to the SFU speaker list.
export class VoiceMeters {
  #meters = new Set();
  #timer;

  watch(context, track, report) {
    let source;
    let analyser;
    try {
      source = context.createMediaStreamSource(new MediaStream([track]));
      analyser = context.createAnalyser();
      analyser.fftSize = context.sampleRate > 60000 ? 2048 : context.sampleRate > 24000 ? 1024 : 512;
      source.connect(analyser);
    } catch {
      source?.disconnect();
      report(null);
      return () => {};
    }
    const samples = new Float32Array(analyser.fftSize);
    const activity = new VoiceActivity();
    let previous;
    const update = now => {
      let value = null;
      if (!track.enabled || track.muted || track.readyState === 'ended') {
        activity.until = 0;
        activity.active = false;
        value = false;
      } else if (context.state === 'running') {
        try {
          analyser.getFloatTimeDomainData(samples);
          value = activity.sample(samples, now);
        } catch {
          // If the input is temporarily unavailable, fall back until it recovers.
        }
      }
      if (value !== previous) {
        previous = value;
        report(value);
      }
    };
    this.#meters.add(update);
    if (this.#timer === undefined) {
      this.#timer = setInterval(() => {
        const now = performance.now();
        for (const read of this.#meters) read(now);
      }, 16);
    }
    update(performance.now());
    return () => {
      if (!this.#meters.delete(update)) return;
      if (!this.#meters.size) {
        clearInterval(this.#timer);
        this.#timer = undefined;
      }
      source.disconnect();
      analyser.disconnect();
      report(null);
    };
  }
}
