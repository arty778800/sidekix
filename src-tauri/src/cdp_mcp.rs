//! Localhost-only Streamable HTTP MCP bridge exposing Sidekix's target-bound
//! CDP `web_*` tools (`web_look`, `web_click`, `web_drag`, `web_key_hold`,
//! `web_type`, `web_eval`) to subscription CLI agents (such as Grok CLI over ACP).
//!
//! Security & isolation:
//! - Binds strictly to `127.0.0.1:0` (ephemeral loopback port).
//! - Requires a per-run random 32-byte hex bearer token on every request
//!   (constant-time comparison; never logged or printed).
//! - Scopes every request to `/mcp/<owner>` (e.g. `main`, `buddy-1`, `buddy-2`, ...)
//!   so 4+ parallel Web-linked sidekicks operate in completely isolated Chrome targets.

use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::OnceCell;

const MAX_HTTP_HEADER_BYTES: usize = 16 * 1024;
const MAX_HTTP_BODY_BYTES: usize = 2 * 1024 * 1024;
const MCP_SERVER_NAME: &str = "sidekix_web";
const DEFAULT_MCP_PROTOCOL: &str = "2024-11-05";

#[derive(Clone)]
pub struct CdpMcpEndpoint {
    pub port: u16,
    token: Arc<String>,
}

impl CdpMcpEndpoint {
    pub fn mcp_url_for(&self, owner: &str) -> String {
        format!("http://127.0.0.1:{}/mcp/{}", self.port, owner)
    }

    pub fn bearer_header_value(&self) -> String {
        format!("Bearer {}", self.token)
    }

    /// Build the ACP `session/new` `mcpServers` entry for a given sidekick owner.
    pub fn acp_server_entry(&self, owner: &str) -> Value {
        json!({
            "type": "http",
            "name": MCP_SERVER_NAME,
            "url": self.mcp_url_for(owner),
            "headers": [
                {
                    "name": "Authorization",
                    "value": self.bearer_header_value()
                }
            ]
        })
    }
}

static ENDPOINT: OnceCell<CdpMcpEndpoint> = OnceCell::const_new();

fn generate_random_token() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| format!("Failed to generate MCP token: {e}"))?;
    let mut hex = String::with_capacity(64);
    for b in bytes {
        hex.push_str(&format!("{b:02x}"));
    }
    Ok(hex)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn is_valid_owner_segment(owner: &str) -> bool {
    !owner.is_empty()
        && owner.len() <= 64
        && owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub fn extract_owner_from_path(raw_path: &str) -> Option<String> {
    let path_only = raw_path.split('?').next().unwrap_or(raw_path);
    let rest = path_only.strip_prefix("/mcp/")?;
    let trimmed = rest.trim_end_matches('/');
    if is_valid_owner_segment(trimmed) {
        Some(trimmed.to_string())
    } else {
        None
    }
}

pub fn mcp_tool_definitions() -> Value {
    json!([
        {
            "name": "web_look",
            "description": "Capture a JPEG screenshot and viewport CSS dimensions of this sidekick's Web-linked Sidekix Chrome tab without moving the user's mouse.",
            "inputSchema": crate::cdp::web_look_parameters()
        },
        {
            "name": "web_click",
            "description": "Click at CSS coordinates (x, y) inside this sidekick's Web-linked Chrome tab over CDP without moving the user's mouse.",
            "inputSchema": crate::cdp::web_click_parameters()
        },
        {
            "name": "web_drag",
            "description": "Drag from CSS coordinates (x1, y1) to (x2, y2) inside this sidekick's Web-linked Chrome tab over CDP without moving the user's mouse.",
            "inputSchema": crate::cdp::web_drag_parameters()
        },
        {
            "name": "web_key_hold",
            "description": "Press and hold one or more keys for duration_ms inside this sidekick's Web-linked Chrome tab over CDP.",
            "inputSchema": crate::cdp::web_key_hold_parameters()
        },
        {
            "name": "web_type",
            "description": "Insert text (and optionally press Enter) into the focused input inside this sidekick's Web-linked Chrome tab over CDP.",
            "inputSchema": crate::cdp::web_type_parameters()
        },
        {
            "name": "web_eval",
            "description": "Evaluate a JavaScript expression in this sidekick's Web-linked Chrome tab over CDP and return the JSON/string result.",
            "inputSchema": crate::cdp::web_eval_parameters()
        }
    ])
}

/// Start (or return the already-running) localhost-only Streamable HTTP MCP bridge.
pub async fn ensure_started() -> Result<CdpMcpEndpoint, String> {
    let ep = ENDPOINT
        .get_or_try_init(|| async { start_server_instance().await })
        .await?;
    Ok(ep.clone())
}

async fn start_server_instance() -> Result<CdpMcpEndpoint, String> {
    let token = Arc::new(generate_random_token()?);
    let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .map_err(|e| format!("Failed to bind sidekix_web MCP bridge on 127.0.0.1: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("Failed to read sidekix_web MCP local_addr: {e}"))?
        .port();

    let token_for_loop = Arc::clone(&token);
    tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok((stream, _peer)) => {
                    let tok = Arc::clone(&token_for_loop);
                    tokio::spawn(async move {
                        let _ = handle_connection(stream, &tok).await;
                    });
                }
                Err(_) => break,
            }
        }
    });

    Ok(CdpMcpEndpoint { port, token })
}

struct ParsedHttpRequest {
    method: String,
    path: String,
    auth_header: Option<String>,
    body: Vec<u8>,
}

async fn read_http_request(stream: &mut TcpStream) -> Result<ParsedHttpRequest, &'static str> {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let header_end;
    loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if buf.len() > MAX_HTTP_HEADER_BYTES {
            return Err("headers too large");
        }
        let n = stream.read(&mut tmp).await.map_err(|_| "read error")?;
        if n == 0 {
            return Err("eof");
        }
        buf.extend_from_slice(&tmp[..n]);
    }

    let head_str = std::str::from_utf8(&buf[..header_end]).map_err(|_| "bad utf8")?;
    let mut lines = head_str.split("\r\n");
    let req_line = lines.next().ok_or("missing request line")?;
    let mut parts = req_line.split_whitespace();
    let method = parts.next().ok_or("missing method")?.to_string();
    let path = parts.next().ok_or("missing path")?.to_string();

    let mut content_length: usize = 0;
    let mut chunked = false;
    let mut auth_header: Option<String> = None;

    for line in lines {
        if line.is_empty() {
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            if key == "content-length" {
                content_length = val.parse::<usize>().map_err(|_| "bad content-length")?;
                if content_length > MAX_HTTP_BODY_BYTES {
                    return Err("body too large");
                }
            } else if key == "transfer-encoding" && val.to_ascii_lowercase().contains("chunked") {
                chunked = true;
            } else if key == "authorization" {
                auth_header = Some(val.to_string());
            }
        }
    }

    let mut body = buf[header_end..].to_vec();
    if chunked {
        while !body.windows(5).any(|w| w == b"0\r\n\r\n") {
            if body.len() > MAX_HTTP_BODY_BYTES {
                return Err("chunked body too large");
            }
            let n = stream.read(&mut tmp).await.map_err(|_| "read error")?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&tmp[..n]);
        }
        body = decode_chunked(&body)?;
    } else {
        while body.len() < content_length {
            let n = stream.read(&mut tmp).await.map_err(|_| "read error")?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&tmp[..n]);
            if body.len() > MAX_HTTP_BODY_BYTES {
                return Err("body too large");
            }
        }
        body.truncate(content_length);
    }

    Ok(ParsedHttpRequest {
        method,
        path,
        auth_header,
        body,
    })
}

fn decode_chunked(raw: &[u8]) -> Result<Vec<u8>, &'static str> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        let Some(rel_end) = raw[i..].windows(2).position(|w| w == b"\r\n") else {
            break;
        };
        let size_str = std::str::from_utf8(&raw[i..i + rel_end])
            .map_err(|_| "bad chunk size")?
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let size = usize::from_str_radix(size_str, 16).map_err(|_| "bad chunk hex")?;
        i += rel_end + 2;
        if size == 0 {
            break;
        }
        if i + size > raw.len() {
            return Err("truncated chunk");
        }
        out.extend_from_slice(&raw[i..i + size]);
        i += size;
        if raw[i..].starts_with(b"\r\n") {
            i += 2;
        }
    }
    Ok(out)
}

async fn write_http_response(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    extra_headers: &[(&str, &str)],
    body: &[u8],
) -> Result<(), std::io::Error> {
    let mut head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    if !body.is_empty() {
        head.push_str("Content-Type: application/json\r\n");
    }
    for (k, v) in extra_headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await?;
    if !body.is_empty() {
        stream.write_all(body).await?;
    }
    stream.flush().await
}

async fn handle_connection(mut stream: TcpStream, expected_token: &str) -> Result<(), std::io::Error> {
    let req = match read_http_request(&mut stream).await {
        Ok(r) => r,
        Err(_) => {
            return write_http_response(&mut stream, 400, "Bad Request", &[], b"{\"error\":\"bad request\"}")
                .await;
        }
    };

    let expected_auth = format!("Bearer {expected_token}");
    let authed = req
        .auth_header
        .as_deref()
        .map(|h| constant_time_eq(h.as_bytes(), expected_auth.as_bytes()))
        .unwrap_or(false);
    if !authed {
        return write_http_response(
            &mut stream,
            401,
            "Unauthorized",
            &[],
            b"{\"error\":\"unauthorized\"}",
        )
        .await;
    }

    let Some(owner) = extract_owner_from_path(&req.path) else {
        return write_http_response(
            &mut stream,
            404,
            "Not Found",
            &[],
            b"{\"error\":\"invalid mcp owner path\"}",
        )
        .await;
    };

    match req.method.as_str() {
        "GET" => {
            return write_http_response(&mut stream, 405, "Method Not Allowed", &[], b"").await;
        }
        "DELETE" => {
            return write_http_response(&mut stream, 200, "OK", &[], b"{}").await;
        }
        "POST" => {}
        _ => {
            return write_http_response(&mut stream, 405, "Method Not Allowed", &[], b"").await;
        }
    }

    let rpc: Value = match serde_json::from_slice(&req.body) {
        Ok(v) => v,
        Err(_) => {
            let err = json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32700, "message": "Parse error" }
            });
            let bytes = serde_json::to_vec(&err).unwrap_or_default();
            return write_http_response(&mut stream, 200, "OK", &[], &bytes).await;
        }
    };

    let Some(resp) = handle_jsonrpc(&owner, &rpc).await else {
        return write_http_response(&mut stream, 202, "Accepted", &[], b"").await;
    };

    let session_hdr = format!("sidekix-{owner}");
    let bytes = serde_json::to_vec(&resp).unwrap_or_default();
    write_http_response(
        &mut stream,
        200,
        "OK",
        &[("Mcp-Session-Id", session_hdr.as_str())],
        &bytes,
    )
    .await
}

/// Core JSON-RPC 2.0 MCP handler scoped strictly to `owner`.
/// Returns `None` for JSON-RPC notifications (no `id` field).
pub async fn handle_jsonrpc(owner: &str, req: &Value) -> Option<Value> {
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let id = req.get("id").cloned();

    // JSON-RPC notifications have no id and expect HTTP 202 Accepted with no body.
    let Some(id) = id else {
        return None;
    };

    match method {
        "initialize" => {
            let proto = req
                .pointer("/params/protocolVersion")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(DEFAULT_MCP_PROTOCOL);
            Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": proto,
                    "capabilities": {
                        "tools": {}
                    },
                    "serverInfo": {
                        "name": MCP_SERVER_NAME,
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }
            }))
        }
        "ping" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {}
        })),
        "tools/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "tools": mcp_tool_definitions()
            }
        })),
        "tools/call" => {
            let tool_name = req
                .pointer("/params/name")
                .and_then(Value::as_str)
                .unwrap_or("");
            let args = req
                .pointer("/params/arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let result = dispatch_tool_for_owner(owner, tool_name, &args).await;
            Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": result
            }))
        }
        _ => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": -32601,
                "message": format!("Method not found: {method}")
            }
        })),
    }
}

async fn dispatch_tool_for_owner(owner: &str, name: &str, args: &Value) -> Value {
    match name {
        "web_look" => match crate::cdp::web_look_for_owner(owner, args).await {
            Ok((text, jpeg_b64)) => json!({
                "content": [
                    { "type": "text", "text": text },
                    { "type": "image", "data": jpeg_b64, "mimeType": "image/jpeg" }
                ]
            }),
            Err(err) => json!({
                "content": [{ "type": "text", "text": err }],
                "isError": true
            }),
        },
        "web_click" => text_tool_result(crate::cdp::web_click_for_owner(owner, args).await),
        "web_drag" => text_tool_result(crate::cdp::web_drag_for_owner(owner, args).await),
        "web_key_hold" => text_tool_result(crate::cdp::web_key_hold_for_owner(owner, args).await),
        "web_type" => text_tool_result(crate::cdp::web_type_for_owner(owner, args).await),
        "web_eval" => text_tool_result(crate::cdp::web_eval_for_owner(owner, args).await),
        _ => json!({
            "content": [{ "type": "text", "text": format!("Unknown sidekix_web tool: {name}") }],
            "isError": true
        }),
    }
}

fn text_tool_result(res: Result<String, String>) -> Value {
    match res {
        Ok(text) => json!({
            "content": [{ "type": "text", "text": text }]
        }),
        Err(err) => json!({
            "content": [{ "type": "text", "text": err }],
            "isError": true
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn send_raw_http(port: u16, raw: &str) -> (u16, String) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.expect("connect");
        s.write_all(raw.as_bytes()).await.expect("write");
        let mut out = Vec::new();
        s.read_to_end(&mut out).await.expect("read");
        let text = String::from_utf8_lossy(&out).to_string();
        let status = text
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|c| c.parse::<u16>().ok())
            .unwrap_or(0);
        let body = text
            .split_once("\r\n\r\n")
            .map(|(_, b)| b.to_string())
            .unwrap_or_default();
        (status, body)
    }

    #[tokio::test]
    async fn mcp_bridge_auth_initialize_tools_list_and_four_owner_isolation() {
        let ep = start_server_instance().await.expect("start server");

        // 1. Missing or wrong bearer token is rejected with 401.
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}"#;
        let unauth_req = format!(
            "POST /mcp/buddy-1 HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        let (st, _) = send_raw_http(ep.port, &unauth_req).await;
        assert_eq!(st, 401);

        let wrong_req = format!(
            "POST /mcp/buddy-1 HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer deadbeef\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        let (st, _) = send_raw_http(ep.port, &wrong_req).await;
        assert_eq!(st, 401);

        // 2. Invalid owner path (traversal / bad chars) is rejected with 404.
        let bad_path = format!(
            "POST /mcp/../etc HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: {}\r\nContent-Length: {}\r\n\r\n{}",
            ep.bearer_header_value(),
            body.len(),
            body
        );
        let (st, _) = send_raw_http(ep.port, &bad_path).await;
        assert_eq!(st, 404);

        // 3. Valid initialize + tools/list over loopback HTTP.
        let init_body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}"#;
        let init_req = format!(
            "POST /mcp/buddy-1 HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: {}\r\nContent-Length: {}\r\n\r\n{}",
            ep.bearer_header_value(),
            init_body.len(),
            init_body
        );
        let (st, resp_body) = send_raw_http(ep.port, &init_req).await;
        assert_eq!(st, 200);
        let init_val: Value = serde_json::from_str(&resp_body).expect("json");
        assert_eq!(init_val.pointer("/result/serverInfo/name").and_then(Value::as_str), Some("sidekix_web"));

        let list_req = format!(
            "POST /mcp/buddy-1 HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: {}\r\nContent-Length: {}\r\n\r\n{}",
            ep.bearer_header_value(),
            body.len(),
            body
        );
        let (st, resp_body) = send_raw_http(ep.port, &list_req).await;
        assert_eq!(st, 200);
        let list_val: Value = serde_json::from_str(&resp_body).expect("json");
        let names: Vec<&str> = list_val
            .pointer("/result/tools")
            .and_then(Value::as_array)
            .expect("tools array")
            .iter()
            .filter_map(|t| t.get("name").and_then(Value::as_str))
            .collect();
        assert_eq!(
            names,
            vec!["web_look", "web_click", "web_drag", "web_key_hold", "web_type", "web_eval"]
        );

        // 4. 4-owner concurrent isolation: each /mcp/<owner> dispatches strictly under its own owner name.
        let owners = ["buddy-iso-1", "buddy-iso-2", "buddy-iso-3", "buddy-iso-4"];
        let mut futs = Vec::new();
        for o in owners {
            let port = ep.port;
            let auth = ep.bearer_header_value();
            futs.push(async move {
                let call = r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"web_look","arguments":{}}}"#;
                let req = format!(
                    "POST /mcp/{o} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: {auth}\r\nContent-Length: {}\r\n\r\n{call}",
                    call.len()
                );
                let (st, rb) = send_raw_http(port, &req).await;
                (o, st, rb)
            });
        }
        let results = futures_util::future::join_all(futs).await;
        for (o, st, rb) in results {
            assert_eq!(st, 200);
            let v: Value = serde_json::from_str(&rb).expect("json");
            assert_eq!(v.pointer("/result/isError").and_then(Value::as_bool), Some(true));
            let msg = v
                .pointer("/result/content/0/text")
                .and_then(Value::as_str)
                .unwrap_or("");
            assert!(
                msg.contains(o),
                "expected owner-scoped message containing '{o}', got: {msg}"
            );
        }
    }
}
