//! Other tools' scaling expressions (RomRaider's `x*0.78125`, `1881.6/x`; TunerPro's
//! `X/256`, `(X*0.5)+40`): evaluated, then recognised as linear or reciprocal, the two forms a
//! Patina calibration map can store.

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Form {
    /// `value = raw × scale + offset`.
    Linear { scale: f64, offset: f64 },
    /// `value = scale / raw + offset`.
    Reciprocal { scale: f64, offset: f64 },
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
    x: f64,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.ws();
        self.s.get(self.i).copied()
    }

    fn eat(&mut self, c: u8) -> bool {
        if self.peek() == Some(c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn expr(&mut self) -> Option<f64> {
        let mut v = self.term()?;
        loop {
            if self.eat(b'+') {
                v += self.term()?;
            } else if self.eat(b'-') {
                v -= self.term()?;
            } else {
                return Some(v);
            }
        }
    }

    fn term(&mut self) -> Option<f64> {
        let mut v = self.power()?;
        loop {
            if self.eat(b'*') {
                v *= self.power()?;
            } else if self.eat(b'/') {
                v /= self.power()?;
            } else {
                return Some(v);
            }
        }
    }

    fn power(&mut self) -> Option<f64> {
        let base = self.unary()?;
        if self.eat(b'^') { Some(base.powf(self.power()?)) } else { Some(base) }
    }

    fn unary(&mut self) -> Option<f64> {
        if self.eat(b'-') {
            return Some(-self.unary()?);
        }
        if self.eat(b'+') {
            return self.unary();
        }
        self.primary()
    }

    fn primary(&mut self) -> Option<f64> {
        let c = self.peek()?;
        if c == b'(' {
            self.i += 1;
            let v = self.expr()?;
            return self.eat(b')').then_some(v);
        }
        if c.is_ascii_digit() || c == b'.' {
            let start = self.i;
            while self.i < self.s.len() && (self.s[self.i].is_ascii_digit() || self.s[self.i] == b'.') {
                self.i += 1;
            }
            // An exponent: 1e-3, 2.5E+4.
            if self.i < self.s.len() && matches!(self.s[self.i], b'e' | b'E') {
                let save = self.i;
                self.i += 1;
                if self.i < self.s.len() && matches!(self.s[self.i], b'+' | b'-') {
                    self.i += 1;
                }
                let digits = self.i;
                while self.i < self.s.len() && self.s[self.i].is_ascii_digit() {
                    self.i += 1;
                }
                if self.i == digits {
                    self.i = save;
                }
            }
            return std::str::from_utf8(&self.s[start..self.i]).ok()?.parse().ok();
        }
        if c.is_ascii_alphabetic() {
            let start = self.i;
            while self.i < self.s.len() && self.s[self.i].is_ascii_alphanumeric() {
                self.i += 1;
            }
            let word = std::str::from_utf8(&self.s[start..self.i]).ok()?.to_ascii_lowercase();
            if word == "x" {
                return Some(self.x);
            }
            if !self.eat(b'(') {
                return None;
            }
            let v = self.expr()?;
            if !self.eat(b')') {
                return None;
            }
            return match word.as_str() {
                "sqrt" => Some(v.sqrt()),
                "abs" => Some(v.abs()),
                _ => None,
            };
        }
        None
    }
}

/// The expression's value at `x`, if it parses.
pub fn eval(expr: &str, x: f64) -> Option<f64> {
    let mut p = Parser { s: expr.as_bytes(), i: 0, x };
    let v = p.expr()?;
    p.ws();
    (p.i == p.s.len()).then_some(v)
}

/// Rounded to 12 significant digits: what the definition wrote, without the noise of
/// evaluating it.
fn tidy(v: f64) -> f64 {
    if v == 0.0 || !v.is_finite() {
        return v;
    }
    let digits = 11 - v.abs().log10().floor() as i32;
    let f = 10f64.powi(digits);
    (v * f).round() / f
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

/// The calibration-map keys for a form: `scale`, `offset`, `reciprocal`, each only when it is
/// not the default.
pub fn keys(f: Form) -> Vec<String> {
    let (scale, offset, reciprocal) = match f {
        Form::Linear { scale, offset } => (scale, offset, false),
        Form::Reciprocal { scale, offset } => (scale, offset, true),
    };
    let mut v = Vec::new();
    if scale != 1.0 {
        v.push(format!("scale = {}", num(scale)));
    }
    if offset != 0.0 {
        v.push(format!("offset = {}", num(offset)));
    }
    if reciprocal {
        v.push("reciprocal = true".into());
    }
    v
}

/// A number as short as it reads, for TOML.
pub fn num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 { format!("{}", v as i64) } else { format!("{v}") }
}

/// Which form `expr` has, checked at several points.
pub fn classify(expr: &str) -> Result<Form, String> {
    let f = |x: f64| eval(expr, x);
    let bad = || format!("scaling '{expr}' is neither linear nor reciprocal");
    // The slope over a long run: a large offset leaves less noise in it.
    if let (Some(f0), Some(fk)) = (f(0.0), f(4096.0)) {
        let (scale, offset) = ((fk - f0) / 4096.0, f0);
        if scale != 0.0 && scale.is_finite() && [2.0, 3.0, 10.0, 255.0, 4096.0].iter().all(|x| f(*x).is_some_and(|v| close(v, scale * x + offset))) {
            return Ok(Form::Linear { scale: tidy(scale), offset: tidy(offset) });
        }
    }
    let (f1, f2) = (f(1.0).ok_or_else(bad)?, f(2.0).ok_or_else(bad)?);
    let scale = 2.0 * (f1 - f2);
    let offset = f1 - scale;
    if scale != 0.0 && scale.is_finite() && [3.0, 7.0, 100.0, 255.0].iter().all(|x| f(*x).is_some_and(|v| close(v, scale / x + offset))) {
        return Ok(Form::Reciprocal { scale: tidy(scale), offset: tidy(offset) });
    }
    Err(bad())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forms() {
        assert_eq!(classify("x*0.78125"), Ok(Form::Linear { scale: 0.78125, offset: 0.0 }));
        assert_eq!(classify("(x-128)*0.5"), Ok(Form::Linear { scale: 0.5, offset: -64.0 }));
        assert_eq!(classify("100-(x*0.390625)"), Ok(Form::Linear { scale: -0.390625, offset: 100.0 }));
        assert_eq!(classify("x*0.073756-2416.836136"), Ok(Form::Linear { scale: 0.073756, offset: -2416.836136 }));
        assert_eq!(classify("(x-50)*1.8+32"), Ok(Form::Linear { scale: 1.8, offset: -58.0 }));
        assert_eq!(classify("1881.6/x"), Ok(Form::Reciprocal { scale: 1881.6, offset: 0.0 }));
        assert_eq!(classify("X"), Ok(Form::Linear { scale: 1.0, offset: 0.0 }));
        assert!(classify("sqrt(x*1280000)").is_err());
        assert!(classify("x*").is_err());
        assert!(classify("0*x").is_err());
        assert_eq!(eval("2^3+1e1", 0.0), Some(18.0));
    }
}
