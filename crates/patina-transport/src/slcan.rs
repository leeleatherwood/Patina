//! SLCAN (the "Lawicel" ASCII protocol) over a serial port: CANable and clones.
//!
//! Commands are ASCII lines ending in `\r`; the adapter answers `\r` for OK and BEL (0x07)
//! for an error. Received frames arrive as lines:
//!
//! | Line | Meaning |
//! |---|---|
//! | `t1744FFE71C43` | standard ID 0x174, 4 bytes |
//! | `T18DAF1103021003` | extended ID, 3 bytes |
//! | `r7DF8` / `R18DB33F18` | remote frames |
//! | `…ABCD` | optional 4-hex-digit timestamp (ms, wraps at 60 000) after the data |
//!
//! Not every firmware keeps to that. The stock CANable firmware, recognised by its `V` reply
//! ([`is_stock_canable`]):
//!
//! - answers only `V` and `E`: no `\r`, no BEL. A `V` after each command shows that the
//!   adapter took it [O].
//! - cannot listen only: it has no `L`, and its `O` sets normal mode whatever `M1` said [W:
//!   its source]. So a listen-only channel is refused on it.
//! - repeats its last command, a transmitted frame included, when it gets an empty line [O].
//!   So the driver never sends one.
//! - takes `S7` as 750 kbit/s, not 800 [M: its README].
//!
//! Elsewhere the driver tries `L` for listen-only, then `M1` and `O` [I]. Transmit
//! acknowledgements (`z` / `Z`) are sent by some firmware and not others, so the driver never
//! waits for them. CAN FD lines (`d`, `D`, `b`, `B`) are counted and skipped.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use patina_core::CanFrame;

use crate::{
    CanChannel, CanConfig, CanMode, ChannelInfo, Network, Received, Result, TransportError,
    can::describe,
    serial::{ByteStream, SystemSerial},
};

/// Bit rates selectable with `S0`–`S8`.
pub const BITRATES: [(u8, u32); 9] =
    [(0, 10_000), (1, 20_000), (2, 50_000), (3, 100_000), (4, 125_000), (5, 250_000), (6, 500_000), (7, 800_000), (8, 1_000_000)];

const BELL: u8 = 0x07;
const CR: u8 = b'\r';
const COMMAND_TIMEOUT: Duration = Duration::from_millis(500);
/// A line longer than this is garbage (longest valid: `T` + 8 + 1 + 16 + 4 = 30).
const MAX_LINE: usize = 64;

/// How an SLCAN adapter's firmware behaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Firmware {
    /// Answers every command; `L` opens listen-only [I].
    Lawicel,
    /// Answers every command; no `L`: `M0` / `M1` select normal / silent before `O` [I].
    SilentMode,
    /// The stock firmware of the CANable and CANable 2.0: see the module's notes [O/W].
    StockCanable,
}

/// Whether a `V` reply is the stock CANable firmware's, which names its source repository:
/// `16e7497-dirty github.com/normaldotcom/canable2.git` [O].
pub fn is_stock_canable(version: &str) -> bool {
    version.contains("normaldotcom/canable")
}

/// The adapter's side of the protocol: the commands a host sends and what the adapter answers.
/// A socket served as an adapter (`tcp:…?serve`) and the mock adapter both run one.
#[derive(Debug, Clone)]
pub struct Device {
    pub firmware: Firmware,
    /// Its answer to `V`, without the `\r`.
    pub version: &'static str,
    /// The bit rate `S` chose.
    pub bitrate: Option<u32>,
    /// `Some(true)`: open listen-only; `Some(false)`: open normal; `None`: closed.
    pub open: Option<bool>,
    /// `M1` given (original firmware): `O` opens silent.
    pub silent: bool,
    /// `Z1` given: received frames carry a timestamp.
    pub timestamps: bool,
    /// The last command line, which the stock CANable firmware repeats on an empty one.
    last: String,
}

impl Device {
    pub fn new(firmware: Firmware, version: &'static str) -> Device {
        Device { firmware, version, bitrate: None, open: None, silent: false, timestamps: false, last: String::new() }
    }

    /// Answer one command line (without its `\r`): the reply, and a frame it puts on the bus.
    pub fn handle(&mut self, line: &str) -> (String, Option<CanFrame>) {
        if self.firmware == Firmware::StockCanable {
            return self.handle_stock(line);
        }
        const OK: &str = "\r";
        const NO: &str = "\x07";
        let closed = self.open.is_none();
        let mut chars = line.chars();
        let reply = match chars.next() {
            None => OK.into(),
            Some('C') if !closed => {
                self.open = None;
                OK.into()
            }
            Some('S') => match chars.as_str().parse::<u8>().ok().and_then(|c| BITRATES.iter().find(|b| b.0 == c)) {
                Some(&(_, b)) if closed => {
                    self.bitrate = Some(b);
                    OK.into()
                }
                _ => NO.into(),
            },
            Some('O') if closed && self.bitrate.is_some() => {
                self.open = Some(self.silent);
                OK.into()
            }
            Some('L') if closed && self.bitrate.is_some() && self.firmware == Firmware::Lawicel => {
                self.open = Some(true);
                OK.into()
            }
            Some('M') if closed && self.firmware == Firmware::SilentMode && matches!(chars.as_str(), "0" | "1") => {
                self.silent = chars.as_str() == "1";
                OK.into()
            }
            Some('Z') if closed && matches!(chars.as_str(), "0" | "1") => {
                self.timestamps = chars.as_str() == "1";
                OK.into()
            }
            Some('V') => format!("{}\r", self.version),
            Some(c @ ('t' | 'T' | 'r' | 'R')) if self.open == Some(false) => match parse_line(line) {
                Ok(Line::Frame(f, None)) => return ((if c.is_ascii_lowercase() { "z\r" } else { "Z\r" }).into(), Some(f)),
                _ => NO.into(),
            },
            Some(_) => NO.into(),
        };
        (reply, None)
    }

    /// The stock CANable firmware: silent but for `V` and `E`, and never listen-only.
    fn handle_stock(&mut self, line: &str) -> (String, Option<CanFrame>) {
        if !line.is_empty() {
            self.last = line.to_string();
        }
        let line = self.last.clone();
        let closed = self.open.is_none();
        let mut reply = String::new();
        match line.chars().next() {
            Some('C') => self.open = None,
            Some('S') if closed => match line[1..].parse::<u8>() {
                Ok(7) => self.bitrate = Some(750_000),
                Ok(9) => self.bitrate = Some(83_300),
                Ok(c) => self.bitrate = BITRATES.iter().find(|b| b.0 == c).map(|b| b.1).or(self.bitrate),
                Err(_) => {}
            },
            Some('M') if closed => self.silent = &line[1..] == "1",
            // Normal mode, whatever `M` said.
            Some('O') if closed => {
                self.bitrate.get_or_insert(125_000);
                self.open = Some(false);
            }
            Some('V') => reply = format!("{}\r", self.version),
            // No terminator.
            Some('E') => reply = "CANable Error Register: 0".into(),
            Some('t' | 'T' | 'r' | 'R') if !closed => {
                if let Ok(Line::Frame(f, None)) = parse_line(&line) {
                    return (reply, Some(f));
                }
            }
            _ => {}
        }
        (reply, None)
    }
}

/// `S` code for a bit rate.
pub fn bitrate_code(bitrate: u32) -> Option<u8> {
    BITRATES.iter().find(|(_, b)| *b == bitrate).map(|(c, _)| *c)
}

/// The SLCAN transmit line for a frame (without the trailing `\r`).
pub fn encode_frame(frame: &CanFrame) -> String {
    let cmd = match (frame.extended, frame.rtr) {
        (false, false) => 't',
        (true, false) => 'T',
        (false, true) => 'r',
        (true, true) => 'R',
    };
    let mut s = String::with_capacity(32);
    s.push(cmd);
    if frame.extended {
        s.push_str(&format!("{:08X}", frame.id));
    } else {
        s.push_str(&format!("{:03X}", frame.id));
    }
    s.push(char::from(b'0' + frame.len));
    for b in frame.payload() {
        s.push_str(&format!("{b:02X}"));
    }
    s
}

/// One line from the adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// A received frame and its optional device timestamp.
    Frame(CanFrame, Option<u16>),
    /// `\r` alone: command accepted.
    Ok,
    /// BEL: command rejected.
    Error,
    /// `z` / `Z`: transmit acknowledged.
    TxAck,
    /// A CAN FD frame (not supported by this driver yet).
    FdFrame,
    /// `V…` / `v…`: version reply.
    Version(String),
    /// `N…`: serial-number reply.
    Serial(String),
    /// Anything else.
    Other(String),
}

/// Parse one line (without its terminator).
pub fn parse_line(line: &str) -> Result<Line> {
    let Some(first) = line.chars().next() else {
        return Ok(Line::Ok);
    };
    if line == "\u{7}" {
        return Ok(Line::Error);
    }
    let rest = &line[first.len_utf8()..];
    match first {
        't' | 'T' | 'r' | 'R' => parse_frame(first, rest).map(|(f, ts)| Line::Frame(f, ts)),
        'z' | 'Z' if rest.is_empty() => Ok(Line::TxAck),
        'd' | 'D' | 'b' | 'B' => Ok(Line::FdFrame),
        'V' | 'v' => Ok(Line::Version(line.to_string())),
        'N' => Ok(Line::Serial(rest.to_string())),
        _ => Ok(Line::Other(line.to_string())),
    }
}

fn hex(s: &str, what: &str) -> Result<u32> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(TransportError::Protocol(format!("bad {what} '{s}'")));
    }
    u32::from_str_radix(s, 16).map_err(|_| TransportError::Protocol(format!("bad {what} '{s}'")))
}

fn parse_frame(kind: char, rest: &str) -> Result<(CanFrame, Option<u16>)> {
    let extended = kind.is_ascii_uppercase();
    let rtr = matches!(kind, 'r' | 'R');
    let id_len = if extended { 8 } else { 3 };
    if !rest.is_ascii() || rest.len() < id_len + 1 {
        return Err(TransportError::Protocol(format!("short frame line '{kind}{rest}'")));
    }
    let id = hex(&rest[..id_len], "identifier")?;
    let len = hex(&rest[id_len..=id_len], "length")? as u8;
    if len > 8 {
        return Err(TransportError::Protocol(format!("length {len} > 8 in '{kind}{rest}'")));
    }
    if (!extended && id > patina_core::can::MAX_STANDARD_ID) || (extended && id > patina_core::can::MAX_EXTENDED_ID) {
        return Err(TransportError::Protocol(format!("identifier out of range in '{kind}{rest}'")));
    }
    let tail = &rest[id_len + 1..];
    let data_chars = if rtr { 0 } else { 2 * len as usize };
    let (data_hex, ts_hex) = match tail.len() {
        n if n == data_chars => (tail, None),
        n if n == data_chars + 4 => (&tail[..data_chars], Some(&tail[data_chars..])),
        _ => {
            return Err(TransportError::Protocol(format!("frame line '{kind}{rest}' has the wrong length for DLC {len}")));
        }
    };
    let mut frame = if rtr {
        CanFrame::remote(id, extended, len)
    } else {
        let mut payload = [0u8; 8];
        for (i, b) in payload.iter_mut().take(len as usize).enumerate() {
            *b = hex(&data_hex[2 * i..2 * i + 2], "data")? as u8;
        }
        if extended { CanFrame::new_extended(id, &payload[..len as usize]) } else { CanFrame::new(id, &payload[..len as usize]) }
    };
    frame.extended = extended;
    let ts = ts_hex.map(|t| hex(t, "timestamp")).transpose()?.map(|t| t as u16);
    Ok((frame, ts))
}

/// Splits the adapter's byte stream into lines. BEL is a line of its own.
#[derive(Debug, Default)]
struct LineSplitter {
    buf: Vec<u8>,
    overflowed: bool,
}

impl LineSplitter {
    /// Feed bytes; complete lines are appended to `out` (`"\x07"` for BEL).
    fn feed(&mut self, bytes: &[u8], out: &mut VecDeque<String>) {
        for &b in bytes {
            match b {
                CR => {
                    if !self.overflowed {
                        out.push_back(String::from_utf8_lossy(&self.buf).into_owned());
                    }
                    self.buf.clear();
                    self.overflowed = false;
                }
                BELL => {
                    self.buf.clear();
                    self.overflowed = false;
                    out.push_back("\u{7}".into());
                }
                b'\n' => {}
                _ => {
                    if self.buf.len() >= MAX_LINE {
                        self.overflowed = true;
                    } else {
                        self.buf.push(b);
                    }
                }
            }
        }
    }
}

/// Counters for things the driver skipped or tolerated.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SlcanStats {
    pub frames: u64,
    pub fd_frames_skipped: u64,
    pub malformed_lines: u64,
    pub adapter_errors: u64,
}

/// A CAN channel on an SLCAN adapter.
pub struct SlcanChannel<S: ByteStream> {
    stream: S,
    info: ChannelInfo,
    config: CanConfig,
    splitter: LineSplitter,
    lines: VecDeque<String>,
    open: bool,
    /// The stock CANable firmware: it does not answer commands.
    stock: bool,
    pub stats: SlcanStats,
}

impl SlcanChannel<SystemSerial> {
    /// Open the serial port `port` (e.g. `COM5`, `/dev/ttyACM0`) and start the CAN channel.
    pub fn open_port(port: &str, config: CanConfig) -> Result<Self> {
        Self::open(SystemSerial::open(port)?, port, config)
    }
}

impl<S: ByteStream> SlcanChannel<S> {
    /// Configure the adapter on `stream` and open the CAN channel.
    pub fn open(stream: S, port: &str, config: CanConfig) -> Result<Self> {
        let code = bitrate_code(config.bitrate).ok_or_else(|| {
            TransportError::Unsupported(format!("SLCAN has no preset for {} bit/s; presets: 10k 20k 50k 100k 125k 250k 500k 800k 1M", config.bitrate))
        })?;
        let mut ch = Self {
            stream,
            info: ChannelInfo { adapter: "SLCAN", port: port.to_string(), network: Network::HsCan, settings: describe(&config), firmware: None },
            config,
            splitter: LineSplitter::default(),
            lines: VecDeque::new(),
            open: false,
            stock: false,
            stats: SlcanStats::default(),
        };

        // Close whatever a previous session left open and flush stale bytes: twice, as the
        // first may only end a line that session left unfinished (never an empty line, which
        // can repeat the last frame it sent). The adapter may answer BEL if it was already
        // closed; both answers are fine.
        ch.write_line("C")?;
        ch.write_line("C")?;
        ch.drain_for(Duration::from_millis(50))?;
        ch.lines.clear();

        ch.info.firmware = ch.query_version()?;
        ch.stock = ch.info.firmware.as_deref().is_some_and(is_stock_canable);
        if ch.stock && config.mode == CanMode::ListenOnly {
            return Err(TransportError::Unsupported(
                "this adapter's firmware (stock CANable) cannot listen only: it acknowledges other modules' \
                 frames whenever it is open, even in its silent mode. Add mode=normal to open it that way \
                 (at the wrong bit rate it disturbs the bus), or use an adapter or firmware that can listen only"
                    .into(),
            ));
        }
        if ch.stock && code == 7 {
            return Err(TransportError::Unsupported("this adapter's firmware (stock CANable) has no 800 kbit/s: its preset 7 is 750 kbit/s".into()));
        }
        ch.command(&format!("S{code}"))?;

        match config.mode {
            CanMode::Normal => ch.command("O")?,
            CanMode::ListenOnly => {
                if ch.command("L").is_err() {
                    // No `L`: silent mode, then open.
                    ch.command("M1").map_err(|_| {
                        TransportError::Unsupported(
                            "adapter supports neither 'L' nor 'M1' listen-only; refusing to open \
                             in normal mode without mode=normal"
                                .into(),
                        )
                    })?;
                    ch.command("O")?;
                }
            }
        }
        ch.open = true;
        Ok(ch)
    }

    pub fn stats(&self) -> SlcanStats {
        self.stats
    }

    fn write_line(&mut self, line: &str) -> Result<()> {
        let mut bytes = Vec::with_capacity(line.len() + 1);
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(CR);
        self.stream.write_all(&bytes).map_err(TransportError::from)
    }

    /// Read for `dur`, splitting into lines.
    fn drain_for(&mut self, dur: Duration) -> Result<()> {
        let end = Instant::now() + dur;
        let mut buf = [0u8; 256];
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            let n = self.stream.read_some(&mut buf, left)?;
            self.splitter.feed(&buf[..n], &mut self.lines);
        }
    }

    /// Wait for the next line, up to `timeout`.
    fn next_line(&mut self, timeout: Duration) -> Result<Option<String>> {
        let end = Instant::now() + timeout;
        let mut buf = [0u8; 256];
        loop {
            if let Some(l) = self.lines.pop_front() {
                return Ok(Some(l));
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            let n = self.stream.read_some(&mut buf, left)?;
            self.splitter.feed(&buf[..n], &mut self.lines);
        }
    }

    /// Send a command and wait for OK / BEL. Frame lines that arrive meanwhile are kept.
    /// Firmware that answers no command is asked its version instead: it handles lines in
    /// order, so the answer shows that it took the command, though not that it obeyed.
    fn command(&mut self, cmd: &str) -> Result<()> {
        self.write_line(cmd)?;
        if self.stock {
            return match self.query_version()? {
                Some(_) => Ok(()),
                None => Err(TransportError::Timeout(format!("no answer after SLCAN '{cmd}'"))),
            };
        }
        self.await_reply(cmd).map(|_| ())
    }

    /// Wait for the reply to `cmd`; returns the reply line (empty for a bare OK).
    fn await_reply(&mut self, cmd: &str) -> Result<String> {
        let end = Instant::now() + COMMAND_TIMEOUT;
        let mut held = VecDeque::new();
        let result = loop {
            let left = end.saturating_duration_since(Instant::now());
            let Some(line) = self.next_line(left)? else {
                break Err(TransportError::Timeout(format!("no answer to SLCAN '{cmd}'")));
            };
            match parse_line(&line) {
                Ok(Line::Ok) => break Ok(String::new()),
                Ok(Line::Error) => {
                    break Err(TransportError::Protocol(format!("adapter rejected '{cmd}'")));
                }
                Ok(Line::Version(v)) | Ok(Line::Serial(v)) => break Ok(v),
                Ok(Line::Frame(..)) | Ok(Line::FdFrame) | Ok(Line::TxAck) => held.push_back(line),
                Ok(_) | Err(_) => {}
            }
        };
        // Put frames that arrived during the command back in front, in order.
        while let Some(l) = held.pop_back() {
            self.lines.push_front(l);
        }
        result
    }

    /// The adapter's answer to `V`, or None if it has none. Frame lines that arrive meanwhile
    /// are kept; answers still due to earlier commands are skipped, so the next command gets
    /// its own. A version need not start with `V`: the stock CANable firmware's starts with a
    /// commit hash, so it can look like a CAN FD line (`b…`, `d…`).
    fn query_version(&mut self) -> Result<Option<String>> {
        self.write_line("V")?;
        let end = Instant::now() + COMMAND_TIMEOUT;
        let mut held = Vec::new();
        let version = loop {
            let Some(line) = self.next_line(end.saturating_duration_since(Instant::now()))? else { break None };
            if is_stock_canable(&line) {
                break Some(line);
            }
            match parse_line(&line) {
                Ok(Line::Version(v) | Line::Serial(v) | Line::Other(v)) => break Some(v),
                // Late answers to earlier commands.
                Ok(Line::Ok | Line::Error) => {}
                Ok(Line::Frame(..) | Line::FdFrame | Line::TxAck) | Err(_) => held.push(line),
            }
        };
        for l in held.into_iter().rev() {
            self.lines.push_front(l);
        }
        Ok(version)
    }
}

impl<S: ByteStream> CanChannel for SlcanChannel<S> {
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
        self.write_line(&encode_frame(frame))
    }

    fn recv(&mut self, timeout: Duration) -> Result<Option<Received>> {
        if !self.open {
            return Err(TransportError::Closed);
        }
        let end = Instant::now() + timeout;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let Some(line) = self.next_line(left)? else {
                return Ok(None);
            };
            match parse_line(&line) {
                Ok(Line::Error) => self.stats.adapter_errors += 1,
                Ok(Line::Frame(frame, ts)) => {
                    self.stats.frames += 1;
                    return Ok(Some(Received { frame, at: Instant::now(), device_timestamp_ms: ts }));
                }
                Ok(Line::FdFrame) => self.stats.fd_frames_skipped += 1,
                Ok(_) => {}
                Err(_) => self.stats.malformed_lines += 1,
            }
        }
    }

    fn close(&mut self) -> Result<()> {
        if !self.open {
            return Ok(());
        }
        self.open = false;
        // Best effort: the adapter may still be streaming frames before it answers.
        match self.command("C") {
            Err(TransportError::Io(e)) => Err(TransportError::Io(e)),
            _ => Ok(()),
        }
    }
}

impl<S: ByteStream> Drop for SlcanChannel<S> {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_frames() {
        assert_eq!(encode_frame(&CanFrame::new(0x174, &[0xFF, 0xE7, 0x1C, 0x43])), "t1744FFE71C43");
        assert_eq!(encode_frame(&CanFrame::new_extended(0x18DA_F110, &[0x02, 0x10, 0x03])), "T18DAF1103021003");
        assert_eq!(encode_frame(&CanFrame::remote(0x7DF, false, 8)), "r7DF8");
        assert_eq!(encode_frame(&CanFrame::new(0x001, &[])), "t0010");
    }

    #[test]
    fn parses_frames_with_and_without_timestamps() {
        let f = CanFrame::new(0x174, &[0xFF, 0xE7, 0x1C, 0x43]);
        assert_eq!(parse_line("t1744FFE71C43").unwrap(), Line::Frame(f, None));
        assert_eq!(parse_line("t1744ffe71c43EA5F").unwrap(), Line::Frame(f, Some(0xEA5F)));
        let e = CanFrame::new_extended(0x18DA_F110, &[0x02, 0x10, 0x03]);
        assert_eq!(parse_line("T18DAF1103021003").unwrap(), Line::Frame(e, None));
        let r = CanFrame::remote(0x7DF, false, 8);
        assert_eq!(parse_line("r7DF8").unwrap(), Line::Frame(r, None));
        assert_eq!(parse_line("r7DF81234").unwrap(), Line::Frame(r, Some(0x1234)));
    }

    #[test]
    fn round_trips() {
        for f in [
            CanFrame::new(0x7FF, &[1, 2, 3, 4, 5, 6, 7, 8]),
            CanFrame::new(0x000, &[]),
            CanFrame::new_extended(0x1FFF_FFFF, &[0xAA]),
            CanFrame::remote(0x123, true, 3),
        ] {
            assert_eq!(parse_line(&encode_frame(&f)).unwrap(), Line::Frame(f, None), "{f}");
        }
    }

    #[test]
    fn rejects_malformed_frames() {
        for bad in ["t17", "t1749FF", "t1744FFE71C", "t1744FFE71C4", "tG744FFE71C43", "t8001AA"] {
            assert!(parse_line(bad).is_err(), "{bad} should not parse");
        }
    }

    #[test]
    fn classifies_other_lines() {
        assert_eq!(parse_line("").unwrap(), Line::Ok);
        assert_eq!(parse_line("\u{7}").unwrap(), Line::Error);
        assert_eq!(parse_line("z").unwrap(), Line::TxAck);
        assert_eq!(parse_line("V1013").unwrap(), Line::Version("V1013".into()));
        assert_eq!(parse_line("NA123").unwrap(), Line::Serial("A123".into()));
        assert_eq!(parse_line("d1238AABBCCDDEEFF0011").unwrap(), Line::FdFrame);
    }

    #[test]
    fn splitter_handles_bell_and_partial_lines() {
        let mut s = LineSplitter::default();
        let mut out = VecDeque::new();
        s.feed(b"t17", &mut out);
        assert!(out.is_empty());
        s.feed(b"40\r\x07\r\n", &mut out);
        assert_eq!(out, ["t1740", "\u{7}", ""]);
        out.clear();
        s.feed(&[b'x'; 100], &mut out);
        s.feed(b"\rt1740\r", &mut out);
        assert_eq!(out, ["t1740"], "an over-long line is dropped whole");
    }

    #[test]
    fn bitrate_codes() {
        assert_eq!(bitrate_code(500_000), Some(6));
        assert_eq!(bitrate_code(125_000), Some(4));
        assert_eq!(bitrate_code(33_333), None);
    }
}
