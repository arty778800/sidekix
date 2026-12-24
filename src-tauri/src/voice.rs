//! Microphone in, voice out, both through xAI with the same API key.
//!
//! Speech to text: `POST https://api.x.ai/v1/stt` (multipart, model
//! `grok-voice-transcribe-2.0`). Text to speech: `POST https://api.x.ai/v1/tts`
//! (JSON in, MP3 bytes out, default voice `eve`). Checked against xAI's
//! voice docs on 2026-12-05.

use base64::Engine;
use std::time::Duration;

use crate::settings::{self, Settings, STT_MODEL, STT_URL, TTS_URL};

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|err| format!("Could not start the network client: {err}"))
}

fn require_key(settings: &Settings) -> Result<(), String> {
    if settings.api_key.is_empty() {
        Err("Add your xAI API key in Settings before using voice.".into())
    } else {
        Ok(())
    }
}

/// Container formats xAI speech-to-text accepts that Sidekix can record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AudioContainer {
    Wav,
    Mp3,
    Mp4,
    Ogg,
    Flac,
    Webm,
}

impl AudioContainer {
    /// Multipart file name and Content-Type that match this container.
    fn upload_names(self) -> (&'static str, &'static str) {
        match self {
            AudioContainer::Wav => ("speech.wav", "audio/wav"),
            AudioContainer::Mp3 => ("speech.mp3", "audio/mpeg"),
            AudioContainer::Mp4 => ("speech.m4a", "audio/mp4"),
            AudioContainer::Ogg => ("speech.ogg", "audio/ogg"),
            AudioContainer::Flac => ("speech.flac", "audio/flac"),
            AudioContainer::Webm => ("speech.webm", "audio/webm"),
        }
    }
}

/// Identify the container from the recording's magic bytes. This is the source of truth: a webview
/// can hand over MP4/AAC or WAV bytes while calling them something else.
fn sniff_container(bytes: &[u8]) -> Option<AudioContainer> {
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
        Some(AudioContainer::Wav)
    } else if bytes.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        // EBML header: WebM (or Matroska, which xAI also reads as a WebM-style upload).
        Some(AudioContainer::Webm)
    } else if bytes.starts_with(b"OggS") {
        Some(AudioContainer::Ogg)
    } else if bytes.starts_with(b"fLaC") {
        Some(AudioContainer::Flac)
    } else if bytes.len() >= 8 && &bytes[4..8] == b"ftyp" {
        Some(AudioContainer::Mp4)
    } else if bytes.starts_with(b"ID3") {
        Some(AudioContainer::Mp3)
    } else if bytes.len() >= 2 && bytes[0] == 0xFF && (bytes[1] & 0xE0) == 0xE0 && (bytes[1] & 0x06) != 0 {
        // MPEG audio frame sync (MP3); ADTS AAC has layer bits 00 and is left to the MIME type.
        Some(AudioContainer::Mp3)
    } else {
        None
    }
}

/// The container implied by a MIME type the webview reported, if any.
fn container_from_mime(mime: &str) -> Option<AudioContainer> {
    let mime = mime.to_ascii_lowercase();
    if mime.contains("wav") {
        Some(AudioContainer::Wav)
    } else if mime.contains("mpeg") || mime.contains("mp3") {
        Some(AudioContainer::Mp3)
    } else if mime.contains("mp4") || mime.contains("m4a") || mime.contains("aac") {
        Some(AudioContainer::Mp4)
    } else if mime.contains("webm") || mime.contains("matroska") {
        // Before the Opus check: WebM is usually "audio/webm;codecs=opus".
        Some(AudioContainer::Webm)
    } else if mime.contains("ogg") || mime.contains("opus") {
        Some(AudioContainer::Ogg)
    } else if mime.contains("flac") {
        Some(AudioContainer::Flac)
    } else {
        None
    }
}

/// Pick the upload format: the bytes' own header wins, then the MIME type the frontend sent.
/// Unknown audio falls back to WebM, the format WebView2 and WebKitGTK record.
fn upload_format(bytes: &[u8], mime: &str) -> (&'static str, &'static str) {
    sniff_container(bytes)
        .or_else(|| container_from_mime(mime))
        .unwrap_or(AudioContainer::Webm)
        .upload_names()
}

/// The upload's file name for a recording type (kept for the MIME-only mapping).
#[cfg(test)]
fn stt_filename(mime: &str) -> &'static str {
    container_from_mime(mime).unwrap_or(AudioContainer::Webm).upload_names().0
}

/// Smallest recording worth sending: anything tinier is an empty or cut-off capture.
const MIN_RECORDING_BYTES: usize = 1024;

#[tauri::command]
pub async fn transcribe(app: tauri::AppHandle, audio_base64: String, mime: String) -> Result<String, String> {
    let island_bid = crate::buddies::active_chat(&app);
    crate::island::buddy_set_active(&app, &island_bid, "transcribing", "Transcribing voice…");
    let res = transcribe_inner(&app, audio_base64, mime).await;
    match &res {
        Ok(_) => crate::island::buddy_clear(&app, &island_bid),
        Err(err) => crate::island::buddy_set_active(&app, &island_bid, "error", err),
    }
    res
}

async fn transcribe_inner(app: &tauri::AppHandle, audio_base64: String, mime: String) -> Result<String, String> {
    let settings = settings::load(app)?.normalized();
    require_key(&settings)?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(audio_base64.trim())
        .map_err(|_| "The recording could not be read.".to_string())?;
    if bytes.len() < MIN_RECORDING_BYTES {
        return Err("The recording was empty or too short. Hold the talk key a little longer.".into());
    }
    if bytes.len() > 12_000_000 {
        return Err("That recording is too long.".into());
    }
    // Label the upload by what the bytes actually are, so MP4/M4A or WAV audio is never sent as .webm.
    let (filename, content_type) = upload_format(&bytes, &mime);
    let part = reqwest::multipart::Part::bytes(bytes)
        .file_name(filename)
        .mime_str(content_type)
        .map_err(|err| format!("Could not pack the recording: {err}"))?;
    let form = reqwest::multipart::Form::new()
        .text("model", STT_MODEL)
        .part("file", part);

    let response = client()?
        .post(STT_URL)
        .bearer_auth(&settings.api_key)
        .header("user-agent", "Sidekix/0.9.5")
        .multipart(form)
        .send()
        .await
        .map_err(|err| {
            eprintln!("Sidekix: speech-to-text failed: {err}");
            "Couldn't reach xAI speech-to-text. Check your connection.".to_string()
        })?;
    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(crate::chat::friendly_http_error(status.as_u16(), &body));
    }
    let value: serde_json::Value = serde_json::from_str(&body)
        .map_err(|_| "xAI sent a transcript Sidekix could not read.".to_string())?;
    let text = value
        .get("text")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if text.is_empty() {
        Err("No words were picked up. Try again a bit closer to the mic.".into())
    } else {
        Ok(text)
    }
}

#[tauri::command]
pub async fn speak(app: tauri::AppHandle, text: String) -> Result<String, String> {
    let settings = settings::load(&app)?.normalized();
    if settings.muted {
        return Ok(String::new());
    }
    require_key(&settings)?;
    let text = text.trim();
    if text.is_empty() {
        return Ok(String::new());
    }
    // A long answer is still in the chat. Speaking all of it would take a while.
    let spoken: String = text.chars().take(1500).collect();
    let response = client()?
        .post(TTS_URL)
        .bearer_auth(&settings.api_key)
        .header("user-agent", "Sidekix/0.9.5")
        .json(&serde_json::json!({
            "text": spoken,
            "voice_id": settings.voice_id,
            "language": "en",
        }))
        .send()
        .await
        .map_err(|err| {
            eprintln!("Sidekix: text-to-speech failed: {err}");
            "Couldn't reach xAI text-to-speech.".to_string()
        })?;
    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err(crate::chat::friendly_http_error(status.as_u16(), &body));
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|_| "xAI's voice reply was cut off.".to_string())?;
    if bytes.is_empty() {
        return Err("xAI returned silent audio.".into());
    }
    Ok(base64::engine::general_purpose::STANDARD.encode(bytes))
}

#[cfg(test)]
mod tests {
    use super::{sniff_container, stt_filename, upload_format, AudioContainer};

    fn wav_header() -> Vec<u8> {
        let mut v = b"RIFF".to_vec();
        v.extend_from_slice(&36u32.to_le_bytes());
        v.extend_from_slice(b"WAVEfmt ");
        v
    }

    fn mp4_header() -> Vec<u8> {
        let mut v = 32u32.to_be_bytes().to_vec();
        v.extend_from_slice(b"ftypiso5");
        v.extend_from_slice(&1u32.to_be_bytes());
        v.extend_from_slice(b"isomiso5");
        v
    }

    #[test]
    fn recordings_keep_their_file_type() {
        assert_eq!(stt_filename("audio/webm;codecs=opus"), "speech.webm");
        assert_eq!(stt_filename("audio/webm"), "speech.webm");
        assert_eq!(stt_filename("audio/mp4"), "speech.m4a");
        assert_eq!(stt_filename("audio/mp4;codecs=mp4a.40.2"), "speech.m4a");
        assert_eq!(stt_filename("audio/mp4; codecs=mp4a.40.2"), "speech.m4a");
        assert_eq!(stt_filename("audio/x-m4a"), "speech.m4a");
        assert_eq!(stt_filename("audio/ogg;codecs=opus"), "speech.ogg");
        assert_eq!(stt_filename("audio/wav"), "speech.wav");
        assert_eq!(stt_filename("audio/mpeg"), "speech.mp3");
    }

    #[test]
    fn magic_bytes_identify_the_container() {
        assert_eq!(sniff_container(&wav_header()), Some(AudioContainer::Wav));
        assert_eq!(sniff_container(&mp4_header()), Some(AudioContainer::Mp4));
        assert_eq!(sniff_container(&[0x1A, 0x45, 0xDF, 0xA3, 0x9F, 0x42]), Some(AudioContainer::Webm));
        assert_eq!(sniff_container(b"OggS\0\0"), Some(AudioContainer::Ogg));
        assert_eq!(sniff_container(b"fLaC\0\0\0\0"), Some(AudioContainer::Flac));
        assert_eq!(sniff_container(b"ID3\x04\0"), Some(AudioContainer::Mp3));
        assert_eq!(sniff_container(&[0x00, 0x01, 0x02, 0x03]), None);
        assert_eq!(sniff_container(&[]), None);
    }

    #[test]
    fn upload_label_follows_the_bytes_not_a_wrong_mime() {
        // macOS WAV capture, correctly labeled.
        assert_eq!(upload_format(&wav_header(), "audio/wav"), ("speech.wav", "audio/wav"));
        // MP4/AAC bytes mislabeled as WebM by the webview must go up as m4a/mp4.
        assert_eq!(upload_format(&mp4_header(), "audio/webm"), ("speech.m4a", "audio/mp4"));
        assert_eq!(upload_format(&mp4_header(), ""), ("speech.m4a", "audio/mp4"));
        // WAV bytes mislabeled as WebM.
        assert_eq!(upload_format(&wav_header(), "audio/webm"), ("speech.wav", "audio/wav"));
        // Real WebM from WebView2 / WebKitGTK stays WebM.
        assert_eq!(
            upload_format(&[0x1A, 0x45, 0xDF, 0xA3, 0x01], "audio/webm;codecs=opus"),
            ("speech.webm", "audio/webm")
        );
        assert_eq!(upload_format(b"OggSxxxx", "audio/ogg;codecs=opus"), ("speech.ogg", "audio/ogg"));
    }

    #[test]
    fn unknown_bytes_fall_back_to_the_reported_mime_then_webm() {
        assert_eq!(upload_format(&[0, 0, 0, 0], "audio/mp4"), ("speech.m4a", "audio/mp4"));
        assert_eq!(upload_format(&[0, 0, 0, 0], "audio/wav"), ("speech.wav", "audio/wav"));
        assert_eq!(upload_format(&[0, 0, 0, 0], ""), ("speech.webm", "audio/webm"));
        assert_eq!(upload_format(&[0, 0, 0, 0], "audio/webm;codecs=opus"), ("speech.webm", "audio/webm"));
    }
}
