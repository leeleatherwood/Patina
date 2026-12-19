//! What the MCP tools share in reading their arguments: the argument object, addresses given
//! as numbers or hex text, and their schemas.

use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};

/// A tool's arguments, as its own struct.
pub fn parse<T: DeserializeOwned>(args: &Value) -> Result<T, String> {
    serde_json::from_value(args.clone()).map_err(|e| format!("invalid arguments: {e}"))
}

/// An address (or an id) given as a number or as hex text ("0x9b3c").
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Addr {
    Num(u64),
    Text(String),
}

impl Addr {
    pub fn get(&self) -> Result<u64, String> {
        match self {
            Addr::Num(n) => Ok(*n),
            Addr::Text(s) => {
                let t = s.trim();
                let (digits, radix) = match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                    Some(h) => (h, 16),
                    None => (t, 10),
                };
                u64::from_str_radix(&digits.replace('_', ""), radix).map_err(|_| format!("'{s}' is not an address"))
            }
        }
    }

    /// The value as a 32-bit address; refused if it does not fit.
    pub fn u32(&self) -> Result<u32, String> {
        let v = self.get()?;
        u32::try_from(v).map_err(|_| format!("{v:#x} does not fit in 32 bits"))
    }

    /// The value as 16 bits; refused if it does not fit.
    pub fn u16(&self) -> Result<u16, String> {
        let v = self.get()?;
        u16::try_from(v).map_err(|_| format!("{v:#x} does not fit in 16 bits"))
    }

    /// The value as a byte; refused if it does not fit.
    pub fn u8(&self) -> Result<u8, String> {
        let v = self.get()?;
        u8::try_from(v).map_err(|_| format!("{v:#x} does not fit in a byte"))
    }
}

/// A number as hex text, "0x9b3c".
pub fn hex(a: impl std::fmt::LowerHex) -> String {
    format!("{a:#x}")
}

/// `x` rounded to `places` decimals.
pub fn round(x: f64, places: i32) -> f64 {
    let k = 10f64.powi(places);
    (x * k).round() / k
}

/// Largest image the tools read.
const MAX_IMAGE: u64 = 16 << 20;

/// A controller image file's bytes: a file of at most 16 MiB.
pub fn image_bytes(path: impl AsRef<std::path::Path>) -> Result<Vec<u8>, String> {
    let p = path.as_ref();
    let meta = std::fs::metadata(p).map_err(|e| format!("{}: {e}", p.display()))?;
    if !meta.is_file() {
        return Err(format!("{} is not a file", p.display()));
    }
    if meta.len() > MAX_IMAGE {
        return Err(format!("{} is {} bytes; controller images here are at most 16 MiB", p.display(), meta.len()));
    }
    std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))
}

/// A controller image file ([`image_bytes`]).
pub fn load_image(path: &str) -> Result<patina_re::Image, String> {
    Ok(patina_re::Image::new(image_bytes(path)?))
}

/// A tool's input schema: an object of `properties`, `required` named, nothing else.
pub fn obj(properties: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": properties, "required": required, "additionalProperties": false })
}

/// The input schema of a tool without arguments.
pub fn no_args() -> Value {
    json!({ "type": "object", "properties": {}, "additionalProperties": false })
}

pub fn addr_schema(what: &str) -> Value {
    json!({ "description": format!("{what}: a number, or hex text such as \"0x9b3c\"."), "type": ["integer", "string"] })
}

pub fn image_schema() -> Value {
    json!({ "type": "string", "description": "Path of the controller image file (a whole flash image, e.g. a .bin read from the controller)." })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_too_wide_is_refused_not_truncated() {
        assert_eq!(Addr::Text("0x7e8".into()).u16(), Ok(0x7e8));
        assert!(Addr::Num(0x1_0000_07e8).u32().is_err());
        assert!(Addr::Text("0x107e8".into()).u16().is_err());
        assert!(Addr::Num(256).u8().is_err());
    }
}
