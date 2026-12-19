//! The engine's HTTP server, on 127.0.0.1 only.
//!
//! - `POST /mcp`, `DELETE /mcp`: MCP over Streamable HTTP (JSON responses; no server-initiated
//!   stream, so `GET /mcp` is 405). Connections are identified by `Mcp-Session-Id`.
//! - `GET /events?since=N`: the session's events as Server-Sent Events, past ones first, then
//!   live (`Last-Event-ID` resumes), for scripts and other tools that follow a session.
//! - `GET /health`: is an engine here.
//!
//! Requests whose `Origin` or `Host` is not local are refused (DNS-rebinding protection).

use std::{
    io::{Read, Write},
    net::SocketAddr,
    sync::{Arc, mpsc::RecvTimeoutError},
    thread,
    time::Duration,
};

use serde_json::{Value, json};
use tiny_http::{Header, Method, Request, Response, Server};

use crate::{Engine, mcp};

const MAX_BODY: usize = 4 * 1024 * 1024;
const SESSION_HEADER: &str = "Mcp-Session-Id";

pub struct HttpServer {
    server: Arc<Server>,
    pub addr: SocketAddr,
}

impl HttpServer {
    /// Bind to 127.0.0.1:`port` (0 = any free port).
    pub fn bind(port: u16) -> Result<Self, String> {
        let server = Server::http(("127.0.0.1", port)).map_err(|e| format!("cannot listen on 127.0.0.1:{port}: {e}"))?;
        let addr = server.server_addr().to_ip().ok_or("not an IP listener")?;
        Ok(Self { server: Arc::new(server), addr })
    }

    pub fn mcp_url(&self) -> String {
        format!("http://{}/mcp", self.addr)
    }

    /// Serve until [`HttpServer::stop`]. Each request gets its own thread (event streams are
    /// long-lived).
    pub fn run(&self, engine: Arc<Engine>) {
        for request in self.server.incoming_requests() {
            let engine = engine.clone();
            thread::spawn(move || handle(&engine, request));
        }
    }

    /// Serve on a background thread.
    pub fn spawn(self, engine: Arc<Engine>) -> Running {
        let server = self.server.clone();
        let addr = self.addr;
        let thread = thread::spawn(move || self.run(engine));
        Running { server, addr, thread: Some(thread) }
    }
}

/// A server running on a background thread; stops when dropped.
pub struct Running {
    server: Arc<Server>,
    pub addr: SocketAddr,
    thread: Option<thread::JoinHandle<()>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.server.unblock();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("valid header")
}

fn get_header<'a>(req: &'a Request, name: &str) -> Option<&'a str> {
    req.headers().iter().find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name)).map(|h| h.value.as_str())
}

fn json_response(status: u16, body: &Value) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_string(body.to_string()).with_status_code(status).with_header(header("Content-Type", "application/json"))
}

fn text(status: u16, msg: &str) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_string(msg.to_string()).with_status_code(status).with_header(header("Content-Type", "text/plain; charset=utf-8"))
}

/// `localhost`, `127.0.0.1` or `[::1]`, with or without a port.
fn is_local_host(host: &str) -> bool {
    let h = host.trim();
    let name = if let Some(rest) = h.strip_prefix('[') {
        rest.split(']').next().map(|n| format!("[{n}]")).unwrap_or_default()
    } else {
        h.split(':').next().unwrap_or("").to_string()
    };
    matches!(name.to_ascii_lowercase().as_str(), "localhost" | "127.0.0.1" | "[::1]")
}

fn origin_ok(req: &Request) -> bool {
    let host_ok = get_header(req, "Host").is_none_or(is_local_host);
    let origin_ok = match get_header(req, "Origin") {
        None => true,
        Some(o) => {
            let rest = o.strip_prefix("http://").or_else(|| o.strip_prefix("https://"));
            rest.is_some_and(|r| is_local_host(r.split('/').next().unwrap_or("")))
        }
    };
    host_ok && origin_ok
}

fn handle(engine: &Arc<Engine>, mut req: Request) {
    if !origin_ok(&req) {
        let _ = req.respond(text(403, "Patina only accepts requests from this computer"));
        return;
    }
    let url = req.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let method = req.method().clone();
    let reply = match (method, path) {
        (Method::Post, "/mcp") => post_mcp(engine, &mut req),
        (Method::Delete, "/mcp") => delete_mcp(engine, &req),
        (Method::Get, "/mcp") => text(405, "this server does not open server-initiated streams"),
        (Method::Get, "/events") => {
            stream_events(engine, req, query);
            return;
        }
        (Method::Get, "/health") => json_response(200, &json!({ "ok": true, "name": "patina", "version": env!("CARGO_PKG_VERSION") })),
        _ => text(404, "not found"),
    };
    let _ = req.respond(reply);
}

type Reply = Response<std::io::Cursor<Vec<u8>>>;

fn read_body(req: &mut Request) -> Result<Vec<u8>, Reply> {
    let mut body = Vec::new();
    if req.as_reader().take(MAX_BODY as u64 + 1).read_to_end(&mut body).is_err() {
        return Err(text(400, "could not read the request body"));
    }
    if body.len() > MAX_BODY {
        return Err(text(413, "request too large"));
    }
    Ok(body)
}

fn post_mcp(engine: &Engine, req: &mut Request) -> Reply {
    let body = match read_body(req) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let msg: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => {
            return json_response(400, &json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": format!("parse error: {e}") } }));
        }
    };

    let session_id = get_header(req, SESSION_HEADER).map(str::to_string);
    let (key, mut conn, created) = match session_id {
        Some(id) => match engine.connections().get(&id).cloned() {
            Some(c) => (id, c, false),
            None => return text(404, "unknown MCP session; initialize again"),
        },
        None if mcp::is_initialize(&msg) => (new_session_id(), mcp::Connection::default(), true),
        None => return text(400, "missing Mcp-Session-Id header; initialize first"),
    };

    let reply = mcp::handle(engine, &mut conn, &msg);
    if created && conn.client.is_none() {
        // initialize failed: do not keep a session.
        return match reply {
            Some(r) => json_response(200, &r),
            None => Response::from_string(String::new()).with_status_code(202),
        };
    }
    engine.connections().insert(key.clone(), conn);
    let response = match reply {
        Some(r) => json_response(200, &r),
        None => Response::from_string(String::new()).with_status_code(202),
    };
    if created { response.with_header(header(SESSION_HEADER, &key)) } else { response }
}

fn delete_mcp(engine: &Engine, req: &Request) -> Response<std::io::Cursor<Vec<u8>>> {
    let Some(id) = get_header(req, SESSION_HEADER) else {
        return text(400, "missing Mcp-Session-Id header");
    };
    let removed = engine.connections().remove(id);
    match removed {
        Some(conn) => {
            mcp::close(engine, &conn);
            text(200, "closed")
        }
        None => text(404, "unknown MCP session"),
    }
}

fn new_session_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let n = N.fetch_add(1, Ordering::Relaxed);
    // Not a secret (the server only listens locally); unique per engine run.
    format!("{:016x}{:08x}{:x}", nanos as u64, std::process::id(), n)
}

fn query_param<'a>(query: &'a str, name: &str) -> Option<&'a str> {
    query.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        (k == name).then_some(v)
    })
}

/// Undo %-encoding (labels only; invalid sequences are kept as they are).
fn stream_events(engine: &Engine, req: Request, query: &str) {
    // A reconnecting EventSource says where it stopped; that wins over the URL.
    let since: u64 = get_header(&req, "Last-Event-ID").or_else(|| query_param(query, "since")).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
    // Under one lock: the backlog and the live stream meet without a gap.
    let (backlog, rx) = {
        let mut s = engine.session();
        (s.events_since(since).to_vec(), s.subscribe())
    };
    serve_stream(req, &backlog, &rx);
}

fn serve_stream(req: Request, backlog: &[patina_session::Event], rx: &std::sync::mpsc::Receiver<patina_session::Event>) {
    let mut w = req.into_writer();
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\n\
                Connection: close\r\n\r\n";
    let send = |w: &mut Box<dyn Write + Send>, e: &patina_session::Event| -> bool {
        let data = serde_json::to_string(e).unwrap_or_default();
        write!(w, "id: {}\nevent: patina\ndata: {data}\n\n", e.seq).and_then(|()| w.flush()).is_ok()
    };
    if w.write_all(head.as_bytes()).and_then(|()| w.flush()).is_err() {
        return;
    }
    for e in backlog {
        if !send(&mut w, e) {
            return;
        }
    }
    loop {
        // A closed reader is only noticed when a write fails: write now and then so its
        // thread ends.
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(e) => {
                if !send(&mut w, &e) {
                    return;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if w.write_all(b": keep-alive\n\n").and_then(|()| w.flush()).is_err() {
                    return;
                }
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_local_host;

    #[test]
    fn local_hosts() {
        for h in ["localhost", "127.0.0.1:7878", "LOCALHOST:1", "[::1]:7878", "[::1]"] {
            assert!(is_local_host(h), "{h}");
        }
        for h in ["evil.com", "127.0.0.1.evil.com", "localhost.evil.com:80", "[::2]", ""] {
            assert!(!is_local_host(h), "{h}");
        }
    }
}
