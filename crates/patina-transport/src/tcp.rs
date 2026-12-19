//! SLCAN over a TCP socket: the `tcp:` interface. A wire without hardware or drivers.
//!
//! - `tcp:HOST:PORT` **connects** and talks SLCAN to whatever serves there, exactly as the
//!   [`SlcanChannel`] driver talks to a CANable on a serial port (same commands, same
//!   listen-only default). This is Patina's side: to it, a simulator on the other end is an
//!   adapter on a vehicle's bus.
//! - `tcp:HOST:PORT?serve` **listens** and plays the adapter: it answers the SLCAN commands of
//!   the client that connects (one at a time; a new client replaces the old) and carries frames
//!   between that client and its own user. This is the simulator's side of the wire.
//!
//! The served side behaves like a CAN bus with one other node: frames pass only while the
//! client has the channel open at the same bit rate; a listen-only client receives but cannot
//! transmit. Frames sent with no client listening are lost, as on a bus nobody else is on.
//! Frames for a client that stops reading are lost too once its queue is full, as a CANable
//! drops what its host does not collect: the served side never waits on its client.

use std::{
    io::{self, Read, Write},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError, channel, sync_channel},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use patina_core::CanFrame;

use crate::{
    CanChannel, CanConfig, CanMode, ChannelInfo, ChannelUri, Network, Received, Result, TransportError,
    can::describe,
    serial::ByteStream,
    slcan::{self, SlcanChannel},
};

/// A connected TCP socket as a byte stream for the SLCAN driver.
pub struct TcpBytes {
    stream: TcpStream,
    timeout: Option<Duration>,
}

impl TcpBytes {
    pub fn connect(target: &str) -> Result<Self> {
        let addr = resolve(target)?;
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))?;
        stream.set_nodelay(true)?;
        Ok(Self { stream, timeout: None })
    }
}

impl ByteStream for TcpBytes {
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.stream.write_all(bytes)
    }

    fn read_some(&mut self, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
        let timeout = timeout.max(Duration::from_millis(1));
        if self.timeout != Some(timeout) {
            self.stream.set_read_timeout(Some(timeout))?;
            self.timeout = Some(timeout);
        }
        match self.stream.read(buf) {
            Ok(0) => Err(io::Error::new(io::ErrorKind::ConnectionAborted, "the other end closed the connection")),
            Ok(n) => Ok(n),
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => Ok(0),
            Err(e) => Err(e),
        }
    }
}

fn resolve(target: &str) -> Result<SocketAddr> {
    if target.is_empty() {
        return Err(TransportError::InvalidUri("tcp needs HOST:PORT, e.g. tcp:127.0.0.1:35000".into()));
    }
    target
        .to_socket_addrs()
        .map_err(|e| TransportError::InvalidUri(format!("tcp:{target}: {e}")))?
        .next()
        .ok_or_else(|| TransportError::InvalidUri(format!("tcp:{target}: no address")))
}

/// Open `tcp:` from a URI: connect, or serve with `?serve`.
pub fn open(uri: &ChannelUri) -> Result<Box<dyn CanChannel>> {
    if uri.param("serve").is_some() {
        Ok(Box::new(SlcanServer::serve(&uri.target, uri.can_config()?)?))
    } else {
        Ok(Box::new(connect(&uri.target, uri.can_config()?)?))
    }
}

/// Connect to an SLCAN adapter served at `target` (HOST:PORT).
pub fn connect(target: &str, config: CanConfig) -> Result<SlcanChannel<TcpBytes>> {
    SlcanChannel::open(TcpBytes::connect(target)?, &format!("tcp:{target}"), config)
}

/// What the client has done to the served adapter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerStatus {
    /// The connected client, if any.
    pub client: Option<SocketAddr>,
    /// The client opened the channel: Some(listen-only?).
    pub client_open: Option<bool>,
    /// The bit rate the client selected.
    pub client_bitrate: Option<u32>,
    /// Frames from the client delivered to us, and from us to the client.
    pub frames_in: u64,
    pub frames_out: u64,
    /// Frames lost: no client open, or the client at another bit rate.
    pub dropped: u64,
    /// Clients that have connected.
    pub connections: u64,
}

/// Lines queued for one client: its writer thread sends them, so nothing waits on a client
/// that does not read while holding the server's state.
const CLIENT_QUEUE_LINES: usize = 4096;

/// The way to one client's writer thread. Dropped (the client replaced or gone), it tells the
/// thread to stop even in the middle of a write.
#[derive(Debug)]
struct Writer {
    tx: SyncSender<Vec<u8>>,
    alive: Arc<AtomicBool>,
}

impl Writer {
    fn start(stream: &TcpStream) -> Option<Writer> {
        let out = stream.try_clone().ok()?;
        let (tx, rx) = sync_channel(CLIENT_QUEUE_LINES);
        let alive = Arc::new(AtomicBool::new(true));
        let a = alive.clone();
        thread::Builder::new().name("tcp-slcan-writer".into()).spawn(move || writer_loop(out, rx, a)).ok()?;
        Some(Writer { tx, alive })
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Relaxed);
    }
}

/// Send one client its queued lines, several at a time, until it goes away or is replaced.
fn writer_loop(mut stream: TcpStream, rx: Receiver<Vec<u8>>, alive: Arc<AtomicBool>) {
    // Short, so a write to a client that does not read checks now and then whether it is
    // still wanted.
    let _ = stream.set_write_timeout(Some(Duration::from_millis(100)));
    let mut buf = Vec::new();
    while let Ok(line) = rx.recv() {
        buf.clear();
        buf.extend_from_slice(&line);
        while buf.len() < 16 * 1024 {
            match rx.try_recv() {
                Ok(l) => buf.extend_from_slice(&l),
                Err(_) => break,
            }
        }
        let mut at = 0;
        while at < buf.len() {
            if !alive.load(Ordering::Relaxed) {
                return;
            }
            match stream.write(&buf[at..]) {
                Ok(0) => return,
                Ok(n) => at += n,
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => {}
                Err(_) => return,
            }
        }
    }
}

/// The adapter side of one client's session: a CANable 2.0.
#[derive(Debug)]
struct Session {
    stream: Option<TcpStream>,
    writer: Option<Writer>,
    device: slcan::Device,
    clock_ms: u16,
}

impl Default for Session {
    fn default() -> Session {
        Session { stream: None, writer: None, device: slcan::Device::new(slcan::Firmware::Canable2, "Vpatina-tcp"), clock_ms: 0 }
    }
}

struct Shared {
    bitrate: u32,
    session: Session,
    status: ServerStatus,
}

impl Shared {
    /// Frames pass between us and the client.
    fn linked(&self) -> bool {
        self.session.device.open.is_some() && self.session.device.bitrate == Some(self.bitrate)
    }

    /// Queue a line for the client. False when it is not queued: no client, its queue full
    /// (it is not reading), or its connection gone.
    fn write(&mut self, line: &str) -> bool {
        let Some(w) = &self.session.writer else { return false };
        match w.tx.try_send(line.as_bytes().to_vec()) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => false,
            Err(TrySendError::Disconnected(_)) => {
                self.session.writer = None;
                self.session.stream = None;
                false
            }
        }
    }

    /// Answer one command line from the client.
    fn handle(&mut self, line: &str, inbox: &Sender<CanFrame>) {
        let (reply, frame) = self.session.device.handle(line);
        if let Some(f) = frame {
            if self.linked() && inbox.send(f).is_ok() {
                self.status.frames_in += 1;
            } else {
                self.status.dropped += 1;
            }
        }
        self.write(&reply);
        self.status.client_open = self.session.device.open;
        self.status.client_bitrate = self.session.device.bitrate;
    }
}

/// The served side of `tcp:HOST:PORT?serve`: an SLCAN adapter on a socket, seen by its user
/// as a CAN channel.
pub struct SlcanServer {
    info: ChannelInfo,
    config: CanConfig,
    shared: Arc<Mutex<Shared>>,
    inbox: Receiver<CanFrame>,
    stop: Arc<AtomicBool>,
    accept: Option<JoinHandle<()>>,
    local: SocketAddr,
    open: bool,
}

impl SlcanServer {
    /// Listen on `target` (HOST:PORT; port 0 picks a free one, see [`SlcanServer::local_addr`]).
    pub fn serve(target: &str, config: CanConfig) -> Result<Self> {
        if slcan::bitrate_code(config.bitrate).is_none() {
            return Err(TransportError::Unsupported(format!("SLCAN has no preset for {} bit/s", config.bitrate)));
        }
        let listener = TcpListener::bind(resolve(target)?)?;
        listener.set_nonblocking(true)?;
        let local = listener.local_addr()?;
        let shared = Arc::new(Mutex::new(Shared { bitrate: config.bitrate, session: Session::default(), status: ServerStatus::default() }));
        let (tx, inbox) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let accept = {
            let (shared, stop) = (shared.clone(), stop.clone());
            thread::Builder::new().name("tcp-slcan-accept".into()).spawn(move || accept_loop(listener, shared, tx, stop))?
        };
        Ok(Self {
            info: ChannelInfo {
                adapter: "SLCAN server",
                port: format!("tcp:{local}"),
                network: Network::HsCan,
                settings: describe(&config),
                firmware: Some("patina-tcp".into()),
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

fn accept_loop(listener: TcpListener, shared: Arc<Mutex<Shared>>, inbox: Sender<CanFrame>, stop: Arc<AtomicBool>) {
    let mut reader: Option<JoinHandle<()>> = None;
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, peer)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_nodelay(true);
                let Ok(read_half) = stream.try_clone() else { continue };
                {
                    let Ok(mut s) = shared.lock() else { return };
                    // A new client replaces the old: as when a scan tool is unplugged and
                    // another plugged in.
                    if let Some(old) = s.session.stream.take() {
                        let _ = old.shutdown(Shutdown::Both);
                    }
                    let writer = Writer::start(&stream);
                    s.session = Session { stream: Some(stream), writer, ..Session::default() };
                    s.status.client = Some(peer);
                    s.status.client_open = None;
                    s.status.client_bitrate = None;
                    s.status.connections += 1;
                }
                if let Some(h) = reader.take() {
                    let _ = h.join();
                }
                let (shared, inbox, stop) = (shared.clone(), inbox.clone(), stop.clone());
                reader = thread::Builder::new().name("tcp-slcan-client".into()).spawn(move || client_loop(read_half, peer, shared, inbox, stop)).ok();
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(20)),
            Err(_) => thread::sleep(Duration::from_millis(100)),
        }
    }
    if let Ok(mut s) = shared.lock() {
        if let Some(old) = s.session.stream.take() {
            let _ = old.shutdown(Shutdown::Both);
        }
    }
    if let Some(h) = reader {
        let _ = h.join();
    }
}

/// Read one client's command lines until it goes away (or is replaced, or we stop).
fn client_loop(mut stream: TcpStream, peer: SocketAddr, shared: Arc<Mutex<Shared>>, inbox: Sender<CanFrame>, stop: Arc<AtomicBool>) {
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
            s.session = Session::default();
            s.status.client = None;
            s.status.client_open = None;
            s.status.client_bitrate = None;
        }
    }
}

impl CanChannel for SlcanServer {
    fn info(&self) -> &ChannelInfo {
        &self.info
    }

    fn config(&self) -> CanConfig {
        self.config
    }

    fn send(&mut self, frame: &CanFrame) -> Result<()> {
        if !self.open {
            return Err(TransportError::Closed);
        }
        if self.config.mode == CanMode::ListenOnly {
            return Err(TransportError::Unsupported("channel is listen-only; reopen with mode=normal to transmit".into()));
        }
        let mut s = self.shared.lock().map_err(|_| TransportError::Closed)?;
        if s.linked() && s.session.writer.is_some() {
            let mut line = slcan::encode_frame(frame);
            if s.session.device.timestamps {
                line.push_str(&format!("{:04X}", s.session.clock_ms));
                s.session.clock_ms = (s.session.clock_ms + 1) % 60_000;
            }
            line.push('\r');
            if s.write(&line) {
                s.status.frames_out += 1;
            } else {
                s.status.dropped += 1;
            }
        } else {
            s.status.dropped += 1;
        }
        Ok(())
    }

    fn recv(&mut self, timeout: Duration) -> Result<Option<Received>> {
        if !self.open {
            return Err(TransportError::Closed);
        }
        match self.inbox.recv_timeout(timeout) {
            Ok(frame) => Ok(Some(Received { frame, at: Instant::now(), device_timestamp_ms: None })),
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

impl Drop for SlcanServer {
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

    #[test]
    fn frames_cross_the_wire_both_ways() {
        let mut server = SlcanServer::serve("127.0.0.1:0", CanConfig::normal(500_000)).unwrap();
        let target = server.local_addr().to_string();
        let mut client = connect(&target, CanConfig::normal(500_000)).unwrap();
        assert_eq!(client.info().firmware.as_deref(), Some("Vpatina-tcp"));
        wait_until(|| server.status().client_open == Some(false));
        assert_eq!(server.status().client_bitrate, Some(500_000));

        // Patina asks; the simulated ECM hears it.
        let ask = CanFrame::new(0x7df, &[0x02, 0x01, 0x0c, 0, 0, 0, 0, 0]);
        client.send(&ask).unwrap();
        let got = server.recv(Duration::from_secs(2)).unwrap().expect("frame at the server");
        assert_eq!(got.frame, ask);

        // The ECM answers; Patina hears it.
        let answer = CanFrame::new(0x7e8, &[0x04, 0x41, 0x0c, 0x1a, 0xf8, 0, 0, 0]);
        server.send(&answer).unwrap();
        let got = client.recv(Duration::from_secs(2)).unwrap().expect("frame at the client");
        assert_eq!(got.frame, answer);
        assert_eq!(server.status().frames_in, 1);
        assert_eq!(server.status().frames_out, 1);
    }

    #[test]
    fn a_listen_only_client_hears_but_cannot_talk() {
        let mut server = SlcanServer::serve("127.0.0.1:0", CanConfig::normal(500_000)).unwrap();
        let uri = ChannelUri::parse(&format!("tcp:{}", server.local_addr())).unwrap();
        let mut client = open(&uri).unwrap();
        assert_eq!(client.config().mode, CanMode::ListenOnly, "tcp: opens listen-only by default");
        wait_until(|| server.status().client_open == Some(true));
        assert!(client.send(&CanFrame::new(0x7df, &[1])).is_err());
        server.send(&CanFrame::new(0x180, &[1, 2, 3])).unwrap();
        let got = client.recv(Duration::from_secs(2)).unwrap().expect("frame");
        assert_eq!(got.frame.id, 0x180);
    }

    #[test]
    fn a_client_at_another_bit_rate_hears_nothing() {
        let mut server = SlcanServer::serve("127.0.0.1:0", CanConfig::normal(500_000)).unwrap();
        let mut client = connect(&server.local_addr().to_string(), CanConfig::normal(250_000)).unwrap();
        wait_until(|| server.status().client_bitrate == Some(250_000) && server.status().client_open.is_some());
        server.send(&CanFrame::new(0x180, &[1])).unwrap();
        client.send(&CanFrame::new(0x7df, &[1])).unwrap();
        assert!(client.recv(Duration::from_millis(100)).unwrap().is_none());
        assert!(server.recv(Duration::from_millis(100)).unwrap().is_none());
        assert_eq!(server.status().dropped, 2);
    }

    #[test]
    fn a_new_client_replaces_the_old_and_a_served_listen_only_end_refuses_to_send() {
        let mut server = SlcanServer::serve("127.0.0.1:0", CanConfig::normal(500_000)).unwrap();
        let target = server.local_addr().to_string();
        let first = connect(&target, CanConfig::normal(500_000)).unwrap();
        let mut second = connect(&target, CanConfig::normal(500_000)).unwrap();
        wait_until(|| server.status().connections == 2 && server.status().client_open.is_some());
        drop(first);
        server.send(&CanFrame::new(0x180, &[9])).unwrap();
        assert_eq!(second.recv(Duration::from_secs(2)).unwrap().expect("frame").frame.payload()[0], 9);

        let mut quiet = SlcanServer::serve("127.0.0.1:0", CanConfig::listen(500_000)).unwrap();
        assert!(quiet.send(&CanFrame::new(0x180, &[1])).is_err());
    }

    #[test]
    fn a_client_that_does_not_read_loses_frames_but_holds_nothing_up() {
        let mut server = SlcanServer::serve("127.0.0.1:0", CanConfig::normal(500_000)).unwrap();
        // A client that opens the channel and never reads what it is sent.
        let mut lazy = TcpStream::connect(server.local_addr()).unwrap();
        lazy.write_all(b"S6\rO\r").unwrap();
        wait_until(|| server.status().client_open == Some(false));
        // A busy bus for its socket buffers to fill: sending must never wait on it.
        let t = Instant::now();
        for i in 0..200_000u32 {
            server.send(&CanFrame::new(0x100 + (i % 0x100), &[0; 8])).unwrap();
        }
        assert!(t.elapsed() < Duration::from_secs(5), "sending waited on the client: {:?}", t.elapsed());
        assert!(server.status().dropped > 0);
        // The client is still heard, and the server's state still answers.
        lazy.write_all(b"t7DF80201000000000000\r").unwrap();
        let got = server.recv(Duration::from_secs(2)).unwrap().expect("the lazy client's frame");
        assert_eq!(got.frame.id, 0x7df);
        // Replaced, it lets go; the new client gets frames at once.
        let mut next = connect(&server.local_addr().to_string(), CanConfig::normal(500_000)).unwrap();
        wait_until(|| server.status().connections == 2 && server.status().client_open.is_some());
        server.send(&CanFrame::new(0x180, &[7])).unwrap();
        assert_eq!(next.recv(Duration::from_secs(2)).unwrap().expect("frame").frame.payload()[0], 7);
    }

    #[test]
    fn nothing_listening_is_an_error_not_a_hang() {
        let server = SlcanServer::serve("127.0.0.1:0", CanConfig::normal(500_000)).unwrap();
        let target = server.local_addr().to_string();
        drop(server);
        assert!(connect(&target, CanConfig::listen(500_000)).is_err());
        assert!(ChannelUri::parse("tcp:").map(|u| open(&u)).unwrap().is_err());
    }
}
