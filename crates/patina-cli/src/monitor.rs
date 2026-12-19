//! `patina monitor`: watch a CAN channel, decode what the definitions describe, log everything.

use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, BufWriter, Write},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use patina_core::{CanFrame, MessageSet, MessageSpec};
use patina_transport::{CanChannel, Received};

pub struct Options {
    pub raw: bool,
    /// Where to log every frame: MDF 4 for a `.mf4` file, candump `-l` format otherwise.
    pub log: Option<String>,
    pub seconds: Option<f64>,
    pub count: Option<u64>,
    pub quiet: bool,
}

/// Finds the message a frame carries in the loaded message sets (first set wins).
#[derive(Default)]
pub struct Decoder {
    sets: Vec<MessageSet>,
}

impl Decoder {
    pub fn new(sets: Vec<MessageSet>) -> Self {
        Self { sets }
    }

    pub fn set_names(&self) -> Vec<&str> {
        self.sets.iter().map(|s| s.id.as_str()).collect()
    }

    /// The set and message a frame carries, by index (first set wins).
    fn locate(&self, frame: &CanFrame) -> Option<(usize, usize)> {
        self.sets.iter().enumerate().find_map(|(si, set)| set.messages.iter().position(|m| m.matches(frame)).map(|mi| (si, mi)))
    }

    pub fn find(&self, frame: &CanFrame) -> Option<&MessageSpec> {
        self.sets.iter().find_map(|s| s.for_frame(frame))
    }
}

/// `gear_target=4 gear_engaged=3 counter=5` for a known frame.
pub fn decode_text(spec: &MessageSpec, frame: &CanFrame) -> String {
    let d = spec.decode(frame);
    let mut parts = Vec::new();
    for s in &spec.signals {
        match d.values.get(&s.sig) {
            Some(v) if s.scale == 1.0 && s.offset == 0.0 => {
                parts.push(format!("{}={}", s.name, *v as i64));
            }
            Some(v) => parts.push(format!("{}={:.1}", s.name, v)),
            None => parts.push(format!("{}=invalid", s.name)),
        }
    }
    if let Some(c) = d.counter {
        parts.push(format!("counter={c}"));
    }
    parts.join(" ")
}

/// A log being written.
enum Log {
    Candump(BufWriter<File>),
    /// Every frame, and the signals of the messages the decoder knows, a channel group per
    /// message, added when the message is first seen: by (set, message), for messages with
    /// signals.
    Mdf {
        writer: patina_log::Writer<BufWriter<File>>,
        groups: BTreeMap<(usize, usize), usize>,
    },
}

impl Log {
    fn create(path: &str, start: SystemTime) -> io::Result<Self> {
        let file = BufWriter::new(File::create(path)?);
        if !path.to_ascii_lowercase().ends_with(".mf4") {
            return Ok(Log::Candump(file));
        }
        let layout = patina_log::Layout { can: true, groups: Vec::new() };
        Ok(Log::Mdf { writer: patina_log::Writer::new(file, start, &layout)?, groups: BTreeMap::new() })
    }

    /// Log `frame`, seen `rel` after the start (`wall`: the same moment, wall-clock).
    fn frame(&mut self, decoder: &Decoder, frame: &CanFrame, rel: Duration, wall: Duration) -> io::Result<()> {
        match self {
            Log::Candump(f) => writeln!(f, "({}.{:06}) can0 {frame}", wall.as_secs(), wall.subsec_micros()),
            Log::Mdf { writer, groups } => {
                let t = rel.as_secs_f64();
                writer.frame(t, 1, frame, patina_log::Dir::Rx)?;
                let Some((si, mi)) = decoder.locate(frame) else { return Ok(()) };
                let spec = &decoder.sets[si].messages[mi];
                if spec.signals.is_empty() {
                    return Ok(());
                }
                let g = match groups.get(&(si, mi)) {
                    Some(&g) => g,
                    None => {
                        let signals = spec
                            .signals
                            .iter()
                            .map(|s| match s.sig.quantity() {
                                Some(q) => patina_log::Signal::of(&s.name, q),
                                None => patina_log::Signal::in_unit(&s.name, s.sig.unit()),
                            })
                            .collect();
                        let g = writer.add_group(&patina_log::Group { name: spec.name.clone(), signals })?;
                        groups.insert((si, mi), g);
                        g
                    }
                };
                // A signal the frame marks invalid is NaN: no sample, to a reader.
                let d = spec.decode(frame);
                let values: Vec<f64> = spec.signals.iter().map(|s| d.values.get(&s.sig).copied().unwrap_or(f64::NAN)).collect();
                writer.record(g, t, &values)?;
                Ok(())
            }
        }
    }

    /// Hand what is buffered to the file. An MDF log writes its records every second on its
    /// own; it is finished by [`Log::finish`].
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Log::Candump(f) => f.flush(),
            Log::Mdf { .. } => Ok(()),
        }
    }

    fn finish(self) -> io::Result<()> {
        match self {
            Log::Candump(mut f) => f.flush(),
            Log::Mdf { writer, .. } => writer.finish()?.flush(),
        }
    }
}

#[derive(Default)]
struct IdStats {
    count: u64,
    window: u64,
    last: Option<CanFrame>,
}

fn id_text(extended: bool, id: u32) -> String {
    if extended { format!("{id:08X}") } else { format!("{id:03X}") }
}

pub fn run(ch: &mut dyn CanChannel, decoder: &Decoder, opts: &Options) -> io::Result<()> {
    let info = ch.info().clone();
    eprintln!(
        "Monitoring {} on {} ({}){}",
        info.network,
        info.port,
        info.settings,
        info.firmware.as_deref().map(|f| format!(", firmware {f}")).unwrap_or_default()
    );
    let sets = decoder.set_names();
    eprintln!(
        "Adapter: {}. Decoding with: {}. Ctrl-C to stop.",
        info.adapter,
        if sets.is_empty() { "nothing (no definitions loaded)".to_string() } else { sets.join(", ") }
    );

    let start = Instant::now();
    let now_wall = SystemTime::now();
    let start_wall = now_wall.duration_since(UNIX_EPOCH).unwrap_or_default();
    let mut log = match &opts.log {
        Some(path) => Some(Log::create(path, now_wall)?),
        None => None,
    };
    let mut stats: BTreeMap<(bool, u32), IdStats> = BTreeMap::new();
    let mut total = 0u64;
    let mut last_report = start;
    let mut last_flush = start;
    let stdout = io::stdout();
    let mut out = stdout.lock();

    loop {
        if opts.seconds.is_some_and(|s| start.elapsed().as_secs_f64() >= s) || opts.count.is_some_and(|c| total >= c) {
            break;
        }
        let got = ch.recv(Duration::from_millis(100)).map_err(|e| io::Error::other(e.to_string()))?;

        if let Some(Received { frame, at, .. }) = got {
            total += 1;
            let rel = at.duration_since(start);
            let s = stats.entry((frame.extended, frame.id)).or_default();
            s.count += 1;
            s.window += 1;
            s.last = Some(frame);

            if let Some(log) = &mut log {
                log.frame(decoder, &frame, rel, start_wall + rel)?;
            }
            if opts.raw && !opts.quiet {
                match decoder.find(&frame) {
                    Some(spec) => writeln!(out, "{:>9.3}  {frame:<26} {:<11} {}", rel.as_secs_f64(), spec.name, decode_text(spec, &frame))?,
                    None => writeln!(out, "{:>9.3}  {frame}", rel.as_secs_f64())?,
                }
            }
        }

        let now = Instant::now();
        if now.duration_since(last_flush) >= Duration::from_millis(200) {
            if let Some(log) = &mut log {
                log.flush()?;
            }
            last_flush = now;
        }
        if !opts.raw && !opts.quiet && now.duration_since(last_report) >= Duration::from_secs(1) {
            let window = now.duration_since(last_report).as_secs_f64();
            report(&mut out, decoder, start, total, &mut stats, window)?;
            last_report = now;
        }
    }

    if let Some(log) = log {
        log.finish()?;
    }
    eprintln!();
    eprintln!(
        "{total} frames, {} IDs, in {:.1} s{}",
        stats.len(),
        start.elapsed().as_secs_f64(),
        opts.log.as_deref().map(|p| format!("; log: {p}")).unwrap_or_default()
    );
    let unknown: Vec<String> = stats
        .iter()
        .filter(|(_, s)| s.last.is_some_and(|f| decoder.find(&f).is_none()))
        .map(|((ext, id), s)| format!("{}x{}", id_text(*ext, *id), s.count))
        .collect();
    if !unknown.is_empty() {
        eprintln!("Not yet decoded: {}", unknown.join(" "));
    }
    Ok(())
}

fn report(out: &mut impl Write, decoder: &Decoder, start: Instant, total: u64, stats: &mut BTreeMap<(bool, u32), IdStats>, window_s: f64) -> io::Result<()> {
    writeln!(out, "-- t={:.1}s  {total} frames  {} IDs --", start.elapsed().as_secs_f64(), stats.len())?;
    for ((ext, id), s) in stats.iter_mut() {
        let rate = s.window as f64 / window_s;
        s.window = 0;
        let Some(frame) = s.last else { continue };
        let (name, text) = match decoder.find(&frame) {
            Some(spec) => (spec.name.as_str(), decode_text(spec, &frame)),
            None => ("?", frame.to_string().split('#').nth(1).unwrap_or("").to_string()),
        };
        writeln!(out, "  {:>8} {name:<11} {rate:>5.0} Hz  {text}", id_text(*ext, *id))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use patina_defs::Library;

    fn decoder() -> Decoder {
        let lib = Library::load(concat!(env!("CARGO_MANIFEST_DIR"), "/../../defs")).unwrap();
        Decoder::new(lib.message_sets().values().cloned().collect())
    }

    #[test]
    fn decodes_the_logged_gear_frame() {
        let d = decoder();
        let f = CanFrame::new(0x174, &[0xFF, 0xE7, 0x1C, 0x43, 0x05, 0, 0, 0]);
        let text = decode_text(d.find(&f).unwrap(), &f);
        assert_eq!(text, "gear_target=4 gear_engaged=3 counter=5");
    }

    #[test]
    fn an_mf4_log_holds_the_frames_and_their_signals() {
        let d = decoder();
        let dir = std::env::temp_dir().join(format!("patina-monitor-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bus.mf4");
        let mut log = Log::create(path.to_str().unwrap(), SystemTime::now()).unwrap();
        let gear = CanFrame::new(0x174, &[0xFF, 0xE7, 0x1C, 0x43, 0x05, 0, 0, 0]);
        let unknown = CanFrame::new(0x7FF, &[1]);
        for i in 0..10u64 {
            let rel = Duration::from_millis(10 * i);
            log.frame(&d, &gear, rel, rel).unwrap();
            log.frame(&d, &unknown, rel, rel).unwrap();
        }
        log.finish().unwrap();

        let series = patina_log::read_signals(&path).unwrap();
        assert!(series.iter().all(|s| s.group == "TCU_GEAR"), "groups only for messages seen");
        let engaged = series.iter().find(|s| s.name == "gear_engaged").expect("the gear message's signals");
        assert_eq!(engaged.values, [3.0; 10]);
        assert!((engaged.time[9] - 0.09).abs() < 1e-9);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn extended_ids_are_not_mistaken_for_standard_ones() {
        let d = decoder();
        assert!(d.find(&CanFrame::new_extended(0x174, &[0x43])).is_none());
    }
}
