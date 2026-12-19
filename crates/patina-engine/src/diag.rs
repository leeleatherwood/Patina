//! The engine's diagnostic connection to a vehicle (OBD-II over CAN).
//!
//! Only one process can hold a CAN adapter, so the connection lives here, in the engine, and
//! every front end is a client of it: the desktop app's scan tab and AI clients over MCP read
//! through the same [`patina_obd::Obd`], one request at a time, and never fight over the
//! adapter. Requests are serialized by a lock; each read holds it only for its own requests.
//!
//! Nothing here names a vendor or an adapter. Adapters (`slcan:`, a simulator, `tcp:` …) and
//! vendor enhanced-diagnostics providers are registered from outside, the way vendor crates
//! register simulated behaviours: see [`Diag::register_adapter`] and
//! [`Diag::register_vendor`].
//!
//! What changes the connection or the controller — connecting, disconnecting, opening or
//! closing a vendor's enhanced session, clearing codes — is recorded in the session log as an
//! [`EventKind::Diagnostic`](patina_session::EventKind::Diagnostic) event, so the GUI and
//! `read_activity` show who did it. Reads are not logged.

use std::{collections::BTreeSet, sync::Mutex};

use patina_obd::{
    Addressing, Dtc, FreezeFrame, Module, Obd, Readiness, Reading, VehicleInfo,
    vendor::{EnhancedReading, VendorDiagnostics, VendorRegistry},
};
use patina_session::{ClientId, DiagnosticAction};
use patina_transport::{AdapterKind, AdapterStatus, CanMode, ChannelUri, NetworkFamily, Registry, can::describe};
use serde::Serialize;

use crate::{Engine, lock, system_ms};

/// The state of the connection, cheap to read (it never waits for the bus).
#[derive(Debug, Clone, Default, Serialize)]
pub struct LinkInfo {
    pub connected: bool,
    /// The channel URI, exactly as opened.
    pub channel: String,
    /// The adapter driver and its settings, e.g. "SLCAN COM5, 500 kbit/s, normal (transmit enabled)".
    pub adapter: String,
    /// The client that connected (session client id).
    pub connected_by: Option<u32>,
    pub since_ms: u64,
    /// Changes on every connect, so a poller can tell its connection from a newer one.
    pub generation: u64,
    /// The vendor whose enhanced session is open (or was last opened on this connection).
    pub vendor: Option<String>,
    /// Whether a vendor's enhanced session is open (held by this engine).
    pub enhanced_open: bool,
    /// The one module that session is open on, by its answer id (e.g. "7E8").
    pub enhanced_module: Option<String>,
    /// Whether holding that session suppresses the standard mode-01 PIDs on that module.
    pub enhanced_blocks_standard: bool,
    /// How OBD-II requests are addressed on this vehicle: "11-bit" (7DF, 7E0–7EF) or "29-bit"
    /// (18DB33F1, 18DAxxF1 / 18DAF1xx) on CAN — 11-bit until [`Diag::list_modules`] finds the
    /// vehicle answering in 29-bit — or "J1850 VPW" on a J1850 channel.
    pub addressing: &'static str,
    /// The modules that answered the last [`Diag::list_modules`] on this connection.
    pub modules: Vec<ModuleInfo>,
    /// What holds the connection for a long exchange (a controller being read or written by
    /// its flash method) and how far it has got; other requests are refused meanwhile.
    pub busy: Option<String>,
    #[serde(skip)]
    vendor_index: Option<usize>,
    #[serde(skip)]
    enhanced_target: Option<Module>,
    #[serde(skip)]
    mode: Addressing,
}

impl LinkInfo {
    /// The module a broadcast request is read from: 7E8, or 18DAF110 on a 29-bit vehicle. Also
    /// where a clear or the enhanced session goes when no module was chosen.
    pub fn first_module(&self) -> Module {
        self.mode.first_module()
    }

    /// The module the enhanced session is open on, while it is.
    pub fn enhanced_on(&self) -> Option<Module> {
        self.enhanced_target.filter(|_| self.enhanced_open)
    }

    /// Whether standard reads from `module` (`None`: a broadcast, read from
    /// [`LinkInfo::first_module`]) are suppressed by the open enhanced session. Only the module
    /// holding it is affected.
    pub fn standard_blocked(&self, module: Option<Module>) -> bool {
        let m = module.unwrap_or(self.first_module());
        self.enhanced_blocks_standard && self.enhanced_on() == Some(m)
    }
}

/// A module that answers OBD-II on the bus.
#[derive(Debug, Clone, Serialize)]
pub struct ModuleInfo {
    /// Its answer id, e.g. "7E9": how tools name it.
    pub id: String,
    /// Where requests to it go, e.g. "7E1".
    pub request: String,
    /// The name it reports (mode 09 item 0A); empty if it does not say.
    pub name: String,
    #[serde(skip)]
    pub module: Option<Module>,
}

/// One PID as read, or why it could not be.
pub type PidReading = (u8, Result<Reading, String>);

/// Which list of trouble codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CodeKind {
    /// Confirmed codes (mode 03); these light the MIL.
    Stored,
    /// Detected once, not yet confirmed (mode 07).
    Pending,
    /// Codes that only the ECU itself erases, after the monitor passes (mode 0A).
    Permanent,
}

impl CodeKind {
    pub const ALL: [CodeKind; 3] = [CodeKind::Stored, CodeKind::Pending, CodeKind::Permanent];

    pub fn service(self) -> u8 {
        match self {
            CodeKind::Stored => patina_obd::SVC_STORED_DTCS,
            CodeKind::Pending => patina_obd::SVC_PENDING_DTCS,
            CodeKind::Permanent => patina_obd::SVC_PERMANENT_DTCS,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            CodeKind::Stored => "stored",
            CodeKind::Pending => "pending",
            CodeKind::Permanent => "permanent",
        }
    }

    pub fn parse(s: &str) -> Option<CodeKind> {
        CodeKind::ALL.into_iter().find(|k| k.name() == s)
    }
}

/// An adapter kind that can be opened, or is planned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct AdapterInfo {
    /// The URI scheme that selects it (`slcan`, `tcp`...).
    pub scheme: &'static str,
    pub name: &'static str,
    /// Usable now; false for a planned one.
    pub available: bool,
    /// An example channel URI.
    pub example: &'static str,
}

/// One list of trouble codes as read, or why it could not be.
#[derive(Debug, Clone)]
pub struct CodeList {
    pub kind: CodeKind,
    pub codes: Result<Vec<Dtc>, String>,
}

/// What clearing the codes did.
#[derive(Debug, Clone)]
pub struct ClearReport {
    /// Stored and pending codes just before the clear.
    pub before: Vec<String>,
    /// All three lists just after.
    pub after: Vec<CodeList>,
    /// Readiness just after (monitors read "not ready" until they run again).
    pub readiness: Option<Readiness>,
}

/// The engine's diagnostics state: the registries filled from outside and the one link.
pub(crate) struct DiagState {
    adapters: Mutex<Registry>,
    vendors: Mutex<VendorRegistry>,
    /// The link to the vehicle. Held for the duration of each request (or short series).
    obd: Mutex<Option<Obd>>,
    /// Never held while waiting for the bus, so reading it never blocks. Lock order when
    /// several are held: obd, then vendors, then info; the session only with none held.
    info: Mutex<LinkInfo>,
}

impl Default for DiagState {
    fn default() -> Self {
        Self {
            adapters: Mutex::new(crate::host::registry()),
            vendors: Mutex::new(VendorRegistry::new()),
            obd: Mutex::new(None),
            info: Mutex::new(LinkInfo::default()),
        }
    }
}

/// The engine's diagnostic connection; from [`Engine::diagnostics`].
pub struct Diag<'a> {
    e: &'a Engine,
}

impl Engine {
    /// The diagnostic connection to a vehicle, shared by every client.
    pub fn diagnostics(&self) -> Diag<'_> {
        Diag { e: self }
    }
}

fn obd_err(e: patina_obd::Error) -> String {
    e.to_string()
}

const NOT_CONNECTED: &str = "no vehicle connected: connect_vehicle first";

impl Diag<'_> {
    fn st(&self) -> &DiagState {
        &self.e.diag
    }

    /// Add an adapter (replacing any with the same scheme), e.g. a simulator or a vendor's
    /// interface. The built-in ones (`slcan:`, `loopback:` …) are there from the start.
    pub fn register_adapter(&self, kind: AdapterKind) {
        lock(&self.st().adapters).register(kind);
    }

    /// Add a manufacturer's enhanced-diagnostics provider.
    pub fn register_vendor(&self, provider: Box<dyn VendorDiagnostics>) {
        lock(&self.st().vendors).register(provider);
    }

    /// The adapters that can be opened, and the planned ones.
    pub fn adapters(&self) -> Vec<AdapterInfo> {
        lock(&self.st().adapters)
            .kinds()
            .iter()
            .filter(|k| k.open_can.is_some() || k.open_j1850.is_some() || k.status == AdapterStatus::Planned)
            .map(|k| AdapterInfo { scheme: k.scheme, name: k.name, available: k.status == AdapterStatus::Available, example: k.example })
            .collect()
    }

    /// The registered vendors' labels.
    pub fn vendors(&self) -> Vec<&'static str> {
        lock(&self.st().vendors).providers().map(|p| p.vendor()).collect()
    }

    /// The connection's state. Never waits for the bus.
    pub fn status(&self) -> LinkInfo {
        lock(&self.st().info).clone()
    }

    pub(crate) fn record(&self, client: ClientId, action: DiagnosticAction, channel: &str, detail: &str, ok: bool) {
        // A client that has gone away still did it; record it as the engine's then.
        let mut s = self.e.session();
        if s.record_diagnostic(client, action, channel, detail, ok).is_err() {
            let _ = s.record_diagnostic(ClientId::ENGINE, action, channel, detail, ok);
        }
    }

    /// Open a channel to the vehicle: CAN, or J1850 when the URI's adapter reaches J1850 and not
    /// CAN (`vpw:`). The URI is used exactly as given; it must allow transmitting
    /// (`mode=normal`), since every OBD request is a frame on the bus. Connecting again with
    /// the same URI is a no-op; another URI is refused until disconnected.
    pub fn connect(&self, client: ClientId, uri: &str) -> Result<LinkInfo, String> {
        let uri = uri.trim();
        let mut obd = lock(&self.st().obd);
        {
            let info = lock(&self.st().info);
            if obd.is_some() {
                return if info.channel == uri { Ok(info.clone()) } else { Err(format!("already connected to {}; disconnect first", info.channel)) };
            }
        }
        let parsed = ChannelUri::parse(uri).map_err(|e| e.to_string())?;
        if parsed.can_config().map_err(|e| e.to_string())?.mode != CanMode::Normal {
            return Err(format!(
                "{uri} opens listen-only, but OBD requests transmit on the bus: add mode=normal \
                 (e.g. {uri}{}mode=normal)",
                if uri.contains('?') { "&" } else { "?" }
            ));
        }
        // A virtual vehicle answers on its image's link: the adapter says which.
        let j1850 = lock(&self.st().adapters).family(uri).map_err(|e| format!("cannot open {uri}: {e}"))? == NetworkFamily::J1850;
        let (o, adapter) = if j1850 {
            let ch = lock(&self.st().adapters).open_j1850(uri).map_err(|e| format!("cannot open {uri}: {e}"))?;
            let ci = ch.info();
            let adapter = format!("{} {}, {}", ci.adapter, ci.port, ci.settings).trim().to_string();
            (Obd::j1850(ch), adapter)
        } else {
            let ch = lock(&self.st().adapters).open_can(uri).map_err(|e| format!("cannot open {uri}: {e}"))?;
            let ci = ch.info();
            let adapter = format!("{} {}{}", ci.adapter, ci.port, if ci.settings.is_empty() { describe(&ch.config()) } else { format!(", {}", ci.settings) })
                .trim()
                .to_string();
            (Obd::new(ch), adapter)
        };
        let mode = o.addressing();
        *obd = Some(o);
        let info = {
            let mut info = lock(&self.st().info);
            let generation = info.generation + 1;
            *info = LinkInfo {
                addressing: mode.label(),
                mode,
                connected: true,
                channel: uri.to_string(),
                adapter: adapter.clone(),
                connected_by: Some(client.0),
                since_ms: system_ms(),
                generation,
                ..LinkInfo::default()
            };
            info.clone()
        };
        drop(obd);
        self.record(client, DiagnosticAction::Connect, uri, &adapter, true);
        Ok(info)
    }

    /// Take the adapter off the bus. An open enhanced session lapses on its own.
    pub fn disconnect(&self, client: ClientId) -> Result<(), String> {
        let mut obd = lock(&self.st().obd);
        let Some(mut o) = obd.take() else {
            return Err("no vehicle connected".into());
        };
        let closed = o.close();
        drop(o);
        let (channel, enhanced) = {
            let mut info = lock(&self.st().info);
            let was = (info.channel.clone(), info.enhanced_on());
            info.connected = false;
            info.enhanced_open = false;
            info.enhanced_module = None;
            info.enhanced_target = None;
            info.modules.clear();
            info.vendor_index = None;
            was
        };
        drop(obd);
        let mut detail = match closed {
            Ok(()) => "adapter off the bus".to_string(),
            Err(e) => format!("closed with an error: {e}"),
        };
        if let Some(m) = enhanced {
            detail.push_str(&format!("; the enhanced session on module {m} lapses on its own"));
        }
        self.record(client, DiagnosticAction::Disconnect, &channel, &detail, true);
        Ok(())
    }

    /// Run requests on the link, holding it for their duration, addressed to `module`
    /// (physically) or broadcast (`None`: every module hears them, the answer from 7E8 is read).
    pub fn with<T>(&self, module: Option<Module>, f: impl FnOnce(&mut Obd) -> Result<T, String>) -> Result<T, String> {
        self.not_busy()?;
        let mut obd = lock(&self.st().obd);
        let o = obd.as_mut().ok_or(NOT_CONNECTED)?;
        o.set_target(module);
        let r = f(o);
        o.set_target(None);
        r
    }

    fn not_busy(&self) -> Result<(), String> {
        match &lock(&self.st().info).busy {
            Some(b) => Err(format!("the connection is busy ({b}); try again when it is done")),
            None => Ok(()),
        }
    }

    /// Hold the CAN channel itself for a long exchange that is not OBD-II (a flash method's),
    /// marked busy with `what` so other requests are refused instead of waiting for minutes.
    /// `f` gets the channel and the connection's URI. Refused on J1850.
    pub(crate) fn hold_can<T>(&self, what: &str, f: impl FnOnce(&mut dyn patina_transport::CanChannel, &str) -> Result<T, String>) -> Result<T, String> {
        self.not_busy()?;
        let mut obd = lock(&self.st().obd);
        let o = obd.as_mut().ok_or(NOT_CONNECTED)?;
        o.set_target(None);
        let channel = {
            let mut info = lock(&self.st().info);
            if let Some(b) = &info.busy {
                return Err(format!("the connection is busy ({b})"));
            }
            info.busy = Some(what.to_string());
            info.channel.clone()
        };
        let r = match o.can_channel() {
            Some(ch) => f(ch, &channel),
            None => Err(format!("{channel} is J1850: flash methods talk CAN")),
        };
        lock(&self.st().info).busy = None;
        r
    }

    /// While [`Diag::hold_can`] runs: what it is doing now.
    pub(crate) fn set_busy(&self, what: &str) {
        let mut info = lock(&self.st().info);
        if info.busy.is_some() {
            info.busy = Some(what.to_string());
        }
    }

    /// The controller restarted (after a write): any enhanced session it had is gone.
    pub(crate) fn controller_restarted(&self) {
        let mut info = lock(&self.st().info);
        info.enhanced_open = false;
        info.enhanced_module = None;
        info.enhanced_target = None;
    }

    /// The modules that answer OBD-II, with the names they report. Broadcasts one request in
    /// the connection's addressing (11-bit at first); if no module answers, tries the other
    /// (29-bit), as a scan tool's protocol search does, and keeps the one the vehicle answers
    /// in. Then asks each module its name. Kept in [`LinkInfo::modules`].
    pub fn list_modules(&self) -> Result<Vec<ModuleInfo>, String> {
        let (found, mode) = self.with(None, |o| {
            let modules = o.detect_modules().map_err(obd_err)?;
            let found = modules
                .into_iter()
                .map(|m| {
                    o.set_target(Some(m));
                    let name = o.ecu_name().unwrap_or_default();
                    ModuleInfo { id: m.to_string(), request: m.request_text(), name, module: Some(m) }
                })
                .collect::<Vec<_>>();
            Ok((found, o.addressing()))
        })?;
        let mut info = lock(&self.st().info);
        info.modules = found.clone();
        info.mode = mode;
        info.addressing = mode.label();
        Ok(found)
    }

    /// The mode-01 PIDs the module reports as supported.
    pub fn supported_pids(&self, module: Option<Module>) -> Result<Vec<u8>, String> {
        self.with(module, |o| o.supported_pids().map_err(obd_err))
    }

    /// Read one mode-01 PID.
    pub fn read_pid(&self, module: Option<Module>, pid: u8) -> Result<Reading, String> {
        self.with(module, |o| o.read_pid(pid).map_err(obd_err))
    }

    /// Read mode-01 PIDs, each with its own result.
    pub fn read_pids(&self, module: Option<Module>, pids: &[u8]) -> Result<Vec<PidReading>, String> {
        self.with(module, |o| Ok(pids.iter().map(|&p| (p, o.read_pid(p).map_err(obd_err))).collect()))
    }

    /// Read trouble-code lists.
    pub fn read_codes(&self, module: Option<Module>, kinds: &[CodeKind]) -> Result<Vec<CodeList>, String> {
        self.with(module, |o| Ok(read_lists(o, kinds)))
    }

    pub fn freeze_frame(&self, module: Option<Module>, frame: u8) -> Result<FreezeFrame, String> {
        self.with(module, |o| o.freeze_frame(frame).map_err(obd_err))
    }

    pub fn readiness(&self, module: Option<Module>) -> Result<Readiness, String> {
        self.with(module, |o| o.readiness().map_err(obd_err))
    }

    pub fn vehicle_info(&self, module: Option<Module>) -> Result<VehicleInfo, String> {
        self.identity(module, true)
    }

    /// [`Diag::vehicle_info`], asking for the VIN only with `vin`.
    pub fn identity(&self, module: Option<Module>, vin: bool) -> Result<VehicleInfo, String> {
        self.with(module, |o| Ok(o.identity(vin)))
    }

    /// Open, on one module, the enhanced session of the first registered vendor that
    /// recognizes it. The requests are addressed to that module alone, never broadcast: a
    /// broadcast session switch would move every module out of its default session. This
    /// moves the module out of its default diagnostic session (on some ECUs its standard PIDs
    /// stop answering while it is held). One enhanced session at a time: opening it on
    /// another module is refused until it is closed. Returns the vendor's label.
    pub fn open_enhanced(&self, client: ClientId, module: Module) -> Result<String, String> {
        let mut obd = lock(&self.st().obd);
        let o = obd.as_mut().ok_or(NOT_CONNECTED)?;
        let channel = {
            let info = lock(&self.st().info);
            if let Some(on) = info.enhanced_on().filter(|&on| on != module) {
                return Err(format!(
                    "the enhanced session is open on module {on}: close_enhanced_session before \
                     opening it on {module}"
                ));
            }
            info.channel.clone()
        };
        let vendors = lock(&self.st().vendors);
        if vendors.is_empty() {
            return Err("no vendor enhanced-diagnostics provider is registered".into());
        }
        o.set_target(Some(module));
        let found = vendors.open(o);
        o.set_target(None);
        let result = match found.and_then(|i| vendors.get(i).map(|v| (i, v))) {
            Some((i, v)) => {
                let mut info = lock(&self.st().info);
                info.vendor = Some(v.vendor().to_string());
                info.vendor_index = Some(i);
                info.enhanced_open = true;
                info.enhanced_module = Some(module.to_string());
                info.enhanced_target = Some(module);
                info.enhanced_blocks_standard = v.session_blocks_standard();
                let detail = if v.session_blocks_standard() {
                    format!("{} on module {module}; its standard PIDs are suppressed while it is held", v.vendor())
                } else {
                    format!("{} on module {module}", v.vendor())
                };
                Ok((v.vendor().to_string(), detail))
            }
            None => {
                let tried: Vec<&str> = vendors.providers().map(|p| p.vendor()).collect();
                Err(format!(
                    "no registered vendor recognized module {module} (tried {}); it may have \
                     switched session while being probed and returns to its default session \
                     on its own",
                    tried.join(", ")
                ))
            }
        };
        drop(vendors);
        drop(obd);
        match result {
            Ok((vendor, detail)) => {
                self.record(client, DiagnosticAction::OpenEnhancedSession, &channel, &detail, true);
                Ok(vendor)
            }
            Err(e) => {
                self.record(client, DiagnosticAction::OpenEnhancedSession, &channel, &e, false);
                Err(e)
            }
        }
    }

    /// Read the open vendor session's enhanced parameters from the module it is open on
    /// (refreshing that session). Returns the vendor's label and the module.
    pub fn read_enhanced(&self) -> Result<(String, Module, Vec<EnhancedReading>), String> {
        let mut obd = lock(&self.st().obd);
        let o = obd.as_mut().ok_or(NOT_CONNECTED)?;
        let (index, module) = {
            let info = lock(&self.st().info);
            match (info.enhanced_on(), info.vendor_index) {
                (Some(m), Some(i)) => (i, m),
                _ => return Err("the enhanced session is not open: open_enhanced_session first".into()),
            }
        };
        let vendors = lock(&self.st().vendors);
        let v = vendors.get(index).ok_or("the vendor provider is gone")?;
        o.set_target(Some(module));
        let rows = v.read(o);
        o.set_target(None);
        Ok((v.vendor().to_string(), module, rows))
    }

    /// Stop holding the enhanced session; the module returns to its default session when it
    /// times out (a few seconds without enhanced requests).
    pub fn close_enhanced(&self, client: ClientId) -> Result<(), String> {
        let (channel, vendor, module) = {
            let mut info = lock(&self.st().info);
            let Some(m) = info.enhanced_on() else {
                return Err("the enhanced session is not open".into());
            };
            info.enhanced_open = false;
            info.enhanced_module = None;
            info.enhanced_target = None;
            (info.channel.clone(), info.vendor.clone().unwrap_or_default(), m)
        };
        self.record(
            client,
            DiagnosticAction::CloseEnhancedSession,
            &channel,
            &format!(
                "{vendor} on module {module}: no longer held; the module returns to its default \
                 session when it times out"
            ),
            true,
        );
        Ok(())
    }

    /// Clear one module's trouble codes (mode 04, addressed to that module only, never
    /// broadcast: a broadcast clear would erase every module's). This also erases its freeze
    /// frame and resets its readiness monitors to "not ready". With `expected`, its stored and
    /// pending codes are read first and nothing is cleared unless they are exactly those (in
    /// any order): the codes erased are the ones the caller was shown.
    pub fn clear_codes(&self, client: ClientId, module: Module, expected: Option<&[String]>) -> Result<ClearReport, String> {
        let mut obd = lock(&self.st().obd);
        let o = obd.as_mut().ok_or(NOT_CONNECTED)?;
        let channel = lock(&self.st().info).channel.clone();
        o.set_target(Some(module));
        let r = clear_on(o, module, expected);
        o.set_target(None);
        drop(obd);
        match r {
            Ok(r) => {
                let detail = if r.before.is_empty() {
                    format!("module {module}: no codes were set; freeze frame and readiness monitors reset")
                } else {
                    format!("module {module}: cleared {}; freeze frame and readiness monitors reset", r.before.join(", "))
                };
                self.record(client, DiagnosticAction::ClearCodes, &channel, &detail, true);
                Ok(r)
            }
            Err(ClearError::NotSent(e)) => Err(e),
            Err(ClearError::Refused(e)) => {
                self.record(client, DiagnosticAction::ClearCodes, &channel, &format!("module {module} refused: {e}"), false);
                Err(format!("module {module} did not clear its codes: {e}"))
            }
        }
    }
}

/// Why a clear did not happen: refused before anything was sent, or by the module.
enum ClearError {
    NotSent(String),
    Refused(String),
}

/// Clear on the addressed module: read its codes, check them, clear, read again.
fn clear_on(o: &mut Obd, module: Module, expected: Option<&[String]>) -> Result<ClearReport, ClearError> {
    let mut before = BTreeSet::new();
    for l in read_lists(o, &[CodeKind::Stored, CodeKind::Pending]) {
        let codes = l.codes.map_err(|e| ClearError::NotSent(format!("nothing cleared: cannot read module {module}'s {} codes first: {e}", l.kind.name())))?;
        before.extend(codes.into_iter().map(|d| d.code));
    }
    if let Some(exp) = expected {
        let exp: BTreeSet<String> = exp.iter().map(|c| c.trim().to_uppercase()).collect();
        if exp != before {
            let now: Vec<&String> = before.iter().collect();
            return Err(ClearError::NotSent(format!(
                "nothing cleared: module {module}'s stored and pending codes are now {now:?}, not \
                 the codes given; read them again and pass exactly those"
            )));
        }
    }
    o.clear_dtcs().map_err(|e| ClearError::Refused(obd_err(e)))?;
    Ok(ClearReport { before: before.into_iter().collect(), after: read_lists(o, &CodeKind::ALL), readiness: o.readiness().ok() })
}

fn read_lists(o: &mut Obd, kinds: &[CodeKind]) -> Vec<CodeList> {
    kinds.iter().map(|&kind| CodeList { kind, codes: o.read_dtcs(kind.service()).map_err(obd_err) }).collect()
}

// ---------------------------------------------------------------- MCP tools
//
// Catalogue entries are in `tools.rs`; these run them. Reading sends requests on the bus that
// the controller only answers (observe tier). Connecting and the vendor session change the
// connection or the controller's session (vehicle tier). Clearing codes erases data in the
// controller (write tier: destructive).

pub(crate) mod tool {
    use serde::Deserialize;
    use serde::de::DeserializeOwned;
    use serde_json::{Value, json};

    use patina_obd::{Module, Readiness, Reading, vendor::EnhancedReading};
    use patina_session::ClientId;

    use super::{CodeKind, CodeList};
    use crate::Engine;

    /// What clearing erases; a `clear_trouble_codes` call must name all of it.
    pub const ERASES: [&str; 3] = ["trouble_codes", "freeze_frame", "readiness_monitors"];

    fn parse<T: DeserializeOwned>(args: &Value) -> Result<T, String> {
        serde_json::from_value(args.clone()).map_err(|e| format!("invalid arguments: {e}"))
    }

    fn obj(properties: Value, required: &[&str]) -> Value {
        json!({ "type": "object", "properties": properties, "required": required, "additionalProperties": false })
    }

    /// A finite number, or null (JSON has no NaN).
    fn num(v: f64) -> Value {
        if v.is_finite() { json!((v * 1e6).round() / 1e6) } else { Value::Null }
    }

    fn reading(r: &Reading) -> Value {
        json!({
            "pid": format!("{:02X}", r.pid),
            "name": r.name,
            "value": num(r.value),
            "unit": r.unit,
            "raw": patina_core::hex::spaced(&r.raw),
        })
    }

    fn readiness(r: &Readiness) -> Value {
        json!({
            "mil_on": r.mil,
            "confirmed_codes": r.dtc_count,
            "monitors": r.monitors.iter().map(|m| json!({
                "name": m.name,
                "supported": m.supported,
                "ready": m.supported && m.complete,
            })).collect::<Vec<_>>(),
        })
    }

    fn enhanced(r: &EnhancedReading) -> Value {
        json!({
            "id": r.id,
            "name": r.name,
            "value": r.value.map_or(Value::Null, num),
            "unit": r.unit,
            "raw": patina_core::hex::spaced(&r.raw),
        })
    }

    fn code_lists(lib: &patina_defs::Library, lists: &[CodeList]) -> Value {
        let mut out = serde_json::Map::new();
        for l in lists {
            out.insert(
                l.kind.name().into(),
                match &l.codes {
                    Ok(codes) => json!(codes.iter().map(|d| json!({ "code": d.code, "description": lib.describe_dtc(&d.code) })).collect::<Vec<_>>()),
                    Err(e) => json!({ "error": e }),
                },
            );
        }
        Value::Object(out)
    }

    /// A PID: a JSON number, or a string in hex ("0x0C") or decimal.
    fn pid(v: &Value) -> Result<u8, String> {
        let n = match v {
            Value::Number(n) => n.as_u64(),
            Value::String(s) => {
                let s = s.trim();
                match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                    Some(h) => u64::from_str_radix(h, 16).ok(),
                    None => s.parse().ok(),
                }
            }
            _ => None,
        };
        n.and_then(|n| u8::try_from(n).ok()).ok_or_else(|| format!("not a PID (0-255 or \"0x..\"): {v}"))
    }

    /// The `module` argument: an answer or request id in hex ("7E9", "0x7E1").
    fn module(text: Option<&str>) -> Result<Option<Module>, String> {
        text.map(|t| Module::parse(t).ok_or_else(|| format!("not a module id (7E0-7EF, or 18DAF1xx / 18DAxxF1 on 29-bit vehicles; e.g. \"7E8\"): {t}")))
            .transpose()
    }

    /// The schema of an optional `module` argument.
    fn module_prop() -> Value {
        json!({
            "type": "string",
            "description": "Which module to ask, by its id from list_modules (e.g. \"7E9\", or \
                            \"18DAF118\" on a 29-bit vehicle; its request id works too). \
                            Default: a broadcast request, read from the first module (7E8, or \
                            18DAF110 on a 29-bit vehicle; usually the engine controller)."
        })
    }

    /// An object schema with an optional `module` added.
    fn with_module(mut schema: Value) -> Value {
        schema["properties"]["module"] = module_prop();
        schema
    }

    pub fn schema_module_only() -> Value {
        with_module(obj(json!({}), &[]))
    }

    // ------------------------------------------------------------ schemas

    pub fn schema_vehicle_info() -> Value {
        with_module(obj(
            json!({ "vin": { "type": "boolean", "description": "Ask for the VIN too (default true). With false it is never requested: use it when the answer will be shared." } }),
            &[],
        ))
    }

    pub fn schema_connect() -> Value {
        obj(
            json!({
                "channel": {
                    "type": "string",
                    "description": "Channel URI, used exactly as given. It must allow transmitting \
                                    (mode=normal): every OBD request is a frame on the bus. E.g. \
                                    slcan:COM5?bitrate=500k&mode=normal. diagnostics_status lists \
                                    the adapters."
                }
            }),
            &["channel"],
        )
    }

    pub fn schema_read_pids() -> Value {
        with_module(obj(
            json!({
                "pids": {
                    "type": "array",
                    "items": { "type": ["integer", "string"] },
                    "minItems": 1,
                    "maxItems": 64,
                    "description": "Mode-01 PIDs: numbers (12) or hex strings (\"0x0C\"). \
                                    read_supported_pids lists the ones the ECU has."
                }
            }),
            &["pids"],
        ))
    }

    pub fn schema_read_codes() -> Value {
        with_module(obj(
            json!({
                "kinds": {
                    "type": "array",
                    "items": { "enum": ["stored", "pending", "permanent"] },
                    "uniqueItems": true,
                    "description": "Which lists; default all three."
                }
            }),
            &[],
        ))
    }

    pub fn schema_freeze_frame() -> Value {
        with_module(obj(
            json!({ "frame": { "type": "integer", "minimum": 0, "maximum": 255, "description": "Frame number; default 0, the standard one." } }),
            &[],
        ))
    }

    pub fn schema_open_enhanced() -> Value {
        obj(
            json!({
                "module": {
                    "type": "string",
                    "description": "The one module to open it on, by its id from list_modules \
                                    (e.g. \"7E8\"). The session switch is addressed to it alone; \
                                    other modules stay in their default session."
                }
            }),
            &["module"],
        )
    }

    pub fn schema_clear() -> Value {
        obj(
            json!({
                "channel": {
                    "type": "string",
                    "description": "The connected channel URI (from diagnostics_status), so the \
                                    approval shows which vehicle is cleared."
                },
                "module": {
                    "type": "string",
                    "description": "The one module to clear, by its id from list_modules (e.g. \
                                    \"7E8\"). The request is addressed to it alone; other modules \
                                    keep their codes."
                },
                "codes": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Exactly the stored and pending codes that module reports now \
                                    (read_trouble_codes with the same module), e.g. [\"P0171\"]; [] when there are none. \
                                    Nothing is cleared if they differ. Permanent codes are not \
                                    cleared by this; the ECU erases them itself."
                },
                "erases": {
                    "type": "array",
                    "items": { "enum": ERASES },
                    "minItems": 3,
                    "uniqueItems": true,
                    "description": "Must name all three: trouble_codes, freeze_frame, \
                                    readiness_monitors — what the clear erases."
                }
            }),
            &["channel", "module", "codes", "erases"],
        )
    }

    // ------------------------------------------------------------ runs

    pub fn diagnostics_status(e: &Engine, _: ClientId, _: &Value) -> Result<Value, String> {
        let d = e.diagnostics();
        let info = d.status();
        Ok(json!({
            "connection": info,
            "adapters": d.adapters(),
            "vendors": d.vendors(),
            "flash_methods": e.flash().methods(),
        }))
    }

    pub fn connect_vehicle(e: &Engine, me: ClientId, args: &Value) -> Result<Value, String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct A {
            channel: String,
        }
        let a: A = parse(args)?;
        let info = e.diagnostics().connect(me, &a.channel)?;
        Ok(json!({ "connection": info }))
    }

    pub fn disconnect_vehicle(e: &Engine, me: ClientId, _: &Value) -> Result<Value, String> {
        e.diagnostics().disconnect(me)?;
        Ok(json!({ "connection": e.diagnostics().status() }))
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ModuleOnly {
        module: Option<String>,
    }

    pub fn list_modules(e: &Engine, _: ClientId, _: &Value) -> Result<Value, String> {
        let modules = e.diagnostics().list_modules()?;
        Ok(json!({
            "modules": modules,
            "note": "Name a module in the other diagnostic tools by its id. Which module sits at which \
                     address is the vehicle's; the names are what the modules report.",
        }))
    }

    pub fn read_supported_pids(e: &Engine, _: ClientId, args: &Value) -> Result<Value, String> {
        let a: ModuleOnly = parse(args)?;
        let pids = e.diagnostics().supported_pids(module(a.module.as_deref())?)?;
        Ok(json!({
            "pids": pids.iter().map(|&p| {
                let def = patina_obd::lookup(p);
                json!({ "pid": format!("{p:02X}"), "name": def.map(|d| d.name), "unit": def.map(|d| d.unit) })
            }).collect::<Vec<_>>(),
        }))
    }

    pub fn read_pids(e: &Engine, _: ClientId, args: &Value) -> Result<Value, String> {
        let list = args.get("pids").and_then(Value::as_array).ok_or("invalid arguments: pids is required")?;
        if args.as_object().is_some_and(|o| o.keys().any(|k| k != "pids" && k != "module")) {
            return Err("invalid arguments: only pids and module are accepted".into());
        }
        let m = module(args.get("module").and_then(Value::as_str))?;
        if list.is_empty() || list.len() > 64 {
            return Err("invalid arguments: give 1 to 64 PIDs".into());
        }
        let pids = list.iter().map(pid).collect::<Result<Vec<_>, _>>()?;
        let out = e.diagnostics().read_pids(m, &pids)?;
        Ok(json!({
            "readings": out.iter().map(|(p, r)| match r {
                Ok(r) => reading(r),
                Err(err) => json!({ "pid": format!("{p:02X}"), "error": err }),
            }).collect::<Vec<_>>(),
        }))
    }

    pub fn read_trouble_codes(e: &Engine, _: ClientId, args: &Value) -> Result<Value, String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct A {
            kinds: Option<Vec<String>>,
            module: Option<String>,
        }
        let a: A = parse(args)?;
        let kinds = match a.kinds {
            Some(k) if !k.is_empty() => {
                k.iter().map(|s| CodeKind::parse(s).ok_or_else(|| format!("unknown kind '{s}' (stored, pending, permanent)"))).collect::<Result<Vec<_>, _>>()?
            }
            _ => CodeKind::ALL.to_vec(),
        };
        Ok(code_lists(&e.library, &e.diagnostics().read_codes(module(a.module.as_deref())?, &kinds)?))
    }

    pub fn read_freeze_frame(e: &Engine, _: ClientId, args: &Value) -> Result<Value, String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct A {
            frame: Option<u8>,
            module: Option<String>,
        }
        let a: A = parse(args)?;
        let ff = e.diagnostics().freeze_frame(module(a.module.as_deref())?, a.frame.unwrap_or(0))?;
        Ok(json!({
            "frame": ff.frame,
            "captured_for": ff.dtc.map(|d| json!({ "description": e.library.describe_dtc(&d.code), "code": d.code })),
            "readings": ff.readings.iter().map(reading).collect::<Vec<_>>(),
        }))
    }

    pub fn read_readiness(e: &Engine, _: ClientId, args: &Value) -> Result<Value, String> {
        let a: ModuleOnly = parse(args)?;
        Ok(readiness(&e.diagnostics().readiness(module(a.module.as_deref())?)?))
    }

    pub fn read_vehicle_info(e: &Engine, _: ClientId, args: &Value) -> Result<Value, String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct A {
            module: Option<String>,
            vin: Option<bool>,
        }
        let a: A = parse(args)?;
        let vi = e.diagnostics().identity(module(a.module.as_deref())?, a.vin.unwrap_or(true))?;
        Ok(json!({ "vin": vi.vin, "calibration_ids": vi.cal_ids, "cvns": vi.cvns, "ecu_name": vi.ecu_name }))
    }

    pub fn open_enhanced_session(e: &Engine, me: ClientId, args: &Value) -> Result<Value, String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct A {
            module: String,
        }
        let a: A = parse(args)?;
        let m = module(Some(&a.module))?.ok_or("module is required")?;
        let vendor = e.diagnostics().open_enhanced(me, m)?;
        Ok(json!({ "vendor": vendor, "module": m.to_string(), "connection": e.diagnostics().status() }))
    }

    pub fn read_enhanced(e: &Engine, _: ClientId, _: &Value) -> Result<Value, String> {
        let (vendor, m, rows) = e.diagnostics().read_enhanced()?;
        Ok(json!({
            "vendor": vendor,
            "module": m.to_string(),
            "note": "Named parameters are decoded; the rest are raw bytes until they are identified.",
            "parameters": rows.iter().map(enhanced).collect::<Vec<_>>(),
        }))
    }

    pub fn close_enhanced_session(e: &Engine, me: ClientId, _: &Value) -> Result<Value, String> {
        e.diagnostics().close_enhanced(me)?;
        Ok(json!({ "connection": e.diagnostics().status() }))
    }

    pub fn clear_trouble_codes(e: &Engine, me: ClientId, args: &Value) -> Result<Value, String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct A {
            channel: String,
            module: String,
            codes: Vec<String>,
            erases: Vec<String>,
        }
        let a: A = parse(args)?;
        let d = e.diagnostics();
        let info = d.status();
        if !info.connected {
            return Err(super::NOT_CONNECTED.into());
        }
        if a.channel.trim() != info.channel {
            return Err(format!("nothing cleared: connected to {}, not {}", info.channel, a.channel));
        }
        if let Some(missing) = ERASES.iter().find(|x| !a.erases.iter().any(|y| y == *x)) {
            return Err(format!("nothing cleared: erases must name everything the clear erases ({}); missing {missing}", ERASES.join(", ")));
        }
        let m = module(Some(&a.module))?.ok_or("module is required")?;
        let r = d.clear_codes(me, m, Some(&a.codes))?;
        Ok(json!({
            "module": m.to_string(),
            "cleared": r.before,
            "codes_now": code_lists(&e.library, &r.after),
            "readiness_now": r.readiness.as_ref().map(readiness),
        }))
    }
}
