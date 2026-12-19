//! `patina mcp`: a stdio MCP server that forwards to a running engine.
//!
//! Stdio MCP clients (Claude Desktop, and any client configured with a command) start their
//! own server process; the session must still be the engine's, shared with the GUI and other
//! clients. So this process only relays: each JSON-RPC line from stdin is POSTed to the
//! engine's `/mcp`, and each answer is written to stdout as one line.

use std::{
    io::{self, BufRead, Read, Write},
    net::{SocketAddr, TcpStream, ToSocketAddrs},
    time::Duration,
};

use serde_json::{Value, json};

/// A minimal HTTP/1.1 response.
#[derive(Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// One request to a local server (`addr` = host:port), connection closed afterwards.
pub fn http_request(addr: &str, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> io::Result<HttpResponse> {
    let sock: SocketAddr = addr.to_socket_addrs()?.next().ok_or_else(|| io::Error::other(format!("cannot resolve {addr}")))?;
    let mut stream = TcpStream::connect_timeout(&sock, Duration::from_secs(2))?;
    stream.set_read_timeout(Some(Duration::from_secs(300)))?;
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw)?;
    parse_response(&raw)
}

fn parse_response(raw: &[u8]) -> io::Result<HttpResponse> {
    let bad = |m: &str| io::Error::new(io::ErrorKind::InvalidData, m.to_string());
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| bad("no end of HTTP headers"))?;
    let head = std::str::from_utf8(&raw[..split]).map_err(|_| bad("headers are not UTF-8"))?;
    let mut lines = head.split("\r\n");
    let status = lines.next().and_then(|l| l.split_whitespace().nth(1)).and_then(|s| s.parse().ok()).ok_or_else(|| bad("bad status line"))?;
    let headers: Vec<(String, String)> = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect();
    let mut body = raw[split + 4..].to_vec();
    let chunked = headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("Transfer-Encoding") && v.eq_ignore_ascii_case("chunked"));
    if chunked {
        body = dechunk(&body).ok_or_else(|| bad("bad chunked body"))?;
    } else if let Some(n) = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("Content-Length")).and_then(|(_, v)| v.parse::<usize>().ok()) {
        body.truncate(n);
    }
    Ok(HttpResponse { status, headers, body })
}

fn dechunk(mut data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let eol = data.windows(2).position(|w| w == b"\r\n")?;
        let size_text = std::str::from_utf8(&data[..eol]).ok()?;
        let size = usize::from_str_radix(size_text.split(';').next()?.trim(), 16).ok()?;
        data = &data[eol + 2..];
        if size == 0 {
            return Some(out);
        }
        out.extend_from_slice(data.get(..size)?);
        data = data.get(size + 2..)?;
    }
}

/// Is an engine answering at `addr`?
pub fn engine_alive(addr: &str) -> bool {
    http_request(addr, "GET", "/health", &[], b"")
        .ok()
        .filter(|r| r.status == 200)
        .and_then(|r| serde_json::from_slice::<Value>(&r.body).ok())
        .is_some_and(|v| v.get("name").and_then(Value::as_str) == Some("patina"))
}

fn rpc_error(msg: &Value, code: i64, text: &str) -> Option<Value> {
    // Only requests (with an id) get an answer.
    let id = msg.get("id")?;
    msg.get("method")?;
    Some(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": text } }))
}

/// POST one JSON-RPC message to the engine's `/mcp`, in `session` if there is one.
fn post(addr: &str, session: Option<&str>, body: &[u8]) -> io::Result<HttpResponse> {
    let mut headers = vec![("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")];
    if let Some(s) = session {
        headers.push(("Mcp-Session-Id", s));
    }
    http_request(addr, "POST", "/mcp", &headers, body)
}

/// Open a new MCP session on the engine with the client's own `initialize` (its answer is the
/// client's already), and tell it the client is initialized.
fn reinitialize(addr: &str, init: &[u8]) -> Option<String> {
    let r = post(addr, None, init).ok().filter(|r| r.status == 200)?;
    let session = r.header("Mcp-Session-Id")?.to_string();
    post(addr, Some(&session), br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).ok()?;
    Some(session)
}

/// Relay stdin to the engine at `addr` until stdin closes, then close the MCP session.
///
/// When the engine restarts (it no longer knows the session: a new build, the GUI closed and
/// opened again), the relay opens a new session with the client's own `initialize`, sends the
/// request again, and tells the client its tools may have changed
/// (`notifications/tools/list_changed`): the client goes on without being restarted. With
/// `start`, an engine that cannot be reached is started (`start` says whether one now runs)
/// and the request goes to it the same way.
pub fn run(addr: &str, mut start: Option<&mut dyn FnMut() -> bool>, input: impl BufRead, mut output: impl Write) -> io::Result<()> {
    let mut session: Option<String> = None;
    let mut init: Option<String> = None;
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                let err = json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": format!("parse error: {e}") } });
                writeln!(output, "{err}")?;
                output.flush()?;
                continue;
            }
        };
        let initialize = msg.get("method").and_then(Value::as_str) == Some("initialize");
        if initialize {
            init = Some(line.clone());
        }
        let mut answer = post(addr, session.as_deref(), line.as_bytes());
        // No engine there: start one, if this relay may.
        if answer.is_err()
            && let Some(start) = start.as_deref_mut()
            && start()
        {
            session = None;
            answer = post(addr, None, line.as_bytes());
        }
        // An engine that does not know the session (restarted, or just started): a new
        // session, opened with the client's own initialize.
        let lost = match &answer {
            Ok(r) => r.status == 404 || (session.is_none() && !initialize && r.status == 400),
            Err(_) => false,
        };
        if lost && let Some(i) = &init {
            session = reinitialize(addr, i.as_bytes());
            if session.is_some() {
                writeln!(output, "{}", json!({ "jsonrpc": "2.0", "method": "notifications/tools/list_changed" }))?;
                output.flush()?;
                answer = post(addr, session.as_deref(), line.as_bytes());
            }
        }
        let reply = match answer {
            Ok(r) => {
                if let Some(id) = r.header("Mcp-Session-Id") {
                    session = Some(id.to_string());
                }
                match r.status {
                    200 => serde_json::from_slice::<Value>(&r.body).ok().or_else(|| rpc_error(&msg, -32603, "the engine sent an unreadable answer")),
                    202 => None,
                    404 => {
                        session = None;
                        rpc_error(&msg, -32000, "the Patina engine restarted and the session could not be opened again; reconnect this MCP server")
                    }
                    s => rpc_error(&msg, -32603, &format!("engine answered HTTP {s}: {}", String::from_utf8_lossy(&r.body))),
                }
            }
            Err(e) => rpc_error(&msg, -32000, &format!("cannot reach the Patina engine at {addr} ({e}); start it with `patina engine`")),
        };
        if let Some(r) = reply {
            writeln!(output, "{r}")?;
            output.flush()?;
        }
    }
    if let Some(s) = session {
        let _ = http_request(addr, "DELETE", "/mcp", &[("Mcp-Session-Id", s.as_str())], b"");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_and_chunked_responses() {
        let r = parse_response(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nX-A: b\r\n\r\nhiEXTRA").unwrap();
        assert_eq!((r.status, r.body.as_slice(), r.header("x-a")), (200, &b"hi"[..], Some("b")));
        let r = parse_response(b"HTTP/1.1 202 Accepted\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2;x=y\r\nde\r\n0\r\n\r\n").unwrap();
        assert_eq!((r.status, r.body.as_slice()), (202, &b"abcde"[..]));
        assert!(parse_response(b"garbage").is_err());
    }
}
