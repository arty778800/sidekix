//! Clean-room streaming secret redactor (Phase A1).
//!
//! Holds back a sliding tail (~256 bytes, or an open PEM private-key block) during streaming
//! so API keys, bearer tokens, and private keys split across chunk boundaries are redacted
//! before reaching the chat UI or log files.

const HOLD_BACK_BYTES: usize = 256;
const MAX_PEM_HOLD_BYTES: usize = 16 * 1024;

const PEM_BEGIN_PREFIX: &str = "-----BEGIN ";
const PEM_PRIVATE_SUFFIX: &str = "PRIVATE KEY-----";
const PEM_END_PREFIX: &str = "-----END ";

/// Prefixed secret formats: (prefix, min_tail_len, allowed_tail_kind, replacement_tag).
#[derive(Clone, Copy)]
enum TailKind {
    Token,      // A-Za-z0-9_-
    AlnumUnder, // A-Za-z0-9_
    AlnumDash,  // A-Za-z0-9-
    Alnum,      // A-Za-z0-9
    UpperNum,   // A-Z0-9
}

impl TailKind {
    fn matches(self, b: u8) -> bool {
        match self {
            TailKind::Token => b.is_ascii_alphanumeric() || b == b'_' || b == b'-',
            TailKind::AlnumUnder => b.is_ascii_alphanumeric() || b == b'_',
            TailKind::AlnumDash => b.is_ascii_alphanumeric() || b == b'-',
            TailKind::Alnum => b.is_ascii_alphanumeric(),
            TailKind::UpperNum => b.is_ascii_uppercase() || b.is_ascii_digit(),
        }
    }
}

const PREFIX_RULES: &[(&str, usize, TailKind, &str)] = &[
    // Anthropic
    ("sk-ant-", 20, TailKind::Token, "[REDACTED:ANTHROPIC_KEY]"),
    // OpenAI project / service-account / admin / legacy
    ("sk-proj-", 20, TailKind::Token, "[REDACTED:OPENAI_KEY]"),
    ("sk-svcacct-", 20, TailKind::Token, "[REDACTED:OPENAI_KEY]"),
    ("sk-admin-", 20, TailKind::Token, "[REDACTED:OPENAI_KEY]"),
    ("sk-", 20, TailKind::Token, "[REDACTED:API_KEY]"),
    // xAI
    ("xai-", 20, TailKind::Token, "[REDACTED:XAI_KEY]"),
    // GitHub
    ("github_pat_", 20, TailKind::AlnumUnder, "[REDACTED:GITHUB_TOKEN]"),
    ("ghp_", 20, TailKind::AlnumUnder, "[REDACTED:GITHUB_TOKEN]"),
    ("gho_", 20, TailKind::AlnumUnder, "[REDACTED:GITHUB_TOKEN]"),
    ("ghu_", 20, TailKind::AlnumUnder, "[REDACTED:GITHUB_TOKEN]"),
    ("ghs_", 20, TailKind::AlnumUnder, "[REDACTED:GITHUB_TOKEN]"),
    ("ghr_", 20, TailKind::AlnumUnder, "[REDACTED:GITHUB_TOKEN]"),
    // AWS Access Key ID
    ("AKIA", 16, TailKind::UpperNum, "[REDACTED:AWS_KEY]"),
    ("ASIA", 16, TailKind::UpperNum, "[REDACTED:AWS_KEY]"),
    // Slack
    ("xoxb-", 16, TailKind::AlnumDash, "[REDACTED:SLACK_TOKEN]"),
    ("xoxp-", 16, TailKind::AlnumDash, "[REDACTED:SLACK_TOKEN]"),
    ("xoxa-", 16, TailKind::AlnumDash, "[REDACTED:SLACK_TOKEN]"),
    ("xoxr-", 16, TailKind::AlnumDash, "[REDACTED:SLACK_TOKEN]"),
    ("xoxs-", 16, TailKind::AlnumDash, "[REDACTED:SLACK_TOKEN]"),
    // Google API key
    ("AIza", 30, TailKind::Token, "[REDACTED:GOOGLE_KEY]"),
    // Stripe
    ("sk_live_", 16, TailKind::Alnum, "[REDACTED:STRIPE_KEY]"),
    ("sk_test_", 16, TailKind::Alnum, "[REDACTED:STRIPE_KEY]"),
    ("rk_live_", 16, TailKind::Alnum, "[REDACTED:STRIPE_KEY]"),
    ("rk_test_", 16, TailKind::Alnum, "[REDACTED:STRIPE_KEY]"),
    // Hugging Face
    ("hf_", 20, TailKind::Alnum, "[REDACTED:HF_TOKEN]"),
];

fn is_word_boundary_before(bytes: &[u8], idx: usize) -> bool {
    if idx == 0 {
        return true;
    }
    let prev = bytes[idx - 1];
    !(prev.is_ascii_alphanumeric() || prev == b'_')
}

fn is_bearer_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'~' | b'+' | b'/' | b'=' | b'-')
}

/// Redact PEM private key blocks, known API key prefixes, and Bearer tokens in one string.
pub fn redact_str(input: &str) -> String {
    if input.is_empty() {
        return String::new();
    }
    let after_pem = redact_pem_blocks(input);
    let after_bearer = redact_bearer_tokens(&after_pem);
    redact_prefixed_tokens(&after_bearer)
}

fn redact_pem_blocks(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut pos = 0;
    while pos < input.len() {
        let rest = &input[pos..];
        let Some(rel_begin) = rest.find(PEM_BEGIN_PREFIX) else {
            out.push_str(rest);
            break;
        };
        let begin_idx = pos + rel_begin;
        let after_begin = &input[begin_idx..];
        let line_end = after_begin.find('\n').unwrap_or(after_begin.len());
        let header_line = after_begin[..line_end].trim_end_matches('\r');
        if !header_line.ends_with(PEM_PRIVATE_SUFFIX) {
            out.push_str(&input[pos..begin_idx + PEM_BEGIN_PREFIX.len()]);
            pos = begin_idx + PEM_BEGIN_PREFIX.len();
            continue;
        }
        if let Some(rel_end) = after_begin[line_end..].find(PEM_END_PREFIX) {
            let end_start = begin_idx + line_end + rel_end;
            let tail = &input[end_start..];
            if let Some(rel_close) = tail.find(PEM_PRIVATE_SUFFIX) {
                let block_end = end_start + rel_close + PEM_PRIVATE_SUFFIX.len();
                out.push_str(&input[pos..begin_idx]);
                out.push_str("[REDACTED:PRIVATE_KEY]");
                pos = block_end;
                continue;
            }
        }
        out.push_str(&input[pos..begin_idx]);
        out.push_str("[REDACTED:PRIVATE_KEY]");
        break;
    }
    out
}

fn redact_bearer_tokens(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes.len() - i >= 7
            && is_word_boundary_before(bytes, i)
            && bytes[i..i + 6].eq_ignore_ascii_case(b"bearer")
            && (bytes[i + 6] == b' ' || bytes[i + 6] == b'\t')
        {
            let mut j = i + 7;
            while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
                j += 1;
            }
            let tok_start = j;
            while j < bytes.len() && is_bearer_token_byte(bytes[j]) {
                j += 1;
            }
            let tok_len = j - tok_start;
            if tok_len >= 20 && !input[tok_start..j].starts_with("[REDACTED") {
                out.push_str(&input[i..tok_start]);
                out.push_str("[REDACTED:BEARER_TOKEN]");
                i = j;
                continue;
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_prefixed_tokens(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        let mut matched = false;
        if is_word_boundary_before(bytes, i) {
            for &(prefix, min_tail, kind, tag) in PREFIX_RULES {
                if input[i..].starts_with(prefix) {
                    let tail_start = i + prefix.len();
                    let mut j = tail_start;
                    while j < bytes.len() && kind.matches(bytes[j]) {
                        j += 1;
                    }
                    let tail_len = j - tail_start;
                    let valid = if prefix == "AKIA" || prefix == "ASIA" {
                        tail_len == 16
                    } else {
                        tail_len >= min_tail
                    };
                    if valid {
                        out.push_str(tag);
                        i = j;
                        matched = true;
                        break;
                    }
                }
            }
        }
        if !matched {
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn floor_char_boundary(s: &str, mut idx: usize) -> usize {
    if idx >= s.len() {
        return s.len();
    }
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

/// Streaming secret redactor with sliding-tail hold-back.
#[derive(Debug, Default)]
pub struct StreamRedactor {
    pending: String,
}

impl StreamRedactor {
    pub fn new() -> Self {
        Self { pending: String::new() }
    }

    /// Push a streaming delta chunk and return the safe, redacted prefix ready to emit.
    pub fn push(&mut self, chunk: &str) -> String {
        if chunk.is_empty() {
            return String::new();
        }
        self.pending.push_str(chunk);

        if let Some(begin_pos) = self.pending.find(PEM_BEGIN_PREFIX) {
            let tail = &self.pending[begin_pos..];
            let has_end = tail
                .find(PEM_END_PREFIX)
                .and_then(|e| tail[e..].find(PEM_PRIVATE_SUFFIX))
                .is_some();
            if !has_end && tail.len() < MAX_PEM_HOLD_BYTES {
                if begin_pos == 0 {
                    return String::new();
                }
                let prefix = self.pending[..begin_pos].to_string();
                self.pending = self.pending[begin_pos..].to_string();
                return redact_str(&prefix);
            }
        }

        if self.pending.len() <= HOLD_BACK_BYTES {
            return String::new();
        }

        let mut split_at = floor_char_boundary(&self.pending, self.pending.len() - HOLD_BACK_BYTES);

        let bytes = self.pending.as_bytes();
        let scan_floor = split_at.saturating_sub(96);
        let mut back = split_at;
        while back > scan_floor {
            let b = bytes[back - 1];
            if b.is_ascii_whitespace() || matches!(b, b'"' | b'\'' | b',' | b';' | b')' | b']' | b'}') {
                split_at = back;
                break;
            }
            back -= 1;
        }
        split_at = floor_char_boundary(&self.pending, split_at);
        if split_at == 0 {
            return String::new();
        }

        let ready = self.pending[..split_at].to_string();
        self.pending = self.pending[split_at..].to_string();
        redact_str(&ready)
    }

    /// Flush and redact any remaining held-back bytes at end of stream / tool call / error.
    pub fn finish(&mut self) -> String {
        if self.pending.is_empty() {
            return String::new();
        }
        let rest = std::mem::take(&mut self.pending);
        redact_str(&rest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_common_api_keys_and_tokens() {
        let sample = concat!(
            "openai=sk-proj-abcdefghijklmnopqrstuvwxyz123456 ",
            "anthropic=sk-ant-api03-abcdefghijklmnopqrstuvwxyz ",
            "xai=xai-abcdefghijklmnopqrstuvwxyz123456 ",
            "gh=ghp_1234567890abcdefghijklmnopqrstuv ",
            "aws=AKIAIOSFODNN7EXAMPLE ",
            "slack=xoxb-123456789012-123456789012-abcdef ",
            "auth=Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.payload.sig"
        );
        let out = redact_str(sample);
        assert!(out.contains("[REDACTED:OPENAI_KEY]"), "got: {out}");
        assert!(out.contains("[REDACTED:ANTHROPIC_KEY]"), "got: {out}");
        assert!(out.contains("[REDACTED:XAI_KEY]"), "got: {out}");
        assert!(out.contains("[REDACTED:GITHUB_TOKEN]"), "got: {out}");
        assert!(out.contains("[REDACTED:AWS_KEY]"), "got: {out}");
        assert!(out.contains("[REDACTED:SLACK_TOKEN]"), "got: {out}");
        assert!(out.contains("Bearer [REDACTED:BEARER_TOKEN]"), "got: {out}");
        assert!(!out.contains("AKIAIOSFODNN7EXAMPLE"));
        assert!(!out.contains("ghp_1234567890"));
        assert!(!out.contains("xai-abcdefghij"));
    }

    #[test]
    fn leaves_safe_normal_text_untouched() {
        let text = "Hello Alex! Let's review the sk-short label, Bearers of news, and normal URLs like https://example.com/docs/page?v=1.";
        assert_eq!(redact_str(text), text);
    }

    #[test]
    fn streaming_redacts_secret_split_across_chunks() {
        let mut r = StreamRedactor::new();
        let mut out = String::new();
        let chunks = [
            "Here is your key: xai-1234567",
            "890abcdefghij",
            "klmnopqrstuv and some trailing normal text ",
            &"x".repeat(300),
        ];
        for c in chunks {
            out.push_str(&r.push(c));
        }
        out.push_str(&r.finish());
        assert!(out.contains("[REDACTED:XAI_KEY]"), "got: {out}");
        assert!(!out.contains("xai-1234567"));
        assert!(out.contains("Here is your key: "));
    }

    #[test]
    fn streaming_redacts_pem_block_spanning_many_chunks() {
        let mut r = StreamRedactor::new();
        let mut out = String::new();
        let chunks = [
            "Before key.\n-----BEGIN RSA ",
            "PRIVATE KEY-----\nMIIEpAIBAAKCAQEA0Z3VS5JJcds3xfn/",
            "ygWyF8PbnGy0AHB7Mhg\nsecretbodyline2\n",
            "-----END RSA PRIVATE KEY-----\nAfter key.",
        ];
        for c in chunks {
            out.push_str(&r.push(c));
        }
        out.push_str(&r.finish());
        assert_eq!(out, "Before key.\n[REDACTED:PRIVATE_KEY]\nAfter key.");
    }

    #[test]
    fn streaming_handles_utf8_multibyte_and_trailing_flush() {
        let mut r = StreamRedactor::new();
        let mut out = String::new();
        let text = format!("こんにちは 🌟 {} end", "あ".repeat(120));
        let chars: Vec<char> = text.chars().collect();
        for slice in chars.chunks(19) {
            let s: String = slice.iter().collect();
            out.push_str(&r.push(&s));
        }
        out.push_str(&r.finish());
        assert_eq!(out, text);
    }
}
