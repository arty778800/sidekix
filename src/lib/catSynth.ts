// Original clean-room Web Audio synthesizer for Cat Sidekix (meow, chirp, and purr).
// Uses zero external audio files; safely handles browser/WKWebView autoplay policies.

export type CatSoundVariant = "obsidian" | "tabby";

let sharedCtx: AudioContext | null = null;
let lastMeowAt = 0;
let lastPurrAt = 0;
let lastChirpAt = 0;

function getAudioContext(): AudioContext | null {
  try {
    if (typeof window === "undefined") return null;
    const AudioCtx =
      window.AudioContext ||
      (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
    if (!AudioCtx) return null;
    if (!sharedCtx || sharedCtx.state === "closed") {
      sharedCtx = new AudioCtx();
    }
    if (sharedCtx.state === "suspended") {
      void sharedCtx.resume().catch(() => undefined);
    }
    return sharedCtx;
  } catch {
    return null;
  }
}

/** Synthesize a gentle, expressive formant-filtered meow. */
export function playCatMeow(variant: CatSoundVariant = "obsidian", pitchScale = 1): void {
  const nowMs = performance.now();
  if (nowMs - lastMeowAt < 380) return;
  lastMeowAt = nowMs;

  const ctx = getAudioContext();
  if (!ctx) return;

  try {
    const t0 = ctx.currentTime + 0.01;
    const dur = 0.36;
    const base = (variant === "tabby" ? 560 : 490) * Math.max(0.75, Math.min(1.35, pitchScale));

    // Primary vocal oscillator + soft harmonic overtone
    const osc1 = ctx.createOscillator();
    const osc2 = ctx.createOscillator();
    osc1.type = "triangle";
    osc2.type = "sine";

    osc1.frequency.setValueAtTime(base * 0.88, t0);
    osc1.frequency.exponentialRampToValueAtTime(base * 1.46, t0 + 0.11);
    osc1.frequency.exponentialRampToValueAtTime(base * 1.18, t0 + 0.21);
    osc1.frequency.exponentialRampToValueAtTime(base * 0.78, t0 + dur);

    osc2.frequency.setValueAtTime(base * 1.76, t0);
    osc2.frequency.exponentialRampToValueAtTime(base * 2.92, t0 + 0.11);
    osc2.frequency.exponentialRampToValueAtTime(base * 1.56, t0 + dur);

    // Formant bandpass filter giving a vowel-like "m-ee-ow" sweep
    const formant = ctx.createBiquadFilter();
    formant.type = "bandpass";
    formant.Q.setValueAtTime(3.2, t0);
    formant.frequency.setValueAtTime(950, t0);
    formant.frequency.exponentialRampToValueAtTime(1950, t0 + 0.12);
    formant.frequency.exponentialRampToValueAtTime(880, t0 + dur);

    const lowpass = ctx.createBiquadFilter();
    lowpass.type = "lowpass";
    lowpass.frequency.setValueAtTime(2800, t0);

    const harmGain = ctx.createGain();
    harmGain.gain.setValueAtTime(0.28, t0);

    const env = ctx.createGain();
    env.gain.setValueAtTime(0.0001, t0);
    env.gain.linearRampToValueAtTime(0.13, t0 + 0.045);
    env.gain.exponentialRampToValueAtTime(0.095, t0 + 0.18);
    env.gain.exponentialRampToValueAtTime(0.0001, t0 + dur);

    osc1.connect(formant);
    osc2.connect(harmGain);
    harmGain.connect(formant);
    formant.connect(lowpass);
    lowpass.connect(env);
    env.connect(ctx.destination);

    osc1.start(t0);
    osc2.start(t0);
    osc1.stop(t0 + dur + 0.03);
    osc2.stop(t0 + dur + 0.03);
  } catch {
    // Ignore audio errors when autoplay is blocked
  }
}

/** Synthesize a short playful upward trill/chirp for wake-up, listening, or yarn bat. */
export function playCatChirp(variant: CatSoundVariant = "obsidian"): void {
  const nowMs = performance.now();
  if (nowMs - lastChirpAt < 320) return;
  lastChirpAt = nowMs;

  const ctx = getAudioContext();
  if (!ctx) return;

  try {
    const t0 = ctx.currentTime + 0.008;
    const dur = 0.16;
    const base = variant === "tabby" ? 640 : 570;

    const osc = ctx.createOscillator();
    osc.type = "sine";
    osc.frequency.setValueAtTime(base, t0);
    osc.frequency.exponentialRampToValueAtTime(base * 1.52, t0 + dur * 0.72);
    osc.frequency.exponentialRampToValueAtTime(base * 1.32, t0 + dur);

    const lfo = ctx.createOscillator();
    const lfoGain = ctx.createGain();
    lfo.frequency.setValueAtTime(34, t0);
    lfoGain.gain.setValueAtTime(24, t0);
    lfo.connect(lfoGain);
    lfoGain.connect(osc.frequency);

    const env = ctx.createGain();
    env.gain.setValueAtTime(0.0001, t0);
    env.gain.linearRampToValueAtTime(0.09, t0 + 0.025);
    env.gain.exponentialRampToValueAtTime(0.0001, t0 + dur);

    osc.connect(env);
    env.connect(ctx.destination);

    osc.start(t0);
    lfo.start(t0);
    osc.stop(t0 + dur + 0.02);
    lfo.stop(t0 + dur + 0.02);
  } catch {
    // Ignore
  }
}

/** Synthesize a soft, warm amplitude-modulated purr rumble. */
export function playCatPurr(durationMs = 820): void {
  const nowMs = performance.now();
  if (nowMs - lastPurrAt < 750) return;
  lastPurrAt = nowMs;

  const ctx = getAudioContext();
  if (!ctx) return;

  try {
    const t0 = ctx.currentTime + 0.01;
    const dur = Math.max(0.35, Math.min(1.8, durationMs / 1000));

    const carrier = ctx.createOscillator();
    carrier.type = "triangle";
    carrier.frequency.setValueAtTime(78, t0);
    carrier.frequency.linearRampToValueAtTime(68, t0 + dur);

    const sub = ctx.createOscillator();
    sub.type = "sine";
    sub.frequency.setValueAtTime(39, t0);

    const lpf = ctx.createBiquadFilter();
    lpf.type = "lowpass";
    lpf.frequency.setValueAtTime(210, t0);
    lpf.Q.setValueAtTime(1.4, t0);

    // 25 Hz purr modulation
    const mod = ctx.createOscillator();
    mod.type = "sine";
    mod.frequency.setValueAtTime(25.5, t0);

    const modGain = ctx.createGain();
    modGain.gain.setValueAtTime(0.042, t0);

    const env = ctx.createGain();
    env.gain.setValueAtTime(0.0001, t0);
    env.gain.linearRampToValueAtTime(0.085, t0 + 0.14);
    env.gain.setValueAtTime(0.08, t0 + Math.max(0.16, dur - 0.2));
    env.gain.exponentialRampToValueAtTime(0.0001, t0 + dur);

    const amp = ctx.createGain();
    amp.gain.setValueAtTime(0.05, t0);
    mod.connect(modGain);
    modGain.connect(amp.gain);

    carrier.connect(lpf);
    sub.connect(lpf);
    lpf.connect(amp);
    amp.connect(env);
    env.connect(ctx.destination);

    carrier.start(t0);
    sub.start(t0);
    mod.start(t0);
    carrier.stop(t0 + dur + 0.03);
    sub.stop(t0 + dur + 0.03);
    mod.stop(t0 + dur + 0.03);
  } catch {
    // Ignore
  }
}
