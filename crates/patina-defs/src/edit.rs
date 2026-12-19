//! Editing a controller definition's TOML in place, comments and layout kept: what porting a
//! definition to another image changes (its name, its calibration's size, ID and note, each
//! table's place) and what a check leaves out (a table, the checksums).

use toml_edit::{Array, DocumentMut, InlineTable, Table, Value, value};

/// A controller definition's TOML, being edited.
pub struct ControllerToml {
    doc: DocumentMut,
}

/// One `[[calibration.table]]` entry.
pub struct TableEntry<'a> {
    t: &'a mut Table,
}

fn hex(v: u64) -> Value {
    format!("{v:#x}").parse().unwrap_or_else(|_| Value::from(v as i64))
}

impl ControllerToml {
    pub fn parse(text: &str) -> Result<Self, String> {
        let doc: DocumentMut = text.parse().map_err(|e| format!("controller TOML: {e}"))?;
        if !doc.get("calibration").is_some_and(|c| c.is_table()) {
            return Err("no [calibration] in the definition".into());
        }
        Ok(ControllerToml { doc })
    }

    fn calibration(&mut self) -> &mut Table {
        self.doc["calibration"].as_table_mut().expect("checked by parse")
    }

    pub fn set_name(&mut self, name: &str) {
        self.doc["name"] = value(name);
    }

    /// The calibration's image size, graded [W] with `note`.
    pub fn set_calibration(&mut self, size: u64, note: &str) {
        let cal = self.calibration();
        cal["size"] = value(size as i64);
        cal["evidence"] = value("W");
        cal["note"] = value(note);
    }

    /// The calibration ID: `text`, `len` bytes at `at` (the identity's `calibration_id` too),
    /// or none. The signature goes: it was the old image's.
    pub fn set_id(&mut self, id: Option<(u64, u64, &str)>) {
        let cal = self.calibration();
        match id {
            Some((at, len, text)) => {
                let mut t = InlineTable::new();
                t.insert("at", hex(at));
                t.insert("len", (len as i64).into());
                t.insert("known", Value::Array(Array::from_iter([text])));
                cal["id"] = value(t);
            }
            None => {
                cal.remove("id");
            }
        }
        cal.remove("signature");
        if let Some(t) = self.doc.get_mut("identity").and_then(|i| i.as_table_mut()) {
            match id {
                Some((_, _, text)) => t["calibration_id"] = value(text.trim()),
                None => {
                    t.remove("calibration_id");
                }
            }
        }
    }

    /// Keep the tables `keep` says to, editing each as it goes.
    pub fn retain_tables(&mut self, mut keep: impl FnMut(&mut TableEntry) -> bool) {
        if let Some(arr) = self.calibration().get_mut("table").and_then(|t| t.as_array_of_tables_mut()) {
            let kept: Vec<bool> = arr.iter_mut().map(|t| keep(&mut TableEntry { t })).collect();
            let mut i = 0;
            arr.retain(|_| {
                i += 1;
                kept[i - 1]
            });
        }
    }

    /// Without table `id`.
    pub fn drop_table(&mut self, id: &str) {
        self.retain_tables(|t| t.id() != id);
    }

    /// Without checksums.
    pub fn clear_checksums(&mut self) {
        self.calibration().remove("checksum");
    }
}

impl std::fmt::Display for ControllerToml {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.doc)
    }
}

impl TableEntry<'_> {
    /// The standard table it maps.
    pub fn id(&self) -> &str {
        self.t.get("table").and_then(|v| v.as_str()).unwrap_or("")
    }

    /// Where its values are.
    pub fn at(&self) -> Option<u64> {
        self.t.get("at").and_then(|v| v.as_integer()).map(|a| a as u64)
    }

    pub fn set_at(&mut self, at: u64) {
        self.t["at"] = value(hex(at));
    }

    /// Where axis `key` ("x" or "y") is stored, when it is.
    pub fn axis_at(&self, key: &str) -> Option<u64> {
        self.t.get(key).and_then(|v| v.as_inline_table()).and_then(|i| i.get("at")).and_then(|v| v.as_integer()).map(|a| a as u64)
    }

    pub fn set_axis_at(&mut self, key: &str, at: u64) {
        if let Some(inline) = self.t.get_mut(key).and_then(|v| v.as_inline_table_mut()) {
            inline.insert("at", hex(at));
        }
    }

    /// Graded [W], with `note`.
    pub fn set_note(&mut self, note: &str) {
        self.t["evidence"] = value("W");
        self.t["note"] = value(note);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEF: &str = r#"name = "Old"
# kept
[identity]
calibration_id = "OLD"

[calibration]
size = 1024
id = { at = 0x10, len = 3, known = ["OLD"] }
signature = { at = 0x20, bytes = "00" }

[[calibration.table]]
table = "a"
at = 0x100
x = { quantity = "engine_speed", at = 0x200, storage = "u8", count = 4 }

[[calibration.table]]
table = "b"
at = 0x300

[[calibration.checksum]]
algorithm = "sum32"
range = [0, 1024]
at = 0
"#;

    #[test]
    fn a_port_moves_tables_and_keeps_the_rest() {
        let mut c = ControllerToml::parse(DEF).unwrap();
        c.set_name("New");
        c.set_calibration(2048, "ported");
        c.set_id(Some((0x40, 3, "NEW")));
        c.retain_tables(|t| {
            if t.id() != "a" {
                return true;
            }
            assert_eq!((t.at(), t.axis_at("x"), t.axis_at("y")), (Some(0x100), Some(0x200), None));
            t.set_at(0x500);
            t.set_axis_at("x", 0x600);
            t.set_note("moved");
            true
        });
        c.drop_table("b");
        c.clear_checksums();
        let out = c.to_string();
        assert!(out.contains("# kept") && out.contains("name = \"New\"") && out.contains("calibration_id = \"NEW\""), "{out}");
        assert!(out.contains("at = 0x500") && out.contains("at = 0x600") && out.contains("size = 2048"), "{out}");
        assert!(!out.contains("table = \"b\"") && !out.contains("signature") && !out.contains("checksum"), "{out}");
    }
}
