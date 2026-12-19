//! Numbers from TunerPro's axis labels and titles (its units text is read by
//! `patina_cal::import::units::infer`).

/// `Spark (Degrees)` → `Degrees`.
pub(crate) fn trailing_parens(s: &str) -> Option<String> {
    let t = s.trim().strip_suffix(')')?;
    let (_, inner) = t.rsplit_once('(')?;
    let inner = inner.trim();
    (!inner.is_empty()).then(|| inner.to_string())
}

/// Labels that are numbers: every one a number (a `%` allowed), or, for three or more, every
/// one holding exactly one number, rising or falling throughout (`Deg. 0`, `3`, `6`).
pub(crate) fn breakpoints(labels: &[String]) -> Option<Vec<f64>> {
    let strict: Option<Vec<f64>> = labels.iter().map(|l| l.trim().trim_end_matches('%').trim().parse::<f64>().ok()).collect();
    if strict.is_some() {
        return strict;
    }
    if labels.len() < 3 {
        return None;
    }
    let one: Option<Vec<f64>> = labels
        .iter()
        .map(|l| {
            let nums = numbers_in(l);
            (nums.len() == 1).then(|| nums[0])
        })
        .collect();
    let b = one?;
    let rising = b.windows(2).all(|w| w[1] > w[0]);
    let falling = b.windows(2).all(|w| w[1] < w[0]);
    (rising || falling).then_some(b)
}

fn numbers_in(s: &str) -> Vec<f64> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let b: Vec<char> = s.chars().collect();
    for (i, c) in b.iter().enumerate() {
        let starts_neg = *c == '-' && cur.is_empty() && b.get(i + 1).is_some_and(char::is_ascii_digit);
        if c.is_ascii_digit() || (*c == '.' && !cur.is_empty() && !cur.contains('.')) || starts_neg {
            cur.push(*c);
        } else if !cur.is_empty() {
            out.extend(cur.trim_end_matches('.').parse::<f64>().ok());
            cur.clear();
        }
    }
    if !cur.is_empty() {
        out.extend(cur.trim_end_matches('.').parse::<f64>().ok());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        let l = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(breakpoints(&l(&["0%", "10%", "50%"])), Some(vec![0.0, 10.0, 50.0]));
        assert_eq!(breakpoints(&l(&["Deg.  0", "3", "6"])), Some(vec![0.0, 3.0, 6.0]));
        assert_eq!(breakpoints(&l(&["Bank 1", "Bank 2"])), None);
        assert_eq!(breakpoints(&l(&["Park", "Reverse", "Neutral"])), None);
        assert_eq!(breakpoints(&l(&["-40", "-20", "0"])), Some(vec![-40.0, -20.0, 0.0]));
    }
}
