//! J1850 VPW over a TCP socket: the `vpw:` interface, the J1850 counterpart of `tcp:`. A wire
//! without hardware: a simulator's J1850 bus reached as an adapter would reach a vehicle's.
//!
//! - `vpw:HOST:PORT` **connects**: Patina's side. Opens listen-only unless `mode=normal`.
//! - `vpw:HOST:PORT?serve` **listens** and plays the bus's other end for the client that
//!   connects (one at a time; a new client replaces the old): the simulator's side.
//!
//! The protocol is lines ending in `\r`, in the manner of SLCAN: `V` asks the server who it is
//! (`Vpatina-vpw`), `O` opens the channel to transmit and receive, `L` to receive only, `C`
//! closes it; `J` followed by hex is one whole J1850 frame — header and data, no CRC (the
//! bus's CRC is the adapter's business) — in either direction. A bad or refused command is
//! answered with BEL (0x07). Frames pass only while the client has the channel open; frames
//! sent with nobody listening are lost, as on a bus with no other node.

use std::{
    io::{self, Read, Write},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::{ChannelInfo, ChannelUri, J1850Channel, J1850Config, Network, Result, TransportError, tcp::ServerStatus};

/// What the server says it is.
const IDENT: &str = "Vpatina-vpw";
/// The longest J1850 frame (header, data; the standard's 12 bytes with CRC, generously).
const MAX_FRAME: usize = 16;

fn resolve(target: &str) -> Result<SocketAddr> {
    if target.is_empty() {
        return Err(TransportError::InvalidUri("vpw needs HOST:PORT, e.g. vpw:127.0.0.1:35000".into()));
    }
    target
        .to_socket_addrs()
        .map_err(|e| TransportError::InvalidUri(format!("vpw:{target}: {e}")))?
        .next()
        .ok_or_else(|| TransportError::InvalidUri(format!("vpw:{target}: no address")))
}

fn describe(c: &J1850Config) -> String {
    format!("VPW 10.4 kbit/s, {}", if c.listen_only { "listen-only" } else { "normal" })
}

/// `J686AF1010C` → the frame's bytes.
fn parse_frame(line: &str) -> Option<Vec<u8>> {
    let hex = line.strip_prefix('J')?;
    if hex.is_empty() || hex.len() % 2 != 0 || hex.len() / 2 > MAX_FRAME {
        return None;
    }
    (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()).collect()
}

fn encode_frame(frame: &[u8]) -> String {
    let mut s = String::with_capacity(2 + 2 * frame.len());
    s.push('J');
    for b in frame {
        s.push_str(&format!("{b:02X}"));
    }
    s.push('\r');
    s
}

/// Open `vpw:` from a URI: connect, or serve with `?serve`.
pub fn open(uri: &ChannelUri) -> Result<Box<dyn J1850Channel>> {
    if uri.param("serve").is_some() {
        Ok(Box::new(VpwServer::serve(&uri.target, uri.j1850_config()?)?))
    } else {
        Ok(Box::new(VpwClient::connect(&uri.target, uri.j1850_config()?)?))
    }
}

/// Patina's side: a connection to a served J1850 bus.
pub struct VpwClient {
    info: ChannelInfo,
    config: J1850Config,
    stream: TcpStream,
    line: Vec<u8>,
    open: bool,
}

impl VpwClient {
    /// Connect to `target` (HOST:PORT), check it serves J1850, and open the channel.
    pub fn connect(target: &str, config: J1850Config) -> Result<Self> {
        let addr = resolve(target)?;
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))?;
        stream.set_nodelay(true)?;
        let mut c = VpwClient {
            info: ChannelInfo {
                adapter: "J1850 VPW over TCP",
                port: format!("vpw:{target}"),
                network: Network::J1850Vpw,
                settings: describe(&config),
                firmware: None,
            },
            config,
            stream,
            line: Vec::new(),
            open: true,
        };
        let who = c.command("V")?;
        if !who.starts_with(IDENT) {
            return Err(TransportError::Protocol(format!("vpw:{target} is not a J1850 server (it says {who:?}); a CAN wire is tcp:")));
        }
        c.info.firmware = Some(who);
        c.command(if config.listen_only { "L" } else { "O" })?;
        Ok(c)
    }

    /// Send a command and wait for its answer line (frames arriving meanwhile are dropped: a
    /// command is only sent before the channel opens or as it closes).
    fn command(&mut self, cmd: &str) -> Result<String> {
        self.stream.write_all(format!("{cmd}\r").as_bytes())?;
        let end = Instant::now() + Duration::from_secs(2);
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(TransportError::Timeout(format!("no answer to {cmd}")));
            }
            match self.read_line(left)? {
                Some(l) if l.starts_with('J') => continue,
                Some(l) if l.starts_with('\x07') => return Err(TransportError::Protocol(format!("command {cmd} refused"))),
                Some(l) => return Ok(l),
                None => {}
            }
        }
    }

    /// The next line, waiting up to `timeout`.
    fn read_line(&mut self, timeout: Duration) -> Result<Option<String>> {
        let end = Instant::now() + timeout;
        let mut buf = [0u8; 256];
        loop {
            if let Some(i) = self.line.iter().position(|&b| b == b'\r' || b == 0x07) {
                let bell = self.line[i] == 0x07;
                let l: Vec<u8> = self.line.drain(..=i).collect();
                let text = String::from_utf8_lossy(&l[..l.len() - 1]).trim_start_matches('\n').to_string();
                return Ok(Some(if bell { "\x07".into() } else { text }));
            }
            let left = end.saturating_duration_since(Instant::now()).max(Duration::from_millis(1));
            self.stream.set_read_timeout(Some(left))?;
            match self.stream.read(&mut buf) {
                Ok(0) => return Err(TransportError::Io(io::Error::new(io::ErrorKind::ConnectionAborted, "the other end closed the connection"))),
                Ok(n) => self.line.extend_from_slice(&buf[..n]),
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                    if Instant::now() >= end {
                        return Ok(None);
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
}

impl J1850Channel for VpwClient {
    fn info(&self) -> &ChannelInfo {
        &self.info
    }

    fn config(&self) -> J1850Config {
        self.config
    }

    fn send(&mut self, message: &[u8]) -> Result<()> {
        if !self.open {
            return Err(TransportError::Closed);
        }
        if self.config.listen_only {
            return Err(TransportError::Unsupported("channel is listen-only; reopen with mode=normal to transmit".into()));
        }
        if message.is_empty() || message.len() > MAX_FRAME {
            return Err(TransportError::Protocol(format!("a J1850 frame of {} bytes", message.len())));
        }
        self.stream.write_all(encode_frame(message).as_bytes())?;
        Ok(())
    }

    fn recv(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>> {
        if !self.open {
            return Err(TransportError::Closed);
        }
        let end = Instant::now() + timeout;
        loop {
            match self.read_line(end.saturating_duration_since(Instant::now()))? {
                Some(l) => {
                    if let Some(f) = parse_frame(&l) {
                        return Ok(Some(f));
                    }
                }
                None => return Ok(None),
            }
            if Instant::now() >= end {
                return Ok(None);
            }
        }
    }

    fn close(&mut self) -> Result<()> {
        if self.open {
            self.open = false;
            let _ = self.stream.write_all(b"C\r");
            let _ = self.stream.shutdown(Shutdown::Both);
        }
        Ok(())
    }
}

impl Drop for VpwClient {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

struct Shared {
    stream: Option<TcpStream>,
    /// Some(true): the client opened listen-only; Some(false): to transmit too.
    open: Option<bool>,
    status: ServerStatus,
}

impl Shared {
    fn write(&mut self, line: &str) {
        if let Some(s) = self.stream.as_mut() {
            if s.write_all(line.as_bytes()).is_err() {
                self.stream = None;
            }
        }
    }

    fn handle(&mut self, line: &str, inbox: &Sender<Vec<u8>>) {
        let reply = match line.chars().next() {
            None => "\r",
            Some('V') => {
                self.write(&format!("{IDENT}\r"));
                return;
            }
            Some('O') => {
                self.open = Some(false);
                "\r"
            }
            Some('L') => {
                self.open = Some(true);
                "\r"
            }
            Some('C') => {
                self.open = None;
                "\r"
            }
            Some('J') if self.open == Some(false) => match parse_frame(line) {
                Some(f) => {
                    if inbox.send(f).is_ok() {
                        self.status.frames_in += 1;
                    }
                    return;
                }
                None => "\x07",
            },
            Some(_) => "\x07",
        };
        self.write(reply);
        self.status.client_open = self.open;
    }
}

/// The served side of `vpw:HOST:PORT?serve`: the bus's other end on a socket, seen by its
/// user as a J1850 channel.
pub struct VpwServer {
    info: ChannelInfo,
    config: J1850Config,
    shared: Arc<Mutex<Shared>>,
    inbox: Receiver<Vec<u8>>,
    stop: Arc<AtomicBool>,
    accept: Option<JoinHandle<()>>,
    local: SocketAddr,
    open: bool,
}

impl VpwServer {
    /// Listen on `target` (HOST:PORT; port 0 picks a free one, see [`VpwServer::local_addr`]).
    pub fn serve(target: &str, config: J1850Config) -> Result<Self> {
        let listener = TcpListener::bind(resolve(target)?)?;
        listener.set_nonblocking(true)?;
        let local = listener.local_addr()?;
        let shared = Arc::new(Mutex::new(Shared { stream: None, open: None, status: ServerStatus::default() }));
        let (tx, inbox) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let accept = {
            let (shared, stop) = (shared.clone(), stop.clone());
            thread::Builder::new().name("vpw-accept".into()).spawn(move || accept_loop(listener, shared, tx, stop))?
        };
        Ok(Self {
            info: ChannelInfo {
                adapter: "J1850 VPW server",
                port: format!("vpw:{local}"),
                network: Network::J1850Vpw,
                settings: describe(&config),
                firmware: Some(IDENT[1..].into()),
            },
            config,
            shared,
            inbox,
            stop,
            accept: Some(accept),
            local,
            open: true,
        })
    }

    /// The address it listens on.
    pub fn local_addr(&self) -> SocketAddr {
        self.local
    }

    pub fn status(&self) -> ServerStatus {
        self.shared.lock().map(|s| s.status.clone()).unwrap_or_default()
    }
}

fn accept_loop(listener: TcpListener, shared: Arc<Mutex<Shared>>, inbox: Sender<Vec<u8>>, stop: Arc<AtomicBool>) {
    let mut reader: Option<JoinHandle<()>> = None;
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, peer)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_nodelay(true);
                let Ok(read_half) = stream.try_clone() else { continue };
                {
                    let Ok(mut s) = shared.lock() else { return };
                    // A new client replaces the old, as when one scan tool is unplugged and
                    // another plugged in.
                    if let Some(old) = s.stream.take() {
                        let _ = old.shutdown(Shutdown::Both);
                    }
                    s.stream = Some(stream);
                    s.open = None;
                    s.status.client = Some(peer);
                    s.status.client_open = None;
                    s.status.connections += 1;
                }
                if let Some(h) = reader.take() {
                    let _ = h.join();
                }
                let (shared, inbox, stop) = (shared.clone(), inbox.clone(), stop.clone());
                reader = thread::Builder::new().name("vpw-client".into()).spawn(move || client_loop(read_half, peer, shared, inbox, stop)).ok();
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(20)),
            Err(_) => thread::sleep(Duration::from_millis(100)),
        }
    }
    if let Ok(mut s) = shared.lock() {
        if let Some(old) = s.stream.take() {
            let _ = old.shutdown(Shutdown::Both);
        }
    }
    if let Some(h) = reader {
        let _ = h.join();
    }
}

fn client_loop(mut stream: TcpStream, peer: SocketAddr, shared: Arc<Mutex<Shared>>, inbox: Sender<Vec<u8>>, stop: Arc<AtomicBool>) {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
    let mut line = Vec::new();
    let mut buf = [0u8; 512];
    while !stop.load(Ordering::Relaxed) {
        let n = match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => continue,
            Err(_) => break,
        };
        let Ok(mut s) = shared.lock() else { return };
        if s.status.client != Some(peer) {
            return; // replaced
        }
        for &b in &buf[..n] {
            match b {
                b'\r' => {
                    let l = String::from_utf8_lossy(&line).into_owned();
                    line.clear();
                    s.handle(&l, &inbox);
                }
                b'\n' => {}
                _ if line.len() < 64 => line.push(b),
                _ => {}
            }
        }
    }
    if let Ok(mut s) = shared.lock() {
        if s.status.client == Some(peer) {
            s.stream = None;
            s.open = None;
            s.status.client = None;
            s.status.client_open = None;
        }
    }
}

impl J1850Channel for VpwServer {
    fn info(&self) -> &ChannelInfo {
        &self.info
    }

    fn config(&self) -> J1850Config {
        self.config
    }

    fn send(&mut self, message: &[u8]) -> Result<()> {
        if !self.open {
            return Err(TransportError::Closed);
        }
        if self.config.listen_only {
            return Err(TransportError::Unsupported("channel is listen-only; reopen with mode=normal to transmit".into()));
        }
        let mut s = self.shared.lock().map_err(|_| TransportError::Closed)?;
        if s.open.is_some() && s.stream.is_some() {
            s.write(&encode_frame(message));
            s.status.frames_out += 1;
        } else {
            s.status.dropped += 1;
        }
        Ok(())
    }

    fn recv(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>> {
        if !self.open {
            return Err(TransportError::Closed);
        }
        match self.inbox.recv_timeout(timeout) {
            Ok(f) => Ok(Some(f)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err(TransportError::Closed),
        }
    }

    fn close(&mut self) -> Result<()> {
        if !self.open {
            return Ok(());
        }
        self.open = false;
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.accept.take() {
            let _ = h.join();
        }
        Ok(())
    }
}

impl Drop for VpwServer {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait_until(what: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(3);
        while !what() {
            assert!(Instant::now() < end, "timed out");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn normal() -> J1850Config {
        J1850Config { variant: crate::J1850Variant::Vpw, high_speed: false, listen_only: false }
    }

    #[test]
    fn frames_cross_the_wire_both_ways() {
        let mut server = VpwServer::serve("127.0.0.1:0", normal()).unwrap();
        let mut client = VpwClient::connect(&server.local_addr().to_string(), normal()).unwrap();
        assert_eq!(client.info().firmware.as_deref(), Some("Vpatina-vpw"));
        wait_until(|| server.status().client_open == Some(false));
        // Patina asks for the engine speed; the simulated PCM hears it.
        client.send(&[0x68, 0x6a, 0xf1, 0x01, 0x0c]).unwrap();
        assert_eq!(server.recv(Duration::from_secs(2)).unwrap().unwrap(), [0x68, 0x6a, 0xf1, 0x01, 0x0c]);
        // It answers; Patina hears it.
        server.send(&[0x48, 0x6b, 0x10, 0x41, 0x0c, 0x0c, 0x80]).unwrap();
        assert_eq!(client.recv(Duration::from_secs(2)).unwrap().unwrap(), [0x48, 0x6b, 0x10, 0x41, 0x0c, 0x0c, 0x80]);
        assert!(client.recv(Duration::from_millis(50)).unwrap().is_none());
    }

    #[test]
    fn listen_only_by_default_and_a_can_wire_is_refused() {
        let mut server = VpwServer::serve("127.0.0.1:0", normal()).unwrap();
        let uri = ChannelUri::parse(&format!("vpw:{}", server.local_addr())).unwrap();
        let mut client = open(&uri).unwrap();
        assert!(client.config().listen_only, "vpw: opens listen-only by default");
        assert!(client.send(&[0x68, 0x6a, 0xf1, 0x01, 0x00]).is_err());
        wait_until(|| server.status().client_open == Some(true));
        server.send(&[0x48, 0x6b, 0x10, 0x41, 0x00, 1, 2, 3, 4]).unwrap();
        assert_eq!(client.recv(Duration::from_secs(2)).unwrap().unwrap()[3], 0x41);
        // An SLCAN (CAN) server on the other end is not a J1850 one.
        let can = crate::tcp::SlcanServer::serve("127.0.0.1:0", crate::CanConfig::normal(500_000)).unwrap();
        let e = VpwClient::connect(&can.local_addr().to_string(), normal()).err().expect("refused");
        assert!(e.to_string().contains("not a J1850 server"), "{e}");
    }
}
