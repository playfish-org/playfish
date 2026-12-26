// apps/playfish-server/src/fingerprint.rs
// Playfish: https://playfish.org
// Copyright (c) 2026 Michael Mattsson <michael@playfish.org>. All rights reserved.
//
// Sound fingerprints for finding shared theme tunes and credits between episodes.

//! Sound fingerprints, for finding what two episodes share (the theme tune, the credits music).
//! Each tenth of a second becomes 32 bits: whether the loudness difference between neighbouring
//! frequency bands grew or shrank since the last frame (Haitsma and Kalker's method). Two
//! stretches of sound match when their bits mostly agree.

/// Samples per second the sound is decoded at.
pub const RATE: usize = 8000;
/// Seconds per fingerprint frame.
pub const HOP_SECONDS: f64 = 0.1;
const HOP: usize = 800;
const FRAME: usize = 2048;
const BANDS: usize = 33;

/// 32-bit fingerprints, one per tenth of a second, of mono 16-bit samples at RATE.
pub fn fingerprint(samples: &[i16]) -> Vec<u32> {
    if samples.len() < FRAME {
        return vec![];
    }
    let window: Vec<f32> = (0..FRAME).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / FRAME as f32).cos()).collect();
    // Band edges, spaced evenly on a log scale from 300 to 3000 Hz, as FFT bins.
    let edges: Vec<usize> = (0..=BANDS)
        .map(|b| {
            let hz = 300.0 * (3000.0f64 / 300.0).powf(b as f64 / BANDS as f64);
            ((hz * FRAME as f64 / RATE as f64).round() as usize).min(FRAME / 2)
        })
        .collect();
    let mut prev: Option<[f32; BANDS]> = None;
    let mut out = Vec::with_capacity(samples.len() / HOP);
    let mut re = vec![0f32; FRAME];
    let mut im = vec![0f32; FRAME];
    let mut start = 0;
    while start + FRAME <= samples.len() {
        for i in 0..FRAME {
            re[i] = samples[start + i] as f32 * window[i];
            im[i] = 0.0;
        }
        fft(&mut re, &mut im);
        let mut energy = [0f32; BANDS];
        for (b, e) in energy.iter_mut().enumerate() {
            *e = (edges[b]..edges[b + 1].max(edges[b] + 1)).map(|k| re[k] * re[k] + im[k] * im[k]).sum();
        }
        if let Some(p) = prev {
            let mut bits = 0u32;
            for m in 0..32 {
                let d = (energy[m] - energy[m + 1]) - (p[m] - p[m + 1]);
                if d > 0.0 {
                    bits |= 1 << m;
                }
            }
            out.push(bits);
        }
        prev = Some(energy);
        start += HOP;
    }
    out
}

/// An in-place radix-2 FFT (the length is a power of two).
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let angle = -2.0 * std::f32::consts::PI / len as f32;
        let (wr, wi) = (angle.cos(), angle.sin());
        let mut i = 0;
        while i < n {
            let (mut cr, mut ci) = (1.0f32, 0.0f32);
            for k in 0..len / 2 {
                let (a, b) = (i + k, i + k + len / 2);
                let tr = re[b] * cr - im[b] * ci;
                let ti = re[b] * ci + im[b] * cr;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let next = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = next;
            }
            i += len;
        }
        len <<= 1;
    }
}

/// (Kept for its tests: the single longest stretch, which `shared_span` builds on.)
#[cfg(test)]
/// The longest stretch two fingerprints share: (start in a, start in b, length), in frames.
/// Frames match when at most `MAX_BITS` of their 32 bits differ; short gaps (a word over the
/// music) don't end a stretch, but most of a stretch's frames have to match.
pub fn longest_shared(a: &[u32], b: &[u32]) -> Option<(usize, usize, usize)> {
    const MAX_BITS: u32 = 8;
    const MAX_GAP: usize = 5;
    /// At least this share of a stretch's frames match (in tenths).
    const DENSITY: usize = 6;
    let mut best: Option<(usize, usize, usize)> = None;
    let (la, lb) = (a.len() as isize, b.len() as isize);
    // Offset d: frame i of a lines up with frame i - d of b.
    for d in -(lb - 1)..la {
        let from = d.max(0) as usize;
        let to = (la.min(lb + d)) as usize;
        if to <= from || best.is_some_and(|(_, _, l)| to - from <= l) {
            continue;
        }
        let (mut run_start, mut last_match, mut in_run, mut matches) = (0usize, 0usize, false, 0usize);
        for i in from..to {
            let j = (i as isize - d) as usize;
            if (a[i] ^ b[j]).count_ones() <= MAX_BITS {
                if !in_run || i - last_match > MAX_GAP {
                    run_start = i;
                    in_run = true;
                    matches = 0;
                }
                last_match = i;
                matches += 1;
                let len = last_match - run_start + 1;
                if matches * 10 >= len * DENSITY && best.is_none_or(|(_, _, l)| len > l) {
                    best = Some((run_start, (run_start as isize - d) as usize, len));
                }
            }
        }
    }
    best
}

/// What two fingerprints share as one span: the shared pieces of at least `min_piece` frames,
/// joined when they come in the same order in both and lie within `max_gap` frames of each
/// other (an intro whose middle changes from episode to episode still makes one span).
/// (start in a, start in b, length in a), the span with the most shared sound.
pub fn shared_span(a: &[u32], b: &[u32], min_piece: usize, max_gap: usize) -> Option<(usize, usize, usize)> {
    let mut pieces = shared_pieces(a, b, min_piece);
    // Longest first; keep those that don't overlap one already kept.
    pieces.sort_by(|x, y| y.2.cmp(&x.2));
    let mut kept: Vec<(usize, usize, usize)> = vec![];
    for p in pieces {
        let overlaps = |q: &(usize, usize, usize)| p.0 < q.0 + q.2 && q.0 < p.0 + p.2 || p.1 < q.1 + q.2 && q.1 < p.1 + p.2;
        if !kept.iter().any(overlaps) {
            kept.push(p);
        }
    }
    kept.sort_by_key(|p| p.0);
    // Chains of pieces in order in both, close together.
    let mut best: Option<((usize, usize, usize), usize)> = None;
    let mut i = 0;
    while i < kept.len() {
        let (first, mut last, mut shared) = (kept[i], kept[i], kept[i].2);
        let mut j = i + 1;
        while j < kept.len() {
            let n = kept[j];
            let (gap_a, ahead_b) = (n.0.saturating_sub(last.0 + last.2), n.1 >= last.1 + last.2);
            if gap_a > max_gap || !ahead_b || n.1 - (last.1 + last.2) > max_gap {
                break;
            }
            shared += n.2;
            last = n;
            j += 1;
        }
        let span = (first.0, first.1, last.0 + last.2 - first.0);
        if best.is_none_or(|(_, s)| shared > s) {
            best = Some((span, shared));
        }
        i = j;
    }
    best.map(|(span, _)| span)
}

/// Every stretch of at least `min` frames the two share, at every offset.
fn shared_pieces(a: &[u32], b: &[u32], min: usize) -> Vec<(usize, usize, usize)> {
    const MAX_BITS: u32 = 8;
    const MAX_GAP: usize = 5;
    const DENSITY: usize = 6;
    let mut out = vec![];
    let (la, lb) = (a.len() as isize, b.len() as isize);
    for d in -(lb - 1)..la {
        let from = d.max(0) as usize;
        let to = (la.min(lb + d)) as usize;
        if to <= from + min {
            continue;
        }
        let (mut run_start, mut last_match, mut in_run, mut matches) = (0usize, 0usize, false, 0usize);
        let flush = |run_start: usize, last_match: usize, matches: usize, out: &mut Vec<(usize, usize, usize)>| {
            let len = last_match - run_start + 1;
            if len >= min && matches * 10 >= len * DENSITY {
                out.push((run_start, (run_start as isize - d) as usize, len));
            }
        };
        for i in from..to {
            let j = (i as isize - d) as usize;
            if (a[i] ^ b[j]).count_ones() <= MAX_BITS {
                if in_run && i - last_match > MAX_GAP {
                    flush(run_start, last_match, matches, &mut out);
                    in_run = false;
                }
                if !in_run {
                    run_start = i;
                    in_run = true;
                    matches = 0;
                }
                last_match = i;
                matches += 1;
            }
        }
        if in_run {
            flush(run_start, last_match, matches, &mut out);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tune: a few tones that change every quarter second (seeded, so the same each time).
    fn tune(seconds: f64, seed: u32) -> Vec<i16> {
        let mut s = seed;
        let mut out = vec![];
        let notes = (seconds * 4.0) as usize;
        for _ in 0..notes {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let f1 = 300.0 + (s % 2500) as f32;
            let f2 = 300.0 + ((s >> 12) % 2500) as f32;
            for i in 0..RATE / 4 {
                let t = i as f32 / RATE as f32;
                out.push(((2.0 * std::f32::consts::PI * f1 * t).sin() * 6000.0 + (2.0 * std::f32::consts::PI * f2 * t).sin() * 4000.0) as i16);
            }
        }
        out
    }

    #[test]
    fn finds_a_shared_theme() {
        // Episode A: 20 s of its own, a 40 s theme, 30 s of its own. Episode B: 55 s, the theme, 10 s.
        let theme = tune(40.0, 7);
        let a: Vec<i16> = [tune(20.0, 1), theme.clone(), tune(30.0, 2)].concat();
        let b: Vec<i16> = [tune(55.0, 3), theme, tune(10.0, 4)].concat();
        let (fa, fb) = (fingerprint(&a), fingerprint(&b));
        let (sa, sb, len) = longest_shared(&fa, &fb).unwrap();
        let secs = |f: usize| f as f64 * HOP_SECONDS;
        assert!((secs(sa) - 20.0).abs() < 1.5, "starts at 20 s in A, not {}", secs(sa));
        assert!((secs(sb) - 55.0).abs() < 1.5, "starts at 55 s in B, not {}", secs(sb));
        assert!((secs(len) - 40.0).abs() < 3.0, "lasts 40 s, not {}", secs(len));
    }

    #[test]
    fn joins_an_intro_whose_middle_changes() {
        // The same opening in both, but a different 6 s and 9 s gag in the middle, then the same end.
        let (head, tail) = (tune(25.0, 21), tune(30.0, 22));
        let a: Vec<i16> = [tune(10.0, 31), head.clone(), tune(6.0, 32), tail.clone(), tune(40.0, 33)].concat();
        let b: Vec<i16> = [head, tune(9.0, 34), tail, tune(50.0, 35)].concat();
        let (fa, fb) = (fingerprint(&a), fingerprint(&b));
        let secs = |f: usize| f as f64 * HOP_SECONDS;
        let longest = longest_shared(&fa, &fb).unwrap().2;
        assert!(secs(longest) < 32.0, "one piece alone is only the longer part");
        let (sa, sb, len) = shared_span(&fa, &fb, 50, 200).unwrap();
        assert!((secs(sa) - 10.0).abs() < 1.5 && secs(sb) < 1.5, "starts at 10 s in A and 0 in B, not {} and {}", secs(sa), secs(sb));
        assert!((secs(len) - 61.0).abs() < 3.0, "spans the whole 61 s in A, not {}", secs(len));
    }

    #[test]
    fn different_sound_shares_little() {
        let (fa, fb) = (fingerprint(&tune(60.0, 11)), fingerprint(&tune(60.0, 12)));
        let len = longest_shared(&fa, &fb).map_or(0, |(_, _, l)| l);
        assert!((len as f64) * HOP_SECONDS < 5.0, "unrelated sound matched for {} s", len as f64 * HOP_SECONDS);
    }
}
