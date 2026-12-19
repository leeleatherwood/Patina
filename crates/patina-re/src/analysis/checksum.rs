//! Checksums that hold on an image, found from the stored values alone.
//!
//! A checksum is a value computed over a range and stored somewhere; on an unmodified image it
//! holds. Searching every range and location directly is far too slow, but the common kinds
//! have shortcuts:
//!
//! - **sum and exclusive-or pair over the whole image** (RomRaider's "std"): both words are left
//!   out of both sums, so the stored sum equals the exclusive-or of the whole image, and the
//!   sum of every other word equals the stored sum;
//! - **sum and exclusive-or pair over a range, stored just before it** (RomRaider's "alt"): with
//!   running sums, the end of each candidate range is found by lookup;
//! - **a pair from a start word to the end of the image, leaving out one word, with two 16-bit
//!   sums** (RomRaider's "alt2"): the word left out is where the 16-bit sums meet (from the start
//!   to it, stored at the start; from it to the end, stored in it), found as a word that holds
//!   the 16-bit sum of what follows it; for each start the stored sum must equal the range's
//!   exclusive-or, found by lookup.
//!
//! Results are words in the image's (big-endian) order. A match by chance is possible for
//! short ranges, so each says how it was found and is only a lead until a build passes the
//! checks with it.

use std::collections::HashMap;

use serde::Serialize;

use crate::Image;

/// A checksum found to hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Found {
    /// What it is.
    pub kind: Kind,
    /// Range covered, end exclusive.
    pub start: u64,
    pub end: u64,
    /// Where the 32-bit sum is stored.
    pub sum_at: u64,
    /// Where the 32-bit exclusive-or is stored.
    pub xor_at: u64,
    /// A split pair: the word the 32-bit pair leaves out, where the 16-bit sums meet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub split: Option<u64>,
    pub how: String,
}

/// The kinds of checksum found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Kind {
    /// A 32-bit sum and a 32-bit exclusive-or over the same range (RomRaider's "std" and
    /// "alt").
    #[serde(rename = "sum32+xor32")]
    Pair,
    /// That pair, leaving out one word where two 16-bit sums meet (RomRaider's "alt2").
    #[serde(rename = "sum32+xor32+sum16x2")]
    SplitPair,
}

/// Every sum-and-exclusive-or pair that holds.
pub fn find(image: &Image) -> Vec<Found> {
    let n = image.len() / 4;
    let w: Vec<u32> = (0..n).map(|i| image.u32(image.base + 4 * i as u64).unwrap_or(0)).collect();
    let addr = |i: usize| image.base + 4 * i as u64;
    let mut out = Vec::new();

    // Whole image, both stored words left out of both.
    let total: u32 = w.iter().fold(0u32, |a, &x| a.wrapping_add(x));
    let xor: u32 = w.iter().fold(0, |a, &x| a ^ x);
    for (i, &s) in w.iter().enumerate() {
        if s != xor || s == 0 {
            continue;
        }
        let near = i.saturating_sub(4)..(i + 5).min(n);
        for (j, &other) in w.iter().enumerate().take(near.end).skip(near.start) {
            if j != i && total.wrapping_sub(s).wrapping_sub(other) == s {
                out.push(Found {
                    kind: Kind::Pair,
                    start: image.base,
                    end: addr(n),
                    sum_at: addr(i),
                    xor_at: addr(j),
                    split: None,
                    how: "whole image, both stored words left out (the stored sum equals the \
                          exclusive-or of the image)"
                        .into(),
                });
            }
        }
    }

    // Ranges with the pair stored in the two words before them (either order).
    let mut pre = vec![0u32; n + 1];
    let mut px = vec![0u32; n + 1];
    for i in 0..n {
        pre[i + 1] = pre[i].wrapping_add(w[i]);
        px[i + 1] = px[i] ^ w[i];
    }
    let mut ends: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    for j in 0..=n {
        ends.entry((pre[j], px[j])).or_default().push(j);
    }
    for i in 2..n {
        for (s_at, x_at) in [(i - 2, i - 1), (i - 1, i - 2)] {
            let (s, x) = (w[s_at], w[x_at]);
            if s == 0 || s == u32::MAX || x == 0 || x == u32::MAX || s == x {
                continue;
            }
            let Some(js) = ends.get(&(pre[i].wrapping_add(s), px[i] ^ x)) else { continue };
            // The shortest range at least 16 words long.
            // A range of a few repeated words matches by chance; real ones hold varied data.
            let varied = |j: usize| {
                let mut d: Vec<u32> = w[i..j].to_vec();
                d.sort_unstable();
                d.dedup();
                d.len() >= 8
            };
            if let Some(&j) = js.iter().find(|&&j| j >= i + 16 && varied(j)) {
                out.push(Found {
                    kind: Kind::Pair,
                    start: addr(i),
                    end: addr(j),
                    sum_at: addr(s_at),
                    xor_at: addr(x_at),
                    split: None,
                    how: "range starting right after its stored sum and exclusive-or".into(),
                });
            }
        }
    }
    out.extend(split_pair(image, &w, &pre, &px));
    out
}

/// The third kind in the module notes. `w` are the image's words, `pre`/`px` their running
/// sum and exclusive-or. The word left out is where the two 16-bit sums meet, the second stored
/// in it: so only words whose first half is the 16-bit sum of everything after it are tried.
fn split_pair(image: &Image, w: &[u32], pre: &[u32], px: &[u32]) -> Vec<Found> {
    let n = w.len();
    let h16 = |byte: usize| image.u16(image.base + byte as u64).unwrap_or(0);
    // after[b]: the 16-bit sum of the halfwords from byte b to the end.
    let mut after = vec![0u16; 2 * n + 1];
    for h in (0..2 * n).rev() {
        after[h] = after[h + 1].wrapping_add(h16(2 * h));
    }
    let splits: Vec<usize> = (2..n.saturating_sub(1))
        .filter(|&k| {
            let v = h16(4 * k);
            v != 0 && v != u16::MAX && v == after[2 * k + 1]
        })
        .collect();
    let mut at: HashMap<u32, Vec<usize>> = HashMap::new();
    for (i, &v) in w.iter().enumerate() {
        if v != 0 && v != u32::MAX {
            at.entry(v).or_default().push(i);
        }
    }
    let mut out = Vec::new();
    for k in splits {
        let split = 4 * k;
        for s in 1..k {
            // The 32-bit pair covers the words after the start word, the split word left out.
            let sum = pre[n].wrapping_sub(pre[s + 1]).wrapping_sub(w[k]);
            let xor = px[n] ^ px[s + 1] ^ w[k];
            let Some(cands) = at.get(&xor) else { continue };
            for &i in cands.iter().filter(|&&i| i > s && i != k) {
                for j in i.saturating_sub(4)..(i + 5).min(n) {
                    if j == i || j == k || j <= s || sum.wrapping_sub(w[i]).wrapping_sub(w[j]) != w[i] {
                        continue;
                    }
                    let start = 4 * s;
                    let first = (start + 2..split).step_by(2).fold(0u16, |acc, b| acc.wrapping_add(h16(b))) == h16(start);
                    out.push(Found {
                        kind: Kind::SplitPair,
                        start: image.base + start as u64,
                        end: image.base + 4 * n as u64,
                        sum_at: image.base + 4 * i as u64,
                        xor_at: image.base + 4 * j as u64,
                        split: Some(image.base + split as u64),
                        how: format!(
                            "from the start word to the end, the word at {:#x} left out; 16-bit sum from the start to \
                             there, stored at the start: {}; 16-bit sum after it, stored in it: holds",
                            image.base + split as u64,
                            if first { "holds" } else { "does not hold" },
                        ),
                    });
                }
            }
        }
    }
    out
}
