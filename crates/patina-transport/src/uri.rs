//! Channel URIs: `scheme:target?key=value&flag`.
//!
//! Examples: `slcan:COM5`, `slcan:/dev/ttyACM0?bitrate=500k&mode=listen`,
//! `slcan:COM7?bitrate=125k&mode=normal`.

use std::collections::BTreeMap;

use crate::{CanConfig, CanMode, Result, TransportError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelUri {
    pub scheme: String,
    pub target: String,
    pub params: BTreeMap<String, String>,
}

impl ChannelUri {
    pub fn parse(text: &str) -> Result<Self> {
        let (scheme, rest) = text.split_once(':').ok_or_else(|| TransportError::InvalidUri(format!("'{text}' has no scheme; expected e.g. slcan:COM5")))?;
        if scheme.is_empty() || !scheme.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(TransportError::InvalidUri(format!("bad scheme in '{text}'")));
        }
        let (target, query) = match rest.split_once('?') {
            Some((t, q)) => (t, q),
            None => (rest, ""),
        };
        let mut params = BTreeMap::new();
        for pair in query.split('&').filter(|p| !p.is_empty()) {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            params.insert(k.to_ascii_lowercase(), v.to_string());
        }
        Ok(Self { scheme: scheme.to_ascii_lowercase(), target: target.to_string(), params })
    }

    pub fn param(&self, key: &str) -> Option<&str> {
        self.params.get(key).map(String::as_str)
    }

    /// CAN settings from `bitrate=` (default 500k) and `mode=listen|normal` (default listen).
    pub fn can_config(&self) -> Result<CanConfig> {
        let bitrate = match self.param("bitrate") {
            Some(b) => parse_bitrate(b)?,
            None => 500_000,
        };
        let mode = match self.param("mode") {
            None | Some("listen") | Some("listen-only") | Some("silent") => CanMode::ListenOnly,
            Some("normal") | Some("active") => CanMode::Normal,
            Some(other) => {
                return Err(TransportError::InvalidUri(format!("mode '{other}': use listen or normal")));
            }
        };
        Ok(CanConfig { bitrate, mode })
    }
}

impl ChannelUri {
    /// A J1850 VPW configuration from the query: listen-only unless `mode=normal`, as for CAN
    /// (`bitrate` does not apply).
    pub fn j1850_config(&self) -> Result<crate::J1850Config> {
        let listen_only = self.can_config()?.mode == CanMode::ListenOnly;
        Ok(crate::J1850Config { variant: crate::J1850Variant::Vpw, high_speed: false, listen_only })
    }
}

/// `500000`, `500k`, `1M`, `33.3k` → bit/s.
pub fn parse_bitrate(text: &str) -> Result<u32> {
    let t = text.trim().to_ascii_lowercase();
    let (num, mult) = if let Some(n) = t.strip_suffix('k') {
        (n, 1_000.0)
    } else if let Some(n) = t.strip_suffix('m') {
        (n, 1_000_000.0)
    } else {
        (t.as_str(), 1.0)
    };
    let value: f64 = num.parse().map_err(|_| TransportError::InvalidUri(format!("bitrate '{text}'")))?;
    let bps = (value * mult).round();
    if !(1.0..=8_000_000.0).contains(&bps) {
        return Err(TransportError::InvalidUri(format!("bitrate '{text}' out of range")));
    }
    Ok(bps as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_windows_and_unix_targets() {
        let u = ChannelUri::parse("slcan:COM5?bitrate=125k&mode=normal").unwrap();
        assert_eq!(u.scheme, "slcan");
        assert_eq!(u.target, "COM5");
        assert_eq!(u.can_config().unwrap(), CanConfig::normal(125_000));

        let u = ChannelUri::parse("SLCAN:/dev/ttyACM0").unwrap();
        assert_eq!(u.scheme, "slcan");
        assert_eq!(u.target, "/dev/ttyACM0");
        assert_eq!(u.can_config().unwrap(), CanConfig::listen(500_000));
    }

    #[test]
    fn bitrates() {
        assert_eq!(parse_bitrate("500000").unwrap(), 500_000);
        assert_eq!(parse_bitrate("500k").unwrap(), 500_000);
        assert_eq!(parse_bitrate("1M").unwrap(), 1_000_000);
        assert_eq!(parse_bitrate("33.3k").unwrap(), 33_300);
        assert!(parse_bitrate("fast").is_err());
    }

    #[test]
    fn rejects_bad_input() {
        assert!(ChannelUri::parse("COM5").is_err());
        assert!(ChannelUri::parse("slcan:COM5?mode=loud").unwrap().can_config().is_err());
    }
}
