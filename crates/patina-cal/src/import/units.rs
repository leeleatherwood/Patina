//! The units lexicon the importers share: what a units text names (`RPM`, `Deg F (ECT)`,
//! `Time (ms)`, `Grams/Cyl`), read the same way for every format ([`infer`]), and an
//! equivalence ratio's scaling turned into lambda's ([`lambda_form`]).

use patina_core::Quantity;

use super::expr::Form;

/// A quantity and the Patina unit id, when not the quantity's canonical one.
pub type Unit = (Quantity, Option<&'static str>);

/// How a format's units text shows a bare symbol such as `ms` or `v`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Symbols {
    /// As the whole text only (`ms`).
    Whole,
    /// As the whole text, or in parentheses at its end (`ms`, `Time (ms)`).
    Named,
}

/// A unit and how every importer spells it: `words` anywhere in the text, `symbols` alone as
/// [`Symbols`] says.
#[derive(Debug, Clone, Copy)]
pub struct Term {
    pub unit: Unit,
    pub words: &'static [&'static str],
    pub symbols: &'static [&'static str],
}

/// Air-fuel ratio, as lambda in the `AFR` unit.
pub const AFR: Term = Term { unit: (Quantity::Lambda, Some("AFR")), words: &["afr"], symbols: &[] };
/// Lambda.
pub const LAMBDA: Term = Term { unit: (Quantity::Lambda, None), words: &["lambda"], symbols: &[] };
/// Degrees Fahrenheit.
pub const FAHRENHEIT: Term = Term { unit: (Quantity::Temperature, Some("degF")), words: &["°f", "fahrenheit"], symbols: &[] };
/// Degrees Celsius.
pub const CELSIUS: Term = Term { unit: (Quantity::Temperature, None), words: &["°c", "celsius"], symbols: &[] };
/// Engine speed in rpm.
pub const RPM: Term = Term { unit: (Quantity::EngineSpeed, None), words: &["rpm"], symbols: &[] };
/// Vehicle speed in miles per hour.
pub const MPH: Term = Term { unit: (Quantity::VehicleSpeed, Some("mph")), words: &["mph"], symbols: &[] };
/// Vehicle speed in km/h.
pub const KMH: Term = Term { unit: (Quantity::VehicleSpeed, None), words: &[], symbols: &["km/h"] };
/// Time in milliseconds.
pub const MILLISECONDS: Term = Term { unit: (Quantity::Time, None), words: &[], symbols: &["ms"] };
/// Time in seconds.
pub const SECONDS: Term = Term { unit: (Quantity::Time, Some("s")), words: &[], symbols: &["sec", "s"] };
/// Voltage in millivolts.
pub const MILLIVOLTS: Term = Term { unit: (Quantity::Voltage, Some("mV")), words: &[], symbols: &["mv"] };
/// Voltage in volts.
pub const VOLTS: Term = Term { unit: (Quantity::Voltage, None), words: &[], symbols: &["v"] };
/// A percentage.
pub const PERCENT: Term = Term { unit: (Quantity::Percent, None), words: &["%"], symbols: &[] };
/// Torque in pound-feet.
pub const LBFT: Term = Term { unit: (Quantity::Torque, Some("lbft")), words: &["lb-ft", "lbft"], symbols: &[] };
/// Torque in newton-metres.
pub const NM: Term = Term { unit: (Quantity::Torque, None), words: &[], symbols: &["nm"] };
/// A ratio.
pub const RATIO: Term = Term { unit: (Quantity::Ratio, None), words: &["ratio"], symbols: &[] };
/// A count (a gear, a number of things).
pub const COUNT: Term = Term { unit: (Quantity::Count, None), words: &["gear"], symbols: &[] };
/// A plain number: what a text names when nothing else matches.
pub const NUMBER: Unit = (Quantity::Number, None);

/// A units text, trimmed and in lower case, read the way its format shows symbols.
#[derive(Debug, Clone)]
pub struct UnitText {
    l: String,
    symbols: Symbols,
}

impl UnitText {
    /// `units` from a format that shows symbols as `symbols` says.
    pub fn new(units: &str, symbols: Symbols) -> Self {
        UnitText { l: units.trim().to_lowercase(), symbols }
    }

    /// The text, trimmed and in lower case.
    pub fn text(&self) -> &str {
        &self.l
    }

    /// One of `words` appears anywhere in it.
    pub fn has(&self, words: &[&str]) -> bool {
        words.iter().any(|w| self.l.contains(w))
    }

    /// It is one of `words`, whole.
    pub fn is(&self, words: &[&str]) -> bool {
        words.iter().any(|w| self.l == *w)
    }

    /// It is one of `words`, or ends with one in parentheses (`Time (ms)`).
    pub fn names(&self, words: &[&str]) -> bool {
        words.iter().any(|w| self.l == *w || self.l.ends_with(&format!("({w})")))
    }

    /// It names `term`: one of its words anywhere, or one of its symbols as the format shows them.
    pub fn spells(&self, term: &Term) -> bool {
        self.has(term.words)
            || match self.symbols {
                Symbols::Whole => self.is(term.symbols),
                Symbols::Named => self.names(term.symbols),
            }
    }

    /// It names degrees: `degree` in it, beginning with `deg`, or a `°`.
    pub fn degrees(&self) -> bool {
        self.l.contains("degree") || self.l.starts_with("deg") || self.l.contains('°')
    }
}

/// What a units text names.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Inferred {
    /// The quantity.
    pub quantity: Quantity,
    /// The Patina unit id, when not the quantity's canonical one.
    pub unit: Option<&'static str>,
    /// The values are an equivalence ratio (GM's commanded fuel): lambda's reciprocal, so the
    /// importer inverts their scaling ([`lambda_form`]).
    pub equivalence: bool,
}

impl From<Unit> for Inferred {
    fn from((quantity, unit): Unit) -> Self {
        Inferred { quantity, unit, equivalence: false }
    }
}

/// The quantity and unit a units text names, with what the item is (its title and category)
/// for what the text leaves open: degrees of spark timing or of something else, manifold or
/// other pressure. Most spellings count anywhere in the text; a bare symbol (`ms`, `v`) counts
/// alone or in parentheses at its end (`Time (ms)`). A rate (`/`, `^`) that is no named unit
/// (`Air/Fuel`, `g/s`, `km/h`) is a plain number.
pub fn infer(units: &str, context: &str) -> Inferred {
    let t = UnitText::new(units, Symbols::Named);
    let context = context.to_lowercase();
    if t.has(&["eq ratio", "equivalence"]) {
        return Inferred { quantity: Quantity::Lambda, unit: None, equivalence: true };
    }
    unit(&t, &context).into()
}

/// The unit `t` names, after an equivalence ratio.
fn unit(t: &UnitText, context: &str) -> Unit {
    let has = |w: &[&str]| t.has(w);
    if t.text().is_empty() {
        return NUMBER;
    }
    // Named first: these hold a `/` that is no rate.
    if t.spells(&LAMBDA) {
        return LAMBDA.unit;
    }
    if t.spells(&AFR) || has(&["air/fuel", "a/f"]) {
        return AFR.unit;
    }
    if t.spells(&FAHRENHEIT) || has(&["deg f", "degf"]) {
        return FAHRENHEIT.unit;
    }
    if t.spells(&CELSIUS) || has(&["deg c", "degc"]) {
        return CELSIUS.unit;
    }
    if has(&["kelvin/kpa", "k/kpa"]) {
        return (Quantity::VeMass, None);
    }
    if t.spells(&KMH) || has(&["km/h", "kph"]) || t.names(&["kmh"]) {
        return KMH.unit;
    }
    if has(&["grams/sec", "g/s", "gm/sec", "grams per second"]) {
        return (Quantity::AirFlow, None);
    }
    if has(&["mg/cyl"]) {
        return (Quantity::AirMass, None);
    }
    if has(&["grams/cyl", "g/cyl"]) {
        return (Quantity::AirMass, Some("g"));
    }
    if has(&["knock window"]) {
        return COUNT.unit;
    }
    // Any other rate (`mph/s`, `rpm/s`, `%/s`) is a plain number.
    if has(&["/", "^"]) {
        return NUMBER;
    }
    if t.spells(&RPM) {
        return RPM.unit;
    }
    if t.spells(&MPH) {
        return MPH.unit;
    }
    if has(&["kpa"]) {
        let manifold = has(&["map", "manifold"]) || (!has(&["baro"]) && context.contains(" map"));
        return (if manifold { Quantity::ManifoldPressure } else { Quantity::Pressure }, None);
    }
    if has(&["psi"]) {
        return (Quantity::Pressure, Some("psi"));
    }
    if t.spells(&LBFT) || has(&["ft-lb", "ft lb"]) {
        return LBFT.unit;
    }
    if t.spells(&NM) || has(&["n-m", "n·m"]) {
        return NM.unit;
    }
    if has(&["microsec", "µs", "usec"]) {
        return (Quantity::Time, Some("us"));
    }
    if has(&["millisec", "msec"]) || t.spells(&MILLISECONDS) {
        return MILLISECONDS.unit;
    }
    if has(&["second"]) || t.spells(&SECONDS) || t.names(&["secs"]) {
        return SECONDS.unit;
    }
    if t.spells(&MILLIVOLTS) || has(&["millivolt"]) {
        return MILLIVOLTS.unit;
    }
    if has(&["volt"]) || t.spells(&VOLTS) {
        return VOLTS.unit;
    }
    if has(&["tps", "throttle"]) {
        return (Quantity::ThrottleAngle, None);
    }
    if has(&["pedal"]) {
        return (Quantity::PedalPosition, None);
    }
    if has(&["%"]) && has(&["load"]) {
        return (Quantity::EngineLoad, None);
    }
    if t.spells(&PERCENT) || has(&["percent"]) {
        return PERCENT.unit;
    }
    if t.degrees() {
        let spark = ["spark", "timing", "ignition", "knock"].iter().any(|w| context.contains(w));
        let q = if !spark {
            Quantity::Angle
        } else if context.contains("retard") {
            Quantity::SparkRetard
        } else {
            Quantity::SparkAdvance
        };
        return (q, None);
    }
    if t.spells(&RATIO) || t.names(&[":1"]) || has(&["factor", "multiplier", "gain"]) {
        return RATIO.unit;
    }
    if t.spells(&COUNT) || has(&["count", "pulses", "steps", "cylinders"]) {
        return COUNT.unit;
    }
    NUMBER
}

/// An equivalence ratio's scaling as lambda's (lambda is its reciprocal), when it has no offset.
pub fn lambda_form(f: Form) -> Option<Form> {
    match f {
        Form::Linear { scale, offset } if offset == 0.0 && scale != 0.0 => Some(Form::Reciprocal { scale: tidy(1.0 / scale), offset: 0.0 }),
        Form::Reciprocal { scale, offset } if offset == 0.0 && scale != 0.0 => Some(Form::Linear { scale: tidy(1.0 / scale), offset: 0.0 }),
        _ => None,
    }
}

/// `v` to 12 significant digits, so a reciprocal of a decimal scale stays readable.
fn tidy(v: f64) -> f64 {
    if v == 0.0 || !v.is_finite() {
        return v;
    }
    let digits = 11 - v.abs().log10().floor() as i32;
    let f = 10f64.powi(digits);
    (v * f).round() / f
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_by_format() {
        let whole = UnitText::new(" Time (ms) ", Symbols::Whole);
        let named = UnitText::new("Time (ms)", Symbols::Named);
        assert_eq!(whole.text(), "time (ms)");
        assert!(!whole.spells(&MILLISECONDS));
        assert!(named.spells(&MILLISECONDS));
        assert!(UnitText::new("MS", Symbols::Whole).spells(&MILLISECONDS));
        assert!(UnitText::new("Deg F (ECT)", Symbols::Whole).degrees());
        assert!(UnitText::new("Air °F", Symbols::Named).spells(&FAHRENHEIT));
    }

    #[test]
    fn one_reading_for_every_format() {
        let q = |u: &str, c: &str| infer(u, c).quantity;
        assert_eq!(infer("Deg F", "").unit, Some("degF"));
        assert_eq!(q("degc", ""), Quantity::Temperature);
        assert_eq!(q("Time (ms)", ""), Quantity::Time);
        assert_eq!(q("Battery (V)", ""), Quantity::Voltage);
        assert_eq!(infer("(s)", "").unit, Some("s"));
        assert_eq!(q("kph", ""), Quantity::VehicleSpeed);
        assert_eq!(q("kmh", ""), Quantity::VehicleSpeed);
        assert_eq!(q("Air/Fuel", ""), Quantity::Lambda);
        assert_eq!(q("mph/s", ""), Quantity::Number);
        assert_eq!(q("% TPS", ""), Quantity::ThrottleAngle);
        assert_eq!(q("% load", ""), Quantity::EngineLoad);
        assert_eq!(q(":1", ""), Quantity::Ratio);
        assert_eq!(q("knock window", ""), Quantity::Count);
        assert!(infer("EQ Ratio", "").equivalence);
        assert_eq!(q("degrees", "Ignition Timing / Base"), Quantity::SparkAdvance);
        assert_eq!(q("degrees", "knock retard"), Quantity::SparkRetard);
        assert_eq!(q("degrees", "cam angle"), Quantity::Angle);
        // GM's spellings, as TunerPro XDFs have them.
        assert_eq!(q("RPM", ""), Quantity::EngineSpeed);
        assert_eq!(infer("Deg F (ECT)", "").unit, Some("degF"));
        assert_eq!(q("Grams/Cyl", ""), Quantity::AirMass);
        assert_eq!(q("Grams/sec", ""), Quantity::AirFlow);
        assert_eq!(q("MAP (kPa)", ""), Quantity::ManifoldPressure);
        assert_eq!(q("BARO (kPa)", ""), Quantity::Pressure);
        assert_eq!(q("Degrees", "b5913 - spark high-octane table spark"), Quantity::SparkAdvance);
        assert_eq!(q("Grams*Kelvin/kPa", ""), Quantity::VeMass);
        assert_eq!(infer("Microseconds", "").unit, Some("us"));
    }

    #[test]
    fn equivalence_ratio_is_lambda_reciprocal() {
        assert_eq!(lambda_form(Form::Linear { scale: 1.0 / 1024.0, offset: 0.0 }), Some(Form::Reciprocal { scale: 1024.0, offset: 0.0 }));
        assert_eq!(lambda_form(Form::Linear { scale: 0.5, offset: 1.0 }), None);
    }
}
