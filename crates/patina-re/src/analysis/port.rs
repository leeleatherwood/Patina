//! Carrying tables from one image to a related one.
//!
//! Two calibrations of one controller family share most of their layout but move tables
//! around, so a definition made for one image is a strong start for the other. Each table (its
//! values and stored axes) is placed in the other image by the best of:
//!
//! 1. **identical bytes** found once in the other image;
//! 2. **the same lookup**: in the first image the code looks the table up through a routine;
//!    in the other, a table of the same shape and element size is looked up with axes holding
//!    the same (or close) breakpoints, and its values follow the same pattern;
//! 3. **position**: tables keep their order, so between tables already placed the offset is
//!    known; the block near the predicted place that follows the same pattern.
//!
//! Every placement says which of these placed it and how well the values agree; the tables
//! not placed are reported, never guessed.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::{Image, analysis::maps};

/// A block of the first image to find in the other.
#[derive(Debug, Clone, Serialize)]
pub struct Block {
    pub at: u64,
    /// Values in the block.
    pub count: usize,
    /// Bytes per value.
    pub size: u8,
}

impl Block {
    pub fn len(&self) -> usize {
        self.count * self.size as usize
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}

/// A table of the first image: its values and its stored axes (in the table's x, y order).
#[derive(Debug, Clone, Serialize)]
pub struct Region {
    pub name: String,
    pub data: Block,
    pub axes: Vec<Block>,
}

/// Where a block went.
#[derive(Debug, Clone, Serialize)]
pub struct Placed {
    pub at: u64,
    /// Which way it was found.
    pub how: How,
    /// Correlation of the values with the first image's (1 for identical).
    pub agreement: f64,
}

/// The ways a block is found in the second image (the module notes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum How {
    /// Its bytes, unchanged, in one place only.
    #[serde(rename = "identical")]
    Identical,
    /// The block the same routine looks up.
    #[serde(rename = "same lookup")]
    SameLookup,
    /// Its place between the blocks already placed, the values best correlated.
    #[serde(rename = "position")]
    Position,
}

impl std::fmt::Display for How {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            How::Identical => "identical",
            How::SameLookup => "same lookup",
            How::Position => "position",
        })
    }
}

/// A table carried over: its values' new place and each axis's.
#[derive(Debug, Clone, Serialize)]
pub struct Ported {
    pub name: String,
    pub data: Option<Placed>,
    pub axes: Vec<Option<Placed>>,
}

impl Ported {
    /// Everything placed.
    pub fn complete(&self) -> bool {
        self.data.is_some() && self.axes.iter().all(Option::is_some)
    }
}

fn bytes<'a>(img: &'a Image, b: &Block) -> Option<&'a [u8]> {
    img.at(b.at, b.len())
}

fn values(img: &Image, at: u64, b: &Block) -> Option<Vec<f64>> {
    Some(img.values(at, b.count, b.size)?.into_iter().map(f64::from).collect())
}

/// Places in `img` where `needle` occurs (at most `max`).
fn occurrences(img: &Image, needle: &[u8], max: usize) -> Vec<u64> {
    if needle.is_empty() || needle.len() > img.len() {
        return Vec::new();
    }
    img.bytes.windows(needle.len()).enumerate().filter(|(_, w)| *w == needle).map(|(i, _)| img.base + i as u64).take(max).collect()
}

/// A block worth matching byte for byte: long enough and not one value repeated.
fn distinctive(b: &[u8]) -> bool {
    let mut v = b.to_vec();
    v.sort_unstable();
    v.dedup();
    b.len() >= 8 && v.len() >= 3
}

/// Pearson correlation of two equally long series; 1 when both are constant and equal.
pub fn correlation(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len().min(b.len()) as f64;
    if n < 2.0 {
        return 0.0;
    }
    let (ma, mb) = (a.iter().sum::<f64>() / n, b.iter().sum::<f64>() / n);
    let (mut sab, mut saa, mut sbb) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        sab += (x - ma) * (y - mb);
        saa += (x - ma) * (x - ma);
        sbb += (y - mb) * (y - mb);
    }
    if saa == 0.0 && sbb == 0.0 {
        return if a == b { 1.0 } else { 0.0 };
    }
    if saa == 0.0 || sbb == 0.0 {
        return 0.0;
    }
    sab / (saa * sbb).sqrt()
}

/// How alike two blocks are: correlation, lowered when their levels differ a lot.
fn agreement(a: &[f64], b: &[f64]) -> f64 {
    let range = |v: &[f64]| v.iter().fold(f64::MIN, |m, &x| m.max(x)) - v.iter().fold(f64::MAX, |m, &x| m.min(x));
    let span = range(a).max(range(b)).max(1.0);
    let mean_diff = a.iter().zip(b).map(|(x, y)| (x - y).abs()).sum::<f64>() / a.len().max(1) as f64;
    correlation(a, b) * (1.0 - (mean_diff / span).min(1.0) * 0.5)
}

/// Lowest agreement accepted for a placement that is not identical.
const MIN_AGREEMENT: f64 = 0.8;

/// Carry `regions` of image `a` over to image `b`.
pub fn port(a: &Image, b: &Image, regions: &[Region]) -> Vec<Ported> {
    let (_, maps_a) = maps::find(a);
    let (_, maps_b) = maps::find(b);
    let mut out: Vec<Ported> = regions.iter().map(|r| Ported { name: r.name.clone(), data: None, axes: vec![None; r.axes.len()] }).collect();

    // 1. Identical bytes, found once.
    place_identical(a, b, regions, &mut out);

    // Places already taken in `b`, by the place in `a` that went there.
    let mut taken = taken_places(regions, &out);

    // 2. The same lookup: a map of `b` with the same shape whose axes match and whose values
    // follow the same pattern, nearest its expected place; each map of `b` serves one table.
    let by_data_a: BTreeMap<u64, &maps::Map> = maps_a.iter().map(|m| (m.data, m)).collect();
    let pairs = lookup_pairs(a, b, regions, &out, &by_data_a, &maps_b, &taken);
    place_by_lookup(regions, &mut out, &mut taken, &by_data_a, &maps_b, pairs);
    swap_out_of_order(a, b, regions, &mut out, &mut taken);
    let mut placed_at = share_places(regions, &mut out);

    // 3. Position between blocks already placed.
    place_by_position(a, b, regions, &mut out, &mut taken, &mut placed_at);
    out
}

/// Step 1: each block whose distinctive bytes occur exactly once in `b` is placed there.
fn place_identical(a: &Image, b: &Image, regions: &[Region], out: &mut [Ported]) {
    let identical = |blk: &Block| -> Option<Placed> {
        let bs = bytes(a, blk)?;
        if !distinctive(bs) {
            return None;
        }
        match occurrences(b, bs, 2).as_slice() {
            [one] => Some(Placed { at: *one, how: How::Identical, agreement: 1.0 }),
            _ => None,
        }
    };
    for (r, p) in regions.iter().zip(out.iter_mut()) {
        p.data = identical(&r.data);
        for (ax, slot) in r.axes.iter().zip(p.axes.iter_mut()) {
            *slot = identical(ax);
        }
    }
}

/// The places of `b` taken so far, each with the place of `a` that went there.
fn taken_places(regions: &[Region], out: &[Ported]) -> BTreeMap<u64, u64> {
    let mut taken: BTreeMap<u64, u64> = BTreeMap::new();
    for (r, p) in regions.iter().zip(out) {
        if let Some(d) = &p.data {
            taken.insert(d.at, r.data.at);
        }
        for (ax, s) in r.axes.iter().zip(&p.axes) {
            if let Some(s) = s {
                taken.insert(s.at, ax.at);
            }
        }
    }
    taken
}

/// The placed blocks as (place in `a`, place in `b`), in `a`'s order.
fn anchors(taken: &BTreeMap<u64, u64>) -> Vec<(u64, u64)> {
    let mut v: Vec<(u64, u64)> = taken.iter().map(|(&b, &a)| (a, b)).collect();
    v.sort_unstable();
    v
}

/// Where `at` of `a` is expected in `b`, from the nearest placed blocks before and after.
fn predict(anchors: &[(u64, u64)], at: u64) -> Vec<i64> {
    let i = anchors.partition_point(|&(x, _)| x < at);
    anchors.get(i.saturating_sub(1)..(i + 1).min(anchors.len())).unwrap_or(&[]).iter().map(|&(x, y)| at as i64 + (y as i64 - x as i64)).collect()
}

/// How near `at` is to the nearest predicted place: 1 on it, 0 from 0x1000 away.
fn closeness(pred: &[i64], at: u64) -> f64 {
    pred.iter().map(|&p| 1.0 - ((p - at as i64).abs() as f64 / 0x1000 as f64).min(1.0)).fold(0.0, f64::max)
}

/// A map's shape: each axis's length and element size.
fn shape(m: &maps::Map) -> Vec<(usize, u8)> {
    m.axes.iter().map(|x| (x.values.len(), x.size)).collect::<Vec<_>>()
}

/// Whether `at` of `b` is free for the block at `from` of `a` (unused, or already its own).
fn free(at: u64, from: u64, taken: &BTreeMap<u64, u64>) -> bool {
    taken.get(&at).is_none_or(|&f| f == from)
}

/// Step 2's candidates: (score, region, map of `b`, value agreement) for every table not yet
/// complete and every map of `b` of its shape that fits it well enough, best first.
fn lookup_pairs(
    a: &Image,
    b: &Image,
    regions: &[Region],
    out: &[Ported],
    by_data_a: &BTreeMap<u64, &maps::Map>,
    maps_b: &[maps::Map],
    taken: &BTreeMap<u64, u64>,
) -> Vec<(f64, usize, usize, f64)> {
    let near_anchors = anchors(taken);
    // (score, region, map of b, value agreement)
    let mut pairs: Vec<(f64, usize, usize, f64)> = Vec::new();
    for (ri, (r, p)) in regions.iter().zip(out).enumerate() {
        if p.complete() {
            continue;
        }
        let Some(ma) = by_data_a.get(&r.data.at) else { continue };
        let Some(va) = values(a, r.data.at, &r.data) else { continue };
        let pred = predict(&near_anchors, r.data.at);
        for (bi, mb) in maps_b.iter().enumerate().filter(|(_, m)| shape(m) == shape(ma) && m.element == ma.element) {
            let Some(vb) = values(b, mb.data, &r.data) else { continue };
            let axes = ma
                .axes
                .iter()
                .zip(&mb.axes)
                .map(|(x, y)| {
                    let f = |r: &crate::Rising| r.values.iter().map(|&v| f64::from(v)).collect::<Vec<_>>();
                    agreement(&f(x), &f(y))
                })
                .fold(1.0f64, f64::min);
            let v = agreement(&va, &vb);
            let fit = 0.5 * v + 0.5 * axes;
            if fit >= MIN_AGREEMENT {
                pairs.push((fit + 0.3 * closeness(&pred, mb.data), ri, bi, v));
            }
        }
    }
    pairs.sort_by(|x, y| y.0.total_cmp(&x.0));
    pairs
}

/// Step 2's placements: best pair first, each table's values and then its axes go to the
/// map of `b` while those places are free.
fn place_by_lookup(
    regions: &[Region],
    out: &mut [Ported],
    taken: &mut BTreeMap<u64, u64>,
    by_data_a: &BTreeMap<u64, &maps::Map>,
    maps_b: &[maps::Map],
    pairs: Vec<(f64, usize, usize, f64)>,
) {
    for (score, ri, bi, v) in pairs {
        let (r, mb) = (&regions[ri], &maps_b[bi]);
        let ma = by_data_a[&r.data.at];
        let p = &mut out[ri];
        match &p.data {
            // Placed already (identical bytes): this lookup can still place its axes.
            Some(d) if d.at != mb.data => continue,
            Some(_) => {}
            None if !free(mb.data, r.data.at, taken) => continue,
            None => {
                p.data = Some(Placed { at: mb.data, how: How::SameLookup, agreement: v });
                taken.insert(mb.data, r.data.at);
            }
        }
        for (ax, slot) in r.axes.iter().zip(p.axes.iter_mut()) {
            if slot.is_some() {
                continue;
            }
            if let Some(k) = ma.axes.iter().position(|x| x.addr == ax.at) {
                let at = mb.axes[k].addr;
                if free(at, ax.at, taken) || ma.axes.len() == mb.axes.len() {
                    *slot = Some(Placed { at, how: How::SameLookup, agreement: score.min(1.0) });
                    taken.insert(at, ax.at);
                }
            }
        }
    }
}

/// How well the values at `at` of `b` agree with region `r`'s in `a` (0 if either is unreadable).
fn value_fit(a: &Image, b: &Image, r: &Region, at: u64) -> f64 {
    match (values(a, r.data.at, &r.data), values(b, at, &r.data)) {
        (Some(x), Some(y)) => agreement(&x, &y),
        _ => 0.0,
    }
}

/// Calibrations keep tables in order: two placed by lookup the wrong way round, that fit
/// as well either way (identical tables, say), are swapped.
fn swap_out_of_order(a: &Image, b: &Image, regions: &[Region], out: &mut [Ported], taken: &mut BTreeMap<u64, u64>) {
    let fit = |r: &Region, at: u64| value_fit(a, b, r, at);
    for _ in 0..regions.len() {
        let mut swapped = false;
        for i in 0..regions.len() {
            for j in 0..regions.len() {
                let (Some(di), Some(dj)) = (&out[i].data, &out[j].data) else { continue };
                if di.how != How::SameLookup || dj.how != How::SameLookup || regions[i].data.at >= regions[j].data.at || di.at <= dj.at {
                    continue;
                }
                let (bi, bj) = (di.at, dj.at);
                let now = fit(&regions[i], bi) + fit(&regions[j], bj);
                let then = fit(&regions[i], bj) + fit(&regions[j], bi);
                if then + 0.01 >= now && regions[i].axes.len() == regions[j].axes.len() {
                    let (pi, pj) = (out[i].clone(), out[j].clone());
                    out[i].data = pj.data.map(|mut d| {
                        d.agreement = fit(&regions[i], bj);
                        d
                    });
                    out[j].data = pi.data.map(|mut d| {
                        d.agreement = fit(&regions[j], bi);
                        d
                    });
                    out[i].axes = pj.axes;
                    out[j].axes = pi.axes;
                    taken.insert(bj, regions[i].data.at);
                    taken.insert(bi, regions[j].data.at);
                    swapped = true;
                }
            }
        }
        if !swapped {
            break;
        }
    }
}

/// Tables sharing a place in `a` share it in `b`; returns each place of `a` with where it went.
fn share_places(regions: &[Region], out: &mut [Ported]) -> BTreeMap<u64, Placed> {
    let mut placed_at: BTreeMap<u64, Placed> = BTreeMap::new();
    for (r, p) in regions.iter().zip(out.iter()) {
        if let Some(d) = &p.data {
            placed_at.entry(r.data.at).or_insert_with(|| d.clone());
        }
        for (ax, s) in r.axes.iter().zip(&p.axes) {
            if let Some(s) = s {
                placed_at.entry(ax.at).or_insert_with(|| s.clone());
            }
        }
    }
    for (r, p) in regions.iter().zip(out.iter_mut()) {
        if p.data.is_none() {
            p.data = placed_at.get(&r.data.at).cloned();
        }
        for (ax, slot) in r.axes.iter().zip(p.axes.iter_mut()) {
            if slot.is_none() {
                *slot = placed_at.get(&ax.at).cloned();
            }
        }
    }
    placed_at
}

/// Step 3: every block still not placed, in `a`'s order, goes where its values best follow
/// the pattern near its predicted place between blocks already placed.
fn place_by_position(a: &Image, b: &Image, regions: &[Region], out: &mut [Ported], taken: &mut BTreeMap<u64, u64>, placed_at: &mut BTreeMap<u64, Placed>) {
    let mut order: Vec<(usize, Option<usize>)> = Vec::new(); // (region, axis index or data)
    for (ri, r) in regions.iter().enumerate() {
        order.push((ri, None));
        for k in 0..r.axes.len() {
            order.push((ri, Some(k)));
        }
    }
    for (ri, which) in order {
        let r = &regions[ri];
        let blk = match which {
            None => &r.data,
            Some(k) => &r.axes[k],
        };
        let already = match which {
            None => out[ri].data.is_some(),
            Some(k) => out[ri].axes[k].is_some(),
        };
        if already {
            continue;
        }
        if let Some(pl) = placed_at.get(&blk.at).cloned() {
            match which {
                None => out[ri].data = Some(pl),
                Some(k) => out[ri].axes[k] = Some(pl),
            }
            continue;
        }
        if let Some(pl) = best_position(a, b, blk, taken) {
            taken.insert(pl.at, blk.at);
            placed_at.insert(blk.at, pl.clone());
            match which {
                None => out[ri].data = Some(pl),
                Some(k) => out[ri].axes[k] = Some(pl),
            }
        }
    }
}

/// The best place for `blk` within 0x200 of where it is predicted in `b`, if its values agree
/// well enough there (a block of one repeated value has nothing to recognise it by).
fn best_position(a: &Image, b: &Image, blk: &Block, taken: &BTreeMap<u64, u64>) -> Option<Placed> {
    let va = values(a, blk.at, blk)?;
    if va.iter().all(|&v| v == va[0]) {
        return None; // nothing to recognise it by
    }
    let pred = predict(&anchors(taken), blk.at);
    let mut best: Option<Placed> = None;
    for p in pred {
        for d in (-0x200..=0x200).step_by(blk.size as usize) {
            let at = p + d;
            if at < b.base as i64 || taken.get(&(at as u64)).is_some_and(|&f| f != blk.at) {
                continue;
            }
            let Some(vb) = values(b, at as u64, blk) else { continue };
            let g = agreement(&va, &vb) - (d.abs() as f64) / 0x2000 as f64;
            if g >= MIN_AGREEMENT && best.as_ref().is_none_or(|x| g > x.agreement) {
                best = Some(Placed { at: at as u64, how: How::Position, agreement: g });
            }
        }
    }
    best
}

/// The tables the code looks up, as regions to carry over (axes in the routine's order).
pub fn regions_of(found: &[maps::Map]) -> Vec<Region> {
    found
        .iter()
        .map(|m| {
            let size = m.element.unwrap_or(1);
            let count = m.axes.iter().map(|x| x.values.len()).product::<usize>().max(1);
            Region {
                name: format!("{:#x}", m.data),
                data: Block { at: m.data, count, size },
                axes: m.axes.iter().map(|x| Block { at: x.addr, count: x.values.len(), size: x.size }).collect(),
            }
        })
        .collect()
}
