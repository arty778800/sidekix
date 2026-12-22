// Push-to-talk recording. The bytes go to Rust, which sends them to xAI.
// An AnalyserNode on the same stream lets the orb swell with the voice.

let recorder: MediaRecorder | null = null;
let chunks: Blob[] = [];

/**
 * macOS WKWebView path: raw PCM captured with a ScriptProcessorNode and packed as 16-bit mono WAV.
 * This Mac's WKWebView (macOS 27) reports audio/webm as supported and records WebM/Opus, but xAI's
 * speech-to-text rejects those WebKit WebM files ("Failed to decode audio (format=webm)"), while WAV
 * is accepted everywhere. Windows/Linux keep MediaRecorder (WebM/Opus), which works there.
 */
type WavCapture = {
  stream: MediaStream;
  source: MediaStreamAudioSourceNode;
  processor: ScriptProcessorNode;
  sink: GainNode;
  samples: Float32Array[];
  sampleRate: number;
};
let wavCapture: WavCapture | null = null;

function isMacWebKit(): boolean {
  const ua = navigator.userAgent;
  return /Macintosh|Mac OS X/.test(ua) && /AppleWebKit/.test(ua) && !/Chrome|Chromium|Edg\//.test(ua);
}

/** Pack mono float samples (-1..1) as a 16-bit PCM WAV file. */
export function encodeWav(samples: Float32Array[], sampleRate: number): ArrayBuffer {
  let total = 0;
  for (const part of samples) total += part.length;
  const buffer = new ArrayBuffer(44 + total * 2);
  const view = new DataView(buffer);
  const ascii = (offset: number, text: string) => {
    for (let i = 0; i < text.length; i++) view.setUint8(offset + i, text.charCodeAt(i));
  };
  ascii(0, "RIFF");
  view.setUint32(4, 36 + total * 2, true);
  ascii(8, "WAVE");
  ascii(12, "fmt ");
  view.setUint32(16, 16, true); // PCM chunk size
  view.setUint16(20, 1, true); // PCM
  view.setUint16(22, 1, true); // mono
  view.setUint32(24, sampleRate, true);
  view.setUint32(28, sampleRate * 2, true); // byte rate
  view.setUint16(32, 2, true); // block align
  view.setUint16(34, 16, true); // bits per sample
  ascii(36, "data");
  view.setUint32(40, total * 2, true);
  let offset = 44;
  for (const part of samples) {
    for (let i = 0; i < part.length; i++, offset += 2) {
      const v = Math.max(-1, Math.min(1, part[i]));
      view.setInt16(offset, v < 0 ? v * 0x8000 : v * 0x7fff, true);
    }
  }
  return buffer;
}

function toBase64(buffer: ArrayBuffer): string {
  const bytes = new Uint8Array(buffer);
  let binary = "";
  for (let i = 0; i < bytes.length; i += 0x8000) {
    binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  }
  return btoa(binary);
}

function startWavCapture(stream: MediaStream, ctx: AudioContext, source: MediaStreamAudioSourceNode): void {
  const processor = ctx.createScriptProcessor(4096, 1, 1);
  const sink = ctx.createGain();
  sink.gain.value = 0; // keep the processor pulling audio without playing the mic back
  const capture: WavCapture = { stream, source, processor, sink, samples: [], sampleRate: ctx.sampleRate };
  processor.onaudioprocess = (event) => {
    capture.samples.push(new Float32Array(event.inputBuffer.getChannelData(0)));
  };
  source.connect(processor);
  processor.connect(sink);
  sink.connect(ctx.destination);
  wavCapture = capture;
}

function stopWavCapture(capture: WavCapture): { base64: string; mime: string } {
  capture.processor.onaudioprocess = null;
  try {
    capture.source.disconnect(capture.processor);
    capture.processor.disconnect();
    capture.sink.disconnect();
  } catch {
    // Already disconnected.
  }
  capture.stream.getTracks().forEach((track) => track.stop());
  wavCapture = null;
  micAnalyser = null;
  let total = 0;
  for (const part of capture.samples) total += part.length;
  if (total < capture.sampleRate * 0.15) {
    throw new Error("The recording was too short. Hold the talk key a little longer.");
  }
  return { base64: toBase64(encodeWav(capture.samples, capture.sampleRate)), mime: "audio/wav" };
}
let audioCtx: AudioContext | null = null;
let micAnalyser: AnalyserNode | null = null;
let speechAnalyser: AnalyserNode | null = null;
let speechSource: AudioBufferSourceNode | null = null;
// Bumped by stopSpeech(); a playMp3() still decoding when the stop lands must not start afterwards.
let speechEpoch = 0;
let speechResolve: (() => void) | null = null;

/** Stop any spoken reply playing in this window right now (Settings > Voice > Voice responses off). */
export function stopSpeech(): void {
  speechEpoch += 1;
  try {
    speechSource?.stop();
  } catch {
    // The buffer may already have finished.
  }
  speechSource = null;
  speechAnalyser = null;
  if (current) {
    current.pause();
    current = null;
  }
  const resolve = speechResolve;
  speechResolve = null;
  resolve?.();
}
const levelSamples = new Uint8Array(128);

function context(): AudioContext {
  if (!audioCtx) audioCtx = new AudioContext();
  return audioCtx;
}

/** 0..1 loudness of the mic while held, or of the spoken reply. */
export function liveLevel(): number {
  const analyser = speechAnalyser ?? micAnalyser;
  if (!analyser) return 0;
  analyser.getByteTimeDomainData(levelSamples);
  let sum = 0;
  for (let i = 0; i < levelSamples.length; i++) {
    const v = (levelSamples[i] - 128) / 128;
    sum += v * v;
  }
  return Math.min(1, Math.sqrt(sum / levelSamples.length) * 3.4);
}

/**
 * The first recording format this webview supports. WebView2 (Windows) and WebKitGTK record WebM/Opus;
 * WKWebView (macOS) records MP4/AAC. "" means the browser default. The format actually used is
 * read back from the recorder and sent to Rust with the bytes, so xAI gets the right file type.
 */
const RECORDER_MIMES = ["audio/webm;codecs=opus", "audio/webm", "audio/mp4;codecs=mp4a.40.2", "audio/mp4", "audio/ogg;codecs=opus"];
function recorderMime(): string {
  if (typeof MediaRecorder.isTypeSupported !== "function") return "";
  return RECORDER_MIMES.find((type) => MediaRecorder.isTypeSupported(type)) ?? "";
}

export async function startMic(): Promise<void> {
  if (wavCapture || (recorder && recorder.state === "recording")) return;
  const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
  const ctx = context();
  if (ctx.state === "suspended") await ctx.resume();
  const node = ctx.createMediaStreamSource(stream);
  const analyser = ctx.createAnalyser();
  analyser.fftSize = 256;
  node.connect(analyser);
  micAnalyser = analyser;
  if (isMacWebKit() && typeof ctx.createScriptProcessor === "function") {
    startWavCapture(stream, ctx, node);
    return;
  }
  const mime = recorderMime();
  const rec = mime ? new MediaRecorder(stream, { mimeType: mime }) : new MediaRecorder(stream);
  chunks = [];
  rec.ondataavailable = (event) => {
    if (event.data.size > 0) chunks.push(event.data);
  };
  rec.start();
  recorder = rec;
}

export function stopMic(): Promise<{ base64: string; mime: string }> {
  if (wavCapture) {
    const capture = wavCapture;
    wavCapture = null; // a second stop while this one finishes must not pack it twice
    return new Promise((resolve, reject) => {
      // Let the last audio callback land before packing the samples.
      setTimeout(() => {
        try {
          resolve(stopWavCapture(capture));
        } catch (err) {
          reject(err);
        }
      }, 60);
    });
  }
  const rec = recorder;
  if (!rec) return Promise.reject(new Error("The microphone is not recording."));
  return new Promise((resolve, reject) => {
    rec.onstop = () => {
      rec.stream.getTracks().forEach((track) => track.stop());
      recorder = null;
      micAnalyser = null;
      // Keep the format the recorder really produced; never relabel it as WebM.
      const recordedType = rec.mimeType || chunks.find((chunk) => chunk.type)?.type || "";
      const blob = new Blob(chunks, { type: recordedType });
      chunks = [];
      const reader = new FileReader();
      reader.onerror = () => reject(new Error("Could not read the recording."));
      reader.onload = () => {
        const result = String(reader.result ?? "");
        const base64 = result.split(",")[1] ?? "";
        resolve({ base64, mime: recordedType });
      };
      reader.readAsDataURL(blob);
    };
    rec.stop();
  });
}

let current: HTMLAudioElement | null = null;

/** Play MP3 from xAI through an analyser so the orb can pulse with it. */
export async function playMp3(base64: string): Promise<void> {
  const epoch = speechEpoch;
  current?.pause();
  try {
    speechSource?.stop();
  } catch {
    // The buffer may already have finished.
  }
  speechAnalyser = null;
  try {
    const ctx = context();
    if (ctx.state === "suspended") await ctx.resume();
    const binary = atob(base64);
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
    const decoded = await ctx.decodeAudioData(bytes.buffer.slice(0));
    if (epoch !== speechEpoch) return;
    const source = ctx.createBufferSource();
    const analyser = ctx.createAnalyser();
    analyser.fftSize = 256;
    source.buffer = decoded;
    source.connect(analyser);
    analyser.connect(ctx.destination);
    speechSource = source;
    speechAnalyser = analyser;
    return await new Promise((resolve) => {
      speechResolve = resolve;
      source.onended = () => {
        if (speechSource === source) {
          speechSource = null;
          speechAnalyser = null;
        }
        if (speechResolve === resolve) speechResolve = null;
        resolve();
      };
      source.start();
    });
  } catch {
    speechAnalyser = null;
    if (epoch !== speechEpoch) return;
    const audio = new Audio(`data:audio/mpeg;base64,${base64}`);
    current = audio;
    return await new Promise((resolve) => {
      speechResolve = resolve;
      const done = () => {
        if (speechResolve === resolve) speechResolve = null;
        resolve();
      };
      audio.onended = done;
      audio.onerror = done;
      void audio.play().catch(done);
    });
  }
}
