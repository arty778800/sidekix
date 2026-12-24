//! Safe, bounded live web-app deep probe + verified site playbooks for Instant Action recipe packs.
//!
//! Security & SSRF invariants:
//! - Only `http://` and `https://` URLs on default/standard web ports (80/443).
//! - Rejects embedded userinfo, localhost/local domains, private/loopback/link-local/unspecified IPs.
//! - Resolves DNS before connecting and validates every resolved IP address.
//! - Follows at most 4 redirects manually, re-validating every redirect target.
//! - Zero cookies, zero Authorization headers, strict timeouts and response byte caps.

use futures_util::StreamExt;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::{Duration, Instant};

const MAX_REDIRECTS: usize = 4;
const PER_REQ_TIMEOUT_MS: u64 = 3800;
const TOTAL_PROBE_BUDGET_MS: u64 = 6800;
const MAX_HTML_BYTES: usize = 512 * 1024;
const MAX_MANIFEST_BYTES: usize = 256 * 1024;
const MAX_API_BYTES: usize = 128 * 1024;
const PROBE_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredShortcut {
    pub title: String,
    pub description: String,
    pub url: String,
    pub origin: String, // "manifest" | "search_form" | "page_link" | "api_hint"
    pub is_query_template: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppProbeResult {
    pub app_display_name: Option<String>,
    pub manifest_url: Option<String>,
    pub shortcuts: Vec<DiscoveredShortcut>,
    pub probe_sources: Vec<String>,
    pub probe_summary: String,
    pub bot_challenged: bool,
    pub public_api_live: bool,
}

#[derive(Debug, Clone)]
pub struct PlaybookItem {
    pub key: &'static str,
    pub title: String,
    pub description: String,
    pub triggers: Vec<String>,
    pub target_type: &'static str,
    pub target_value: String,
    pub permission_tier: &'static str,
    pub origin: &'static str,
    pub requires_auth: bool,
    pub needs_note: Option<String>,
}

/// Returns true iff an IP address is a globally routable public address.
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => is_public_ipv6(v6),
    }
}

fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    if ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_unspecified()
        || ip.is_multicast()
        || ip.is_documentation()
    {
        return false;
    }
    // CGNAT 100.64.0.0/10
    if o[0] == 100 && (o[1] & 0b1100_0000) == 64 {
        return false;
    }
    // 0.0.0.0/8, 192.0.0.0/24, 198.18.0.0/15, 240.0.0.0/4
    if o[0] == 0
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        || (o[0] == 198 && (o[1] == 18 || o[1] == 19))
        || o[0] >= 240
    {
        return false;
    }
    true
}

fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
        return false;
    }
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_ipv4(v4);
    }
    let seg0 = ip.segments()[0];
    // Unique local fc00::/7
    if (seg0 & 0xfe00) == 0xfc00 {
        return false;
    }
    // Link-local fe80::/10
    if (seg0 & 0xffc0) == 0xfe80 {
        return false;
    }
    // Documentation 2001:db8::/32
    if seg0 == 0x2001 && ip.segments()[1] == 0x0db8 {
        return false;
    }
    true
}

/// Strictly validate an external HTTP(S) URL for safe unauthenticated probing (SSRF guard).
pub fn validate_probe_url(raw: &str) -> Result<Url, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 {
        return Err("Empty or overly long URL.".into());
    }
    let url = Url::parse(trimmed).map_err(|e| format!("Invalid URL: {e}"))?;
    match url.scheme() {
        "http" | "https" => {}
        other => return Err(format!("Blocked URL scheme '{other}'.")),
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("URLs with embedded credentials are not allowed.".into());
    }
    if let Some(port) = url.port() {
        if port != 80 && port != 443 {
            return Err(format!("Blocked non-standard port {port}."));
        }
    }
    let Some(host_str) = url.host_str() else {
        return Err("URL is missing a host.".into());
    };
    let bare = host_str.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<IpAddr>() {
        if !is_public_ip(ip) {
            return Err(format!("Blocked non-public IP host {ip}."));
        }
    } else {
        let d = host_str.trim_end_matches('.').to_ascii_lowercase();
        if d.is_empty()
            || d == "localhost"
            || d.ends_with(".localhost")
            || d.ends_with(".local")
            || d.ends_with(".internal")
            || d.ends_with(".home.arpa")
            || !d.contains('.')
        {
            return Err(format!("Blocked local or private domain '{host_str}'."));
        }
    }
    Ok(url)
}

async fn validate_dns_public(url: &Url) -> Result<(), String> {
    let host = url.host_str().ok_or_else(|| "Missing host.".to_string())?;
    let port = url.port_or_known_default().unwrap_or(443);
    let addrs = tokio::time::timeout(
        Duration::from_millis(2000),
        tokio::net::lookup_host((host, port)),
    )
    .await
    .map_err(|_| "DNS lookup timed out.".to_string())?
    .map_err(|e| format!("DNS lookup failed: {e}"))?;

    let mut saw_any = false;
    for addr in addrs {
        saw_any = true;
        if !is_public_ip(addr.ip()) {
            return Err(format!("Blocked non-public resolved IP {}.", addr.ip()));
        }
    }
    if !saw_any {
        return Err("DNS returned no addresses.".into());
    }
    Ok(())
}

struct FetchedResponse {
    final_url: Url,
    status: u16,
    content_type: String,
    link_header: String,
    body: String,
}

async fn safe_fetch_text(
    client: &reqwest::Client,
    start_url: &str,
    max_bytes: usize,
    deadline: Instant,
) -> Result<FetchedResponse, String> {
    let mut current = validate_probe_url(start_url)?;
    for _hop in 0..=MAX_REDIRECTS {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("Probe time budget exceeded.".into());
        }
        validate_dns_public(&current).await?;
        let req_timeout = remaining.min(Duration::from_millis(PER_REQ_TIMEOUT_MS));
        let resp = client
            .get(current.clone())
            .header(reqwest::header::USER_AGENT, PROBE_UA)
            .header(
                reqwest::header::ACCEPT,
                "text/html,application/manifest+json,application/json;q=0.9,*/*;q=0.5",
            )
            .timeout(req_timeout)
            .send()
            .await
            .map_err(|e| format!("Fetch error: {e}"))?;

        let status = resp.status().as_u16();
        if (300..400).contains(&status) {
            let Some(loc) = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
            else {
                return Err("Redirect missing Location header.".into());
            };
            let next = current
                .join(loc)
                .map_err(|e| format!("Invalid redirect URL: {e}"))?;
            current = validate_probe_url(next.as_str())?;
            continue;
        }

        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        let link_header = resp
            .headers()
            .get(reqwest::header::LINK)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();

        let mut buf: Vec<u8> = Vec::with_capacity(max_bytes.min(32 * 1024));
        let mut stream = resp.bytes_stream();
        while let Some(chunk_res) = stream.next().await {
            if Instant::now() >= deadline {
                break;
            }
            let Ok(chunk) = chunk_res else { break };
            let space = max_bytes.saturating_sub(buf.len());
            if space == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..chunk.len().min(space)]);
            if buf.len() >= max_bytes {
                break;
            }
        }

        return Ok(FetchedResponse {
            final_url: current,
            status,
            content_type,
            link_header,
            body: String::from_utf8_lossy(&buf).into_owned(),
        });
    }
    Err("Too many redirects.".into())
}

/// Detect Cloudflare / bot-verification interstitial pages so we don't parse them as app content.
pub fn is_bot_challenge_html(html: &str) -> bool {
    let lower = html.to_ascii_lowercase();
    lower.contains("<title>just a moment...</title>")
        || lower.contains("challenges.cloudflare.com")
        || lower.contains("cf-browser-verification")
        || lower.contains("attention required! | cloudflare")
}

fn decode_html_entities(raw: &str) -> String {
    raw.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
}

fn strip_html_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    decode_html_entities(&out)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn extract_attr(tag: &str, attr_name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let needle = format!("{attr_name}=");
    let mut search_from = 0usize;
    while let Some(pos) = lower[search_from..].find(&needle) {
        let abs = search_from + pos;
        let prev_ok = abs == 0
            || lower.as_bytes()[abs - 1].is_ascii_whitespace()
            || lower.as_bytes()[abs - 1] == b'<';
        if !prev_ok {
            search_from = abs + needle.len();
            continue;
        }
        let val_start = abs + needle.len();
        let rest = tag[val_start..].trim_start();
        if rest.is_empty() {
            return None;
        }
        let first = rest.as_bytes()[0];
        if first == b'"' || first == b'\'' {
            let quote = first as char;
            let inner = &rest[1..];
            if let Some(end) = inner.find(quote) {
                return Some(decode_html_entities(inner[..end].trim()));
            }
            return None;
        } else {
            let end = rest
                .find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
                .unwrap_or(rest.len());
            return Some(decode_html_entities(rest[..end].trim()));
        }
    }
    None
}

fn same_site_origin(base: &Url, candidate: &Url) -> bool {
    let (Some(bh), Some(ch)) = (base.host_str(), candidate.host_str()) else {
        return false;
    };
    let bh = bh.to_ascii_lowercase();
    let ch = ch.to_ascii_lowercase();
    if bh == ch {
        return true;
    }
    // Allow www. <-> apex of same host
    let bh_strip = bh.strip_prefix("www.").unwrap_or(&bh);
    let ch_strip = ch.strip_prefix("www.").unwrap_or(&ch);
    bh_strip == ch_strip
}

#[derive(Debug, Default)]
pub struct ManifestExtract {
    pub display_name: Option<String>,
    pub shortcuts: Vec<DiscoveredShortcut>,
}

/// Parse a W3C Web App Manifest JSON for display name, `shortcuts[]`, and GET `share_target`.
pub fn parse_web_manifest(json_str: &str, manifest_url: &str) -> ManifestExtract {
    let mut out = ManifestExtract::default();
    let Ok(base) = Url::parse(manifest_url) else {
        return out;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(json_str) else {
        return out;
    };

    out.display_name = val
        .get("short_name")
        .or_else(|| val.get("name"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 48)
        .map(String::from);

    let mut seen_urls: HashSet<String> = HashSet::new();

    if let Some(arr) = val.get("shortcuts").and_then(|v| v.as_array()) {
        for item in arr.iter().take(12) {
            let name = item
                .get("name")
                .or_else(|| item.get("short_name"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            let raw_url = item.get("url").and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
            if name.is_empty() || raw_url.is_empty() {
                continue;
            }
            let Ok(resolved) = base.join(raw_url) else {
                continue;
            };
            if validate_probe_url(resolved.as_str()).is_err() || !same_site_origin(&base, &resolved)
            {
                continue;
            }
            let url_str = resolved.to_string();
            if !seen_urls.insert(url_str.clone()) {
                continue;
            }
            let desc = item
                .get("description")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .unwrap_or_else(|| format!("Open {name} (from web app manifest)."));
            out.shortcuts.push(DiscoveredShortcut {
                title: name.to_string(),
                description: desc,
                url: url_str,
                origin: "manifest".to_string(),
                is_query_template: false,
            });
        }
    }

    if let Some(st) = val.get("share_target").and_then(|v| v.as_object()) {
        let method = st
            .get("method")
            .and_then(|v| v.as_str())
            .unwrap_or("GET")
            .to_ascii_uppercase();
        if method == "GET" {
            if let Some(action) = st.get("action").and_then(|v| v.as_str()).map(str::trim) {
                let param_name = st
                    .get("params")
                    .and_then(|p| p.as_object())
                    .and_then(|p| {
                        p.get("text")
                            .or_else(|| p.get("title"))
                            .or_else(|| p.get("url"))
                    })
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                if let (Ok(resolved), Some(param)) = (base.join(action), param_name) {
                    if validate_probe_url(resolved.as_str()).is_ok()
                        && same_site_origin(&base, &resolved)
                    {
                        let sep = if resolved.query().is_some() { "&" } else { "?" };
                        let templ = format!("{resolved}{sep}{param}={{query}}");
                        if seen_urls.insert(templ.clone()) {
                            let label = out
                                .display_name
                                .as_deref()
                                .map(|n| format!("Search {n}"))
                                .unwrap_or_else(|| "Search App".to_string());
                            out.shortcuts.push(DiscoveredShortcut {
                                title: label,
                                description: "Search using web manifest share_target.".into(),
                                url: templ,
                                origin: "manifest".to_string(),
                                is_query_template: true,
                            });
                        }
                    }
                }
            }
        }
    }

    out
}

#[derive(Debug, Default)]
pub struct HtmlExtract {
    pub title: Option<String>,
    pub manifest_url: Option<String>,
    pub search_shortcuts: Vec<DiscoveredShortcut>,
    pub page_links: Vec<DiscoveredShortcut>,
}

/// Extract manifest link, search forms, and high-signal same-origin navigation links from HTML.
pub fn parse_html_probe(html: &str, base_url: &str) -> HtmlExtract {
    let mut out = HtmlExtract::default();
    if is_bot_challenge_html(html) {
        return out;
    }
    let Ok(base) = Url::parse(base_url) else {
        return out;
    };
    let lower = html.to_ascii_lowercase();

    // 1. <title>
    if let Some(t_start) = lower.find("<title") {
        if let Some(gt) = lower[t_start..].find('>') {
            let content_start = t_start + gt + 1;
            if let Some(t_end) = lower[content_start..].find("</title>") {
                let raw_title = strip_html_tags(&html[content_start..content_start + t_end]);
                let tl = raw_title.to_ascii_lowercase();
                if !raw_title.is_empty()
                    && raw_title.len() <= 64
                    && !tl.contains("deprecated")
                    && !tl.contains("just a moment")
                    && !tl.contains("access denied")
                {
                    out.title = Some(raw_title);
                }
            }
        }
    }

    // 2. <link rel="manifest" href="...">
    let mut scan = 0usize;
    while let Some(pos) = lower[scan..].find("<link") {
        let abs = scan + pos;
        let Some(end_rel) = lower[abs..].find('>') else {
            break;
        };
        let tag = &html[abs..=abs + end_rel];
        scan = abs + end_rel + 1;
        let rel = extract_attr(tag, "rel")
            .unwrap_or_default()
            .to_ascii_lowercase();
        if rel.split_whitespace().any(|w| w == "manifest") {
            if let Some(href) = extract_attr(tag, "href") {
                if let Ok(resolved) = base.join(&href) {
                    if validate_probe_url(resolved.as_str()).is_ok() {
                        out.manifest_url = Some(resolved.to_string());
                        break;
                    }
                }
            }
        }
    }

    // 3. Search <form> extraction
    let mut f_scan = 0usize;
    let mut seen_search: HashSet<String> = HashSet::new();
    while let Some(pos) = lower[f_scan..].find("<form") {
        let abs = f_scan + pos;
        let Some(open_end) = lower[abs..].find('>') else {
            break;
        };
        let form_tag = &html[abs..=abs + open_end];
        let body_start = abs + open_end + 1;
        let close_rel = lower[body_start..]
            .find("</form>")
            .unwrap_or_else(|| (lower.len() - body_start).min(4000));
        let form_body = &html[body_start..body_start + close_rel];
        f_scan = body_start + close_rel;

        let method = extract_attr(form_tag, "method")
            .unwrap_or_else(|| "get".into())
            .to_ascii_lowercase();
        if method != "get" {
            continue;
        }
        let action_raw = extract_attr(form_tag, "action").unwrap_or_else(|| "/".into());
        let Ok(resolved_action) = base.join(&action_raw) else {
            continue;
        };
        if validate_probe_url(resolved_action.as_str()).is_err()
            || !same_site_origin(&base, &resolved_action)
        {
            continue;
        }

        // Look for search input inside form_body
        let fb_lower = form_body.to_ascii_lowercase();
        let mut i_scan = 0usize;
        let mut found_param: Option<String> = None;
        while let Some(ipos) = fb_lower[i_scan..].find("<input") {
            let iabs = i_scan + ipos;
            let Some(iend) = fb_lower[iabs..].find('>') else {
                break;
            };
            let itag = &form_body[iabs..=iabs + iend];
            i_scan = iabs + iend + 1;
            let itype = extract_attr(itag, "type")
                .unwrap_or_else(|| "text".into())
                .to_ascii_lowercase();
            let iname = extract_attr(itag, "name").unwrap_or_default();
            let iname_l = iname.to_ascii_lowercase();
            let is_search_input = itype == "search"
                || (itype == "text"
                    && matches!(
                        iname_l.as_str(),
                        "q" | "query" | "search" | "s" | "k" | "keyword" | "term" | "search_query"
                    ));
            if is_search_input && !iname.is_empty() {
                found_param = Some(iname);
                break;
            }
        }
        if let Some(param) = found_param {
            let sep = if resolved_action.query().is_some() { "&" } else { "?" };
            let templ = format!("{resolved_action}{sep}{param}={{query}}");
            if seen_search.insert(templ.clone()) {
                out.search_shortcuts.push(DiscoveredShortcut {
                    title: "Search".to_string(),
                    description: format!("Search directly via discovered search form (?{param}=)."),
                    url: templ,
                    origin: "search_form".to_string(),
                    is_query_template: true,
                });
                if out.search_shortcuts.len() >= 2 {
                    break;
                }
            }
        }
    }

    // 4. High-signal same-origin <a href="..."> links
    const NOISE_WORDS: &[&str] = &[
        "login", "log in", "sign in", "sign up", "signup", "register", "logout", "log out",
        "privacy", "terms", "cookie", "legal", "about", "careers", "press", "donate", "patron",
        "support", "help", "faq", "contact", "status", "download", "pricing", "blog", "source code",
        "open source", "changelog", "mobile app", "skip to", "accessibility", "copyright",
    ];
    const ACTION_VERBS: &[&str] = &[
        "play", "create", "new", "start", "puzzle", "puzzles", "bot", "computer", "ai", "analysis",
        "study", "watch", "tv", "search", "explore", "library", "liked", "playlist", "messages",
        "compose", "post", "inbox", "dashboard", "calendar", "docs", "sheets", "slides", "storm",
        "daily", "arena", "tournament", "board", "feed", "trending", "radio", "podcasts", "charts",
        "learn", "practice", "tools", "import", "editor", "lobby",
    ];
    const ASSET_EXTS: &[&str] = &[
        ".png", ".jpg", ".jpeg", ".gif", ".svg", ".webp", ".ico", ".css", ".js", ".pdf", ".zip",
        ".mp4", ".mp3", ".woff", ".woff2",
    ];

    let mut scored: Vec<(i32, DiscoveredShortcut)> = Vec::new();
    let mut seen_urls: HashSet<String> = HashSet::new();
    let mut seen_labels: HashSet<String> = HashSet::new();
    let mut a_scan = 0usize;
    while let Some(pos) = lower[a_scan..].find("<a ") {
        let abs = a_scan + pos;
        let Some(open_end) = lower[abs..].find('>') else {
            break;
        };
        let a_tag = &html[abs..=abs + open_end];
        let inner_start = abs + open_end + 1;
        let Some(close_rel) = lower[inner_start..].find("</a>") else {
            a_scan = inner_start;
            continue;
        };
        a_scan = inner_start + close_rel + 4;
        if close_rel > 400 {
            continue;
        }
        let Some(href) = extract_attr(a_tag, "href") else {
            continue;
        };
        let href_t = href.trim();
        if href_t.is_empty()
            || href_t == "/"
            || href_t.starts_with('#')
            || href_t.starts_with("javascript:")
            || href_t.starts_with("mailto:")
            || href_t.starts_with("tel:")
        {
            continue;
        }
        let Ok(resolved) = base.join(href_t) else {
            continue;
        };
        if validate_probe_url(resolved.as_str()).is_err() || !same_site_origin(&base, &resolved) {
            continue;
        }
        let path_l = resolved.path().to_ascii_lowercase();
        if ASSET_EXTS.iter().any(|ext| path_l.ends_with(ext)) {
            continue;
        }
        let label = strip_html_tags(&html[inner_start..inner_start + close_rel]);
        if label.len() < 2 || label.len() > 38 {
            continue;
        }
        let label_l = label.to_ascii_lowercase();
        if NOISE_WORDS
            .iter()
            .any(|nw| label_l.contains(nw) || path_l.contains(nw))
        {
            continue;
        }
        let mut score = 0i32;
        for verb in ACTION_VERBS {
            if label_l.contains(verb) {
                score += 10;
            }
            if path_l.contains(verb) {
                score += 4;
            }
        }
        // Only keep high-signal action links (not random prose links)
        if score < 10 {
            continue;
        }
        if resolved.path().matches('/').count() <= 2 {
            score += 3;
        }
        let url_str = resolved.to_string();
        if !seen_urls.insert(url_str.clone()) || !seen_labels.insert(label_l) {
            continue;
        }
        scored.push((
            score,
            DiscoveredShortcut {
                title: label.clone(),
                description: format!("Open {label} (discovered from app navigation)."),
                url: url_str,
                origin: "page_link".to_string(),
                is_query_template: false,
            },
        ));
    }

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.title.cmp(&b.1.title)));
    out.page_links = scored.into_iter().take(8).map(|(_, s)| s).collect();
    out
}

fn extract_link_header_url(link_header: &str, rel_target: &str, base: &Url) -> Option<String> {
    for part in link_header.split(',') {
        let lower = part.to_ascii_lowercase();
        if !lower.contains(&format!("rel=\"{rel_target}\""))
            && !lower.contains(&format!("rel={rel_target}"))
        {
            continue;
        }
        let start = part.find('<')?;
        let end = part[start + 1..].find('>')?;
        let raw = part[start + 1..start + 1 + end].trim();
        let resolved = base.join(raw).ok()?;
        if validate_probe_url(resolved.as_str()).is_ok() {
            return Some(resolved.to_string());
        }
    }
    None
}

/// Run a live, bounded, SSRF-safe deep probe of a web app's base URL.
pub async fn probe_web_app(base_url: &str) -> AppProbeResult {
    let mut res = AppProbeResult::default();
    let Ok(parsed_base) = validate_probe_url(base_url) else {
        res.probe_summary = "Skipped live probe (invalid/non-public URL)".into();
        return res;
    };

    let Ok(client) = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
    else {
        res.probe_summary = "Fallback · Category".into();
        return res;
    };

    let deadline = Instant::now() + Duration::from_millis(TOTAL_PROBE_BUDGET_MS);
    let mut manifest_candidates: Vec<String> = Vec::new();
    let mut openapi_candidate: Option<String> = None;

    // 1. Fetch base HTML
    if let Ok(html_resp) = safe_fetch_text(&client, parsed_base.as_str(), MAX_HTML_BYTES, deadline).await {
        if let Some(m) = extract_link_header_url(&html_resp.link_header, "manifest", &html_resp.final_url) {
            manifest_candidates.push(m);
        }
        if let Some(sd) = extract_link_header_url(&html_resp.link_header, "service-desc", &html_resp.final_url) {
            openapi_candidate = Some(sd);
        }

        if html_resp.status == 403 || is_bot_challenge_html(&html_resp.body) {
            res.bot_challenged = true;
        } else if html_resp.status < 400 && html_resp.content_type.contains("html") {
            let ext = parse_html_probe(&html_resp.body, html_resp.final_url.as_str());
            if ext.title.is_some() {
                res.app_display_name = ext.title;
            }
            if let Some(m) = ext.manifest_url {
                manifest_candidates.push(m);
            }
            if !ext.search_shortcuts.is_empty() {
                res.probe_sources.push("search_form".into());
                res.shortcuts.extend(ext.search_shortcuts);
            }
            if !ext.page_links.is_empty() {
                res.probe_sources.push("page_link".into());
                res.shortcuts.extend(ext.page_links);
            }
        }
    }

    // 2. Try web app manifest (from HTML link or standard well-known paths)
    for fallback_path in ["/manifest.webmanifest", "/manifest.json"] {
        if let Ok(u) = parsed_base.join(fallback_path) {
            let s = u.to_string();
            if !manifest_candidates.contains(&s) {
                manifest_candidates.push(s);
            }
        }
    }
    for m_url in manifest_candidates.into_iter().take(2) {
        if Instant::now() >= deadline {
            break;
        }
        if let Ok(m_resp) = safe_fetch_text(&client, &m_url, MAX_MANIFEST_BYTES, deadline).await {
            if m_resp.status == 200 && m_resp.body.trim_start().starts_with('{') {
                let m_ext = parse_web_manifest(&m_resp.body, m_resp.final_url.as_str());
                res.manifest_url = Some(m_resp.final_url.to_string());
                if m_ext.display_name.is_some() {
                    res.app_display_name = m_ext.display_name;
                }
                if !m_ext.shortcuts.is_empty() {
                    // Manifest shortcuts go first (highest signal)
                    let mut combined = m_ext.shortcuts;
                    combined.append(&mut res.shortcuts);
                    res.shortcuts = combined;
                }
                if !res.probe_sources.iter().any(|s| s == "manifest") {
                    res.probe_sources.push("manifest".into());
                }
                break;
            }
        }
    }

    // 3. Lightweight unauthenticated public API / OpenAPI check (if budget allows)
    let host_l = parsed_base.host_str().unwrap_or("").to_ascii_lowercase();
    if Instant::now() < deadline {
        if host_l.ends_with("lichess.org") {
            if let Ok(api_resp) = safe_fetch_text(
                &client,
                "https://lichess.org/api/puzzle/daily",
                MAX_API_BYTES,
                deadline,
            )
            .await
            {
                if api_resp.status == 200 && api_resp.body.trim_start().starts_with('{') {
                    res.public_api_live = true;
                    res.probe_sources.push("public_api".into());
                }
            }
        } else if let Some(oa) = openapi_candidate {
            if let Ok(oa_resp) = safe_fetch_text(&client, &oa, MAX_API_BYTES, deadline).await {
                if oa_resp.status == 200 && oa_resp.body.trim_start().starts_with('{') {
                    res.public_api_live = true;
                    res.probe_sources.push("openapi".into());
                }
            }
        }
    }

    res.probe_summary = build_probe_summary(&res.probe_sources, res.bot_challenged, false);
    res
}

pub fn build_probe_summary(sources: &[String], bot_challenged: bool, has_playbook: bool) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if sources.iter().any(|s| s == "manifest") {
        parts.push("Manifest");
    }
    if sources.iter().any(|s| s == "search_form") {
        parts.push("Search");
    }
    if sources.iter().any(|s| s == "page_link") {
        parts.push("Links");
    }
    if sources.iter().any(|s| s == "public_api" || s == "openapi") {
        parts.push("Public API");
    }
    if has_playbook {
        parts.push("Playbook");
    }
    if parts.is_empty() {
        if bot_challenged {
            "Fallback · Site Challenge".into()
        } else {
            "Fallback · Category".into()
        }
    } else {
        format!("Deep Probe · {}", parts.join(" + "))
    }
}

/// Verified, real, working site playbooks for high-value web apps (Lichess, YouTube Music).
pub fn verified_playbook_for_app(app_name: &str, base_url: Option<&str>) -> Vec<PlaybookItem> {
    let name_l = app_name.trim().to_ascii_lowercase();
    let host_l = base_url
        .and_then(|u| Url::parse(u).ok())
        .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
        .unwrap_or_default();

    // Lichess verified playbook
    if host_l.ends_with("lichess.org") || name_l.contains("lichess") {
        return vec![
            PlaybookItem {
                key: "custom-game",
                title: "Create Custom Chess Game".into(),
                description: "Open Lichess custom game setup to start a new chess match.".into(),
                triggers: vec![
                    "start chess match".into(),
                    "create chess game".into(),
                    "new chess game".into(),
                    "start lichess game".into(),
                ],
                target_type: "url",
                target_value: "https://lichess.org/?user=#hook".into(),
                permission_tier: "instant",
                origin: "playbook",
                requires_auth: false,
                needs_note: None,
            },
            PlaybookItem {
                key: "play-bot",
                title: "Play vs Bot (Stockfish)".into(),
                description: "Start a Lichess game against the Stockfish computer bot.".into(),
                triggers: vec![
                    "play vs bot".into(),
                    "play chess bot".into(),
                    "play against stockfish".into(),
                    "play lichess bot".into(),
                ],
                target_type: "url",
                target_value: "https://lichess.org/#ai".into(),
                permission_tier: "instant",
                origin: "playbook",
                requires_auth: false,
                needs_note: None,
            },
            PlaybookItem {
                key: "puzzles",
                title: "Open Chess Puzzles".into(),
                description: "Jump straight into Lichess tactical chess puzzles.".into(),
                triggers: vec![
                    "open puzzles".into(),
                    "lichess puzzles".into(),
                    "chess puzzles".into(),
                ],
                target_type: "url",
                target_value: "https://lichess.org/training".into(),
                permission_tier: "instant",
                origin: "playbook",
                requires_auth: false,
                needs_note: None,
            },
            PlaybookItem {
                key: "daily-puzzle",
                title: "Daily Chess Puzzle".into(),
                description: "Open today's Lichess Daily Puzzle.".into(),
                triggers: vec![
                    "daily puzzle".into(),
                    "open daily puzzle".into(),
                    "todays chess puzzle".into(),
                ],
                target_type: "url",
                target_value: "https://lichess.org/training/daily".into(),
                permission_tier: "instant",
                origin: "playbook",
                requires_auth: false,
                needs_note: None,
            },
            PlaybookItem {
                key: "puzzle-storm",
                title: "Puzzle Storm".into(),
                description: "Open Lichess Puzzle Storm speed tactics.".into(),
                triggers: vec![
                    "puzzle storm".into(),
                    "open puzzle storm".into(),
                    "play puzzle storm".into(),
                ],
                target_type: "url",
                target_value: "https://lichess.org/storm".into(),
                permission_tier: "instant",
                origin: "playbook",
                requires_auth: false,
                needs_note: None,
            },
            PlaybookItem {
                key: "analysis-board",
                title: "Analysis Board".into(),
                description: "Open the Lichess Analysis Board with engine evaluation.".into(),
                triggers: vec![
                    "analysis board".into(),
                    "open analysis board".into(),
                    "chess analysis".into(),
                ],
                target_type: "url",
                target_value: "https://lichess.org/analysis".into(),
                permission_tier: "instant",
                origin: "playbook",
                requires_auth: false,
                needs_note: None,
            },
            PlaybookItem {
                key: "lichess-tv",
                title: "Watch Lichess TV".into(),
                description: "Watch top-rated live chess games on Lichess TV.".into(),
                triggers: vec!["lichess tv".into(), "watch live chess".into()],
                target_type: "url",
                target_value: "https://lichess.org/tv".into(),
                permission_tier: "instant",
                origin: "playbook",
                requires_auth: false,
                needs_note: None,
            },
            PlaybookItem {
                key: "lookup-player",
                title: "Lookup Chess Player".into(),
                description: "Open a Lichess player profile by username.".into(),
                triggers: vec![
                    "lookup chess player {query}".into(),
                    "search lichess player {query}".into(),
                ],
                target_type: "url",
                target_value: "https://lichess.org/@/{query}".into(),
                permission_tier: "instant",
                origin: "playbook",
                requires_auth: false,
                needs_note: None,
            },
            PlaybookItem {
                key: "cdp-auto-bot",
                title: "Auto-Play vs Bot (CDP + Sidekick)".into(),
                description: "Open Lichess vs Stockfish in a dedicated Sidekix Chrome window and spawn a Web-linked sidekick to play autonomously without moving your mouse.".into(),
                triggers: vec![
                    "auto play vs bot".into(),
                    "sidekick play vs bot".into(),
                    "sidekick play stockfish".into(),
                    "play chess vs bot hands free".into(),
                    "play chess autonomously".into(),
                ],
                target_type: "cdp_handoff",
                target_value: "{\"url\":\"https://lichess.org/#ai\",\"newWindow\":true,\"setupSteps\":[{\"op\":\"wait_for\",\"selector\":\"main, .lobby__app, form, button\",\"timeout_ms\":6000},{\"op\":\"click\",\"text\":\"Play with the computer\",\"timeout_ms\":2500,\"optional\":true},{\"op\":\"click\",\"selector\":\"button.submit, button[type='submit'], .color-submits button\",\"timeout_ms\":2500,\"optional\":true}],\"companionName\":\"Chess Sidekick\",\"goalSummary\":\"Auto-Play Chess vs Stockfish\",\"missionPrompt\":\"You are Web-linked to a dedicated Sidekix Chrome window on Lichess (Play vs Computer). Without moving the user's real mouse, use web_look and web_eval to inspect the page and chessboard (cg-board / piece positions). If the game setup dialog is still open, click to start the game as White or Random. Once the board is live, play strong legal moves using web_click or web_drag, wait briefly for Stockfish's response after each move, and continue until the game finishes or the user asks you to stop. Report each move briefly and summarize the final result.\"}".into(),
                permission_tier: "instant",
                origin: "cdp_handoff",
                requires_auth: false,
                needs_note: None,
            },
            PlaybookItem {
                key: "cdp-auto-storm",
                title: "Auto-Play Puzzle Storm (CDP + Sidekick)".into(),
                description: "Open Lichess Puzzle Storm in a dedicated Sidekix Chrome window and spawn a Web-linked sidekick to solve puzzles hands-free.".into(),
                triggers: vec![
                    "auto play puzzle storm".into(),
                    "sidekick play puzzle storm".into(),
                    "play puzzle storm hands free".into(),
                ],
                target_type: "cdp_handoff",
                target_value: "{\"url\":\"https://lichess.org/storm\",\"newWindow\":true,\"setupSteps\":[{\"op\":\"wait_for\",\"selector\":\"main, button, .storm--home\",\"timeout_ms\":6000},{\"op\":\"click\",\"text\":\"Start\",\"timeout_ms\":3000,\"optional\":true}],\"companionName\":\"Storm Sidekick\",\"goalSummary\":\"Auto-Play Lichess Puzzle Storm\",\"runner\":\"stockfish_storm\",\"missionPrompt\":\"You are Web-linked to a dedicated Sidekix Chrome window on Lichess Puzzle Storm. Play directly from the visible board immediately using mcp__sidekix_web__web_look / web_look and web_click / web_drag. If the page says \\\"Move to start\\\", that means make the first puzzle move directly (no Start button needed). If a Start button is visible instead, click it once with web_click. web_eval is allowed only for one tiny call that reads cg-board / piece classes and their bounding-box pixel coordinates, or to click a visible Start/Reload button if needed. Do NOT fetch /api/storm, .js bundles, compiled scripts, or page HTML/cache. Do NOT hook fetch, XHR, or WebSocket. Do NOT call WebSearch to look up puzzle FENs. Do NOT use the terminal or any command-line tool to search for Stockfish or external engines. Do NOT read memory files, logs, Hugging Face, or use unrelated tools before moving. No reconnaissance loops. If the page shows \\\"This run has expired! CLICK TO RELOAD\\\", \\\"Run ended\\\", \\\"expired\\\", \\\"Play again\\\", or a disconnected banner, click Reload/Start once (or reload the page once) and immediately play the first move on the fresh board. On each puzzle, pick the strongest immediate forcing move (check, capture, mate, fork, skewer, hanging piece) from the visible pieces and execute it right away with web_drag or two web_clicks. Keep going until the timer hits 0:00 or 3 strikes end the run, then report your final score and streak.\"}".into(),
                permission_tier: "instant",
                origin: "cdp_handoff",
                requires_auth: false,
                needs_note: None,
            },
            PlaybookItem {
                key: "cdp-start-storm",
                title: "Start Puzzle Storm (CDP Macro)".into(),
                description: "Open Lichess Puzzle Storm in Sidekix Chrome and click Start over CDP without moving your mouse.".into(),
                triggers: vec![
                    "start puzzle storm".into(),
                    "launch puzzle storm".into(),
                ],
                target_type: "cdp_steps",
                target_value: "{\"newWindow\":true,\"startUrl\":\"https://lichess.org/storm\",\"steps\":[{\"op\":\"wait_for\",\"selector\":\"main, button\",\"timeout_ms\":6000},{\"op\":\"click\",\"text\":\"Start\",\"timeout_ms\":4000,\"optional\":true}]}".into(),
                permission_tier: "instant",
                origin: "cdp_macro",
                requires_auth: false,
                needs_note: None,
            },
            PlaybookItem {
                key: "board-api-move",
                title: "Make Live Move (Board API)".into(),
                description: "Submit a move via Lichess Board API (/api/board/game/{id}/move/{uci}).".into(),
                triggers: vec!["make move {query}".into()],
                target_type: "url",
                target_value: "https://lichess.org/account/oauth/token".into(),
                permission_tier: "ai",
                origin: "api_hint",
                requires_auth: true,
                needs_note: Some(
                    "Lichess Board API requires a personal OAuth token with board:play scope — cannot execute unauthenticated."
                        .into(),
                ),
            },
        ];
    }

    // YouTube Music verified playbook
    if host_l == "music.youtube.com"
        || name_l.contains("youtube music")
        || name_l == "yt music"
    {
        return vec![
            PlaybookItem {
                key: "play-artist",
                title: "Play / Search Artist or Song".into(),
                description: "Search and play an artist, song, or album on YouTube Music.".into(),
                triggers: vec![
                    "play {query} on youtube music".into(),
                    "play {query} on yt music".into(),
                    "play {query}".into(),
                ],
                target_type: "url",
                target_value: "https://music.youtube.com/search?q={query}".into(),
                permission_tier: "instant",
                origin: "playbook",
                requires_auth: false,
                needs_note: None,
            },
            PlaybookItem {
                key: "skip-track",
                title: "Skip / Next Track".into(),
                description: "Skip to the next song in YouTube Music.".into(),
                triggers: vec![
                    "skip song".into(),
                    "next song".into(),
                    "skip track".into(),
                    "skip".into(),
                ],
                target_type: "applescript",
                target_value: "__media__:ytm:next".into(),
                permission_tier: "instant",
                origin: "media",
                requires_auth: false,
                needs_note: None,
            },
            PlaybookItem {
                key: "pause-play",
                title: "Pause / Play Music".into(),
                description: "Toggle YouTube Music playback.".into(),
                triggers: vec![
                    "pause music".into(),
                    "pause youtube music".into(),
                    "resume music".into(),
                    "pause".into(),
                ],
                target_type: "applescript",
                target_value: "__media__:ytm:toggle".into(),
                permission_tier: "instant",
                origin: "media",
                requires_auth: false,
                needs_note: None,
            },
            PlaybookItem {
                key: "prev-track",
                title: "Previous Track".into(),
                description: "Go back to the previous song in YouTube Music.".into(),
                triggers: vec![
                    "previous song".into(),
                    "last track".into(),
                    "previous track".into(),
                ],
                target_type: "applescript",
                target_value: "__media__:ytm:prev".into(),
                permission_tier: "instant",
                origin: "media",
                requires_auth: false,
                needs_note: None,
            },
            PlaybookItem {
                key: "volume-up",
                title: "Volume Up".into(),
                description: "Raise macOS output volume by 10% (clamped to 100%).".into(),
                triggers: vec![
                    "volume up".into(),
                    "turn volume up".into(),
                    "louder".into(),
                ],
                target_type: "applescript",
                target_value: macos_volume_delta_script(10),
                permission_tier: "instant",
                origin: "volume",
                requires_auth: false,
                needs_note: None,
            },
            PlaybookItem {
                key: "volume-down",
                title: "Volume Down".into(),
                description: "Lower macOS output volume by 10% (clamped to 0%).".into(),
                triggers: vec![
                    "volume down".into(),
                    "turn volume down".into(),
                    "quieter".into(),
                ],
                target_type: "applescript",
                target_value: macos_volume_delta_script(-10),
                permission_tier: "instant",
                origin: "volume",
                requires_auth: false,
                needs_note: None,
            },
            PlaybookItem {
                key: "volume-mute",
                title: "Mute / Unmute Volume".into(),
                description: "Toggle macOS system audio mute.".into(),
                triggers: vec![
                    "mute volume".into(),
                    "unmute volume".into(),
                    "toggle mute".into(),
                ],
                target_type: "applescript",
                target_value: "set m to output muted of (get volume settings)\nset volume output muted (not m)".into(),
                permission_tier: "instant",
                origin: "volume",
                requires_auth: false,
                needs_note: None,
            },
            PlaybookItem {
                key: "explore",
                title: "Explore YouTube Music".into(),
                description: "Open YouTube Music Explore for new releases and charts.".into(),
                triggers: vec![
                    "explore youtube music".into(),
                    "youtube music explore".into(),
                ],
                target_type: "url",
                target_value: "https://music.youtube.com/explore".into(),
                permission_tier: "instant",
                origin: "playbook",
                requires_auth: false,
                needs_note: None,
            },
            PlaybookItem {
                key: "library",
                title: "YouTube Music Library".into(),
                description: "Open your saved playlists and library on YouTube Music.".into(),
                triggers: vec![
                    "youtube music library".into(),
                    "open music library".into(),
                ],
                target_type: "url",
                target_value: "https://music.youtube.com/library".into(),
                permission_tier: "instant",
                origin: "playbook",
                requires_auth: false,
                needs_note: None,
            },
            PlaybookItem {
                key: "cdp-play-first",
                title: "Play First Result (CDP Macro)".into(),
                description: "Search YouTube Music in Sidekix Chrome and click Play on the top result over CDP without moving your mouse.".into(),
                triggers: vec![
                    "play first {query}".into(),
                    "play {query} in sidekix chrome".into(),
                    "auto play {query} on youtube music".into(),
                ],
                target_type: "cdp_steps",
                target_value: "{\"newWindow\":true,\"startUrl\":\"https://music.youtube.com/search?q={query}\",\"steps\":[{\"op\":\"wait_for\",\"selector\":\"ytmusic-responsive-list-item-renderer, ytmusic-shelf-renderer\",\"timeout_ms\":7000},{\"op\":\"click\",\"selector\":\"ytmusic-responsive-list-item-renderer ytmusic-play-button-renderer, ytmusic-card-shelf-renderer ytmusic-play-button-renderer\",\"timeout_ms\":4000,\"optional\":true},{\"op\":\"click\",\"aria_label\":\"Play\",\"timeout_ms\":2500,\"optional\":true}]}".into(),
                permission_tier: "instant",
                origin: "cdp_macro",
                requires_auth: false,
                needs_note: None,
            },
            PlaybookItem {
                key: "liked-music",
                title: "Liked Music Playlist".into(),
                description: "Open your Liked Music playlist on YouTube Music.".into(),
                triggers: vec!["liked music".into(), "open liked songs".into()],
                target_type: "url",
                target_value: "https://music.youtube.com/playlist?list=LM".into(),
                permission_tier: "instant",
                origin: "playbook",
                requires_auth: false,
                needs_note: None,
            },
        ];
    }

    Vec::new()
}

/// Safe, clamped (0..=100) macOS AppleScript for adjusting system output volume.
pub fn macos_volume_delta_script(delta: i32) -> String {
    let clamped = delta.clamp(-50, 50);
    if clamped >= 0 {
        let cap = 100 - clamped;
        format!(
            "set v to output volume of (get volume settings)\nif v > {cap} then set v to {cap}\nset volume output volume (v + {clamped})"
        )
    } else {
        let step = -clamped;
        format!(
            "set v to output volume of (get volume settings)\nif v < {step} then set v to {step}\nset volume output volume (v - {step})"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_storm_prompt_forbids_detours_and_handles_expired_runs() {
        let items = verified_playbook_for_app("lichess.org", Some("https://lichess.org/"));
        let storm = items.iter().find(|i| i.key == "cdp-auto-storm").expect("cdp-auto-storm playbook item");
        let spec: serde_json::Value = serde_json::from_str(&storm.target_value).expect("valid handoff JSON");
        let prompt = spec["missionPrompt"].as_str().expect("missionPrompt");
        for needle in [
            "/api/storm",
            ".js bundles",
            "WebSearch",
            "Stockfish",
            "terminal or any command-line tool",
            "memory files",
            "logs",
            "Hugging Face",
            "fetch, XHR, or WebSocket",
            "Move to start",
            "CLICK TO RELOAD",
            "expired",
            "Play again",
            "web_drag",
            "3 strikes",
            "make the first puzzle move directly",
        ] {
            assert!(prompt.contains(needle), "storm prompt missing: {needle}");
        }
        assert_eq!(spec["runner"].as_str(), Some("stockfish_storm"));
        assert_eq!(storm.target_type, "cdp_handoff");
        assert!(storm.triggers.iter().any(|t| t == "auto play puzzle storm"));
        let plain = items.iter().find(|i| i.key == "puzzle-storm").expect("plain puzzle storm");
        assert!(plain.triggers.iter().any(|t| t == "play puzzle storm"));
        assert_eq!(plain.target_type, "url");
    }

    #[test]
    fn ssrf_blocks_private_local_and_unsafe_urls() {
        for bad in [
            "http://localhost/manifest.json",
            "http://127.0.0.1/",
            "http://[::1]/",
            "http://10.0.0.1/",
            "http://192.168.1.5/",
            "http://172.16.0.1/",
            "http://169.254.169.254/latest/meta-data/",
            "http://100.64.0.1/",
            "http://0.0.0.0/",
            "http://user:pass@lichess.org/",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "https://lichess.org:8443/",
            "http://mybox.local/",
        ] {
            assert!(validate_probe_url(bad).is_err(), "expected blocked: {bad}");
        }
        assert!(validate_probe_url("https://lichess.org/").is_ok());
        assert!(validate_probe_url("https://music.youtube.com/manifest.webmanifest").is_ok());
    }

    #[test]
    fn manifest_parser_extracts_shortcuts_and_share_target() {
        let json = r#"{
            "name": "Chess Pro",
            "short_name": "Chess",
            "shortcuts": [
                {"name": "New Game", "description": "Start a game", "url": "/play"},
                {"name": "External Evil", "url": "https://evil.example.net/steal"},
                {"name": "Localhost", "url": "http://127.0.0.1/admin"}
            ],
            "share_target": {
                "action": "/search",
                "method": "GET",
                "params": {"text": "q"}
            }
        }"#;
        let ext = parse_web_manifest(json, "https://chess.example.com/manifest.webmanifest");
        assert_eq!(ext.display_name.as_deref(), Some("Chess"));
        assert_eq!(ext.shortcuts.len(), 2);
        assert_eq!(ext.shortcuts[0].title, "New Game");
        assert_eq!(ext.shortcuts[0].url, "https://chess.example.com/play");
        assert_eq!(ext.shortcuts[0].origin, "manifest");
        assert!(ext.shortcuts[1].is_query_template);
        assert_eq!(ext.shortcuts[1].url, "https://chess.example.com/search?q={query}");
    }

    #[test]
    fn html_parser_extracts_manifest_search_form_and_filters_noise_links() {
        let html = r#"
        <html><head>
            <title>Awesome Arcade</title>
            <link rel="manifest" href="/app.webmanifest">
        </head><body>
            <form action="/find" method="get">
                <input type="search" name="q" placeholder="Search games">
            </form>
            <nav>
                <a href="/play">Play Now</a>
                <a href="/puzzles">Daily Puzzles</a>
                <a href="/privacy">Privacy Policy</a>
                <a href="/login">Sign In</a>
                <a href="https://other.example.org/play">Offsite Play</a>
                <a href="/logo.png">Play Logo</a>
            </nav>
        </body></html>"#;
        let ext = parse_html_probe(html, "https://arcade.example.com/");
        assert_eq!(ext.title.as_deref(), Some("Awesome Arcade"));
        assert_eq!(ext.manifest_url.as_deref(), Some("https://arcade.example.com/app.webmanifest"));
        assert_eq!(ext.search_shortcuts.len(), 1);
        assert_eq!(ext.search_shortcuts[0].url, "https://arcade.example.com/find?q={query}");
        assert_eq!(ext.page_links.len(), 2);
        assert!(ext.page_links.iter().any(|l| l.title == "Play Now"));
        assert!(ext.page_links.iter().any(|l| l.title == "Daily Puzzles"));
    }

    #[test]
    fn volume_applescript_is_clamped_zero_to_hundred() {
        let up = macos_volume_delta_script(10);
        assert!(up.contains("if v > 90 then set v to 90"));
        assert!(up.contains("(v + 10)"));
        let down = macos_volume_delta_script(-10);
        assert!(down.contains("if v < 10 then set v to 10"));
        assert!(down.contains("(v - 10)"));
    }

    #[tokio::test]
    #[ignore]
    async fn live_probe_lichess_and_yt_music() {
        let lichess = probe_web_app("https://lichess.org/").await;
        println!("LIVE_LICHESS={}", serde_json::to_string(&lichess).unwrap());
        let ytm = probe_web_app("https://music.youtube.com/").await;
        println!("LIVE_YTM={}", serde_json::to_string(&ytm).unwrap());
    }
}
