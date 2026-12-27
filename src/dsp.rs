use crate::{Error, Result, Session};
use std::f64::consts::TAU;

pub const BASE: [u32; 6] = [250, 500, 1000, 2000, 4000, 8000];
pub fn class(hz: u32) -> &'static str {
    if BASE.contains(&hz) {
        "baseline"
    } else {
        "extension"
    }
}

// ISO 226:2003 Table 1, Tf column. Only the shape enters the calculation.
const TF: [(u32, f64); 16] = [
    (250, 11.4),
    (315, 8.6),
    (400, 6.2),
    (500, 4.4),
    (630, 3.0),
    (800, 2.2),
    (1000, 2.4),
    (1250, 3.5),
    (1600, 1.7),
    (2000, -1.3),
    (2500, -4.2),
    (3150, -6.0),
    (4000, -5.4),
    (5000, -1.5),
    (6300, 6.0),
    (8000, 12.6),
];
pub(super) fn shape(hz: u32) -> f64 {
    let i = TF.partition_point(|&(f, _)| f < hz).max(1);
    let (a, x) = TF[i - 1];
    let (b, y) = TF[i];
    x + (y - x) * (hz as f64 / a as f64).ln() / (b as f64 / a as f64).ln()
}

#[derive(Clone, Copy, Debug)]
pub struct Band {
    pub hz: f64,
    pub q: f64,
    pub gain: [f64; 2],
    pub measured: bool,
}

pub fn bands(s: &Session) -> Vec<Band> {
    let anchor = s.ears.iter().map(|m| m[&1000]).min().unwrap() as f64 - shape(1000);
    let mut measured = Vec::with_capacity(s.ears[0].len());
    for &f in s.ears[0].keys() {
        // Same anchor for both ears, before strength and clipping.
        let gain = [0, 1].map(|ear| {
            let loss = s.ears[ear][&f] as f64 - shape(f) - anchor;
            (s.strength * loss).clamp(if s.cut { -s.cap } else { 0. }, s.cap)
        });
        let b = Band {
            hz: f as f64,
            q: 0.,
            gain,
            measured: true,
        };
        measured.push(b);
    }
    let mut out = Vec::with_capacity(11);
    for (i, &b) in measured.iter().enumerate() {
        out.push(b);
        if let Some(next) = measured.get(i + 1)
            && next.hz >= 2. * b.hz
        {
            out.push(Band {
                hz: (b.hz * next.hz).sqrt(),
                q: 0.,
                measured: false,
                gain: [0, 1].map(|e| target(&measured, (b.hz * next.hz).sqrt(), e)),
            });
        }
    }
    for i in 0..out.len() {
        let f = out[i].hz;
        let l = if i == 0 {
            f / out[1].hz
        } else {
            out[i - 1].hz / f
        };
        let r = if i + 1 == out.len() {
            1. / l
        } else {
            out[i + 1].hz / f
        };
        out[i].q = 1. / (r.sqrt() - l.sqrt());
    }
    out
}

#[derive(Clone, Copy)]
struct Section {
    b: [f64; 3],
    a: [f64; 2],
}
impl Section {
    // EE 8.3.3 util.cpp and LSP 1.2.37–38 Filter::calc_apo_filter,
    // FLT_DR_APO_PEAKING. Normalize in f32, analyze in f64.
    fn bell(b: Band, ear: usize, rate: u32) -> Self {
        if b.gain[ear] == 0. {
            return Self {
                b: [1., 0., 0.],
                a: [0., 0.],
            };
        }
        let freq = (b.hz as f32).min(0.49 * rate as f32);
        let w = std::f32::consts::TAU * freq / rate as f32;
        let alpha = 0.5 * w.sin() / (b.q as f32).max(0.1);
        let g = ((b.gain[ear] / 20. * std::f64::consts::LN_10).exp() as f32).sqrt();
        let c = -2. * w.cos();
        let inv = 1. / (1. + alpha / g);
        Self {
            b: [1. + alpha * g, c, 1. - alpha * g].map(|x| (x * inv) as f64),
            a: [(c * inv) as f64, ((1. - alpha / g) * inv) as f64],
        }
    }

    fn power(self, c: f64, s: f64) -> f64 {
        // Multiply numerator and denominator by exp(jw) first.
        let norm = |[x, y, z]: [f64; 3]| ((x + z) * c + y).powi(2) + ((x - z) * s).powi(2);
        norm(self.b) / norm([1., self.a[0], self.a[1]])
    }
    fn step(self, state: &mut [f64; 2], x: f64) -> f64 {
        let y = self.b[0] * x + state[0];
        state[0] = self.b[1] * x - self.a[0] * y + state[1];
        state[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

// Each residual state contributes (s0+s1 z^-1)/D through all later
// sections. Bound each inverse denominator by two geometric series.
fn impulse_norm(filters: &[Section]) -> Result<f64> {
    let mut weights = vec![0.; filters.len()];
    let mut downstream = 1.;
    for (h, w) in filters.iter().zip(&mut weights).rev() {
        let [a, b] = h.a;
        let d = a * a - 4. * b;
        let r = if d >= 0. {
            (a.abs() + d.sqrt()) / 2.
        } else {
            b.sqrt()
        };
        if !(0.0..1.0).contains(&r) {
            return Err(Error::Dsp);
        }
        *w = downstream / (1. - r).powi(2);
        downstream = *w * h.b.iter().map(|v| v.abs()).sum::<f64>();
    }
    let mut states = vec![[0.; 2]; filters.len()];
    let mut sum = 0.;
    for n in 0..2_000_000 {
        let mut x = if n == 0 { 1. } else { 0. };
        for (f, state) in filters.iter().zip(&mut states) {
            x = f.step(state, x);
        }
        sum += x.abs();
        if n % 256 == 255 {
            let tail = states
                .iter()
                .zip(&weights)
                .map(|([x, y], w)| (x.abs() + y.abs()) * w)
                .sum::<f64>();
            if tail < 1e-10 {
                return Ok(sum + tail);
            }
        }
    }
    Err(Error::Dsp)
}

#[derive(Debug)]
pub struct Headroom {
    pub peak: [f64; 2],
    pub l1: [f64; 2],
    pub input: f64,
}
// Interpolate *correction* on log frequency. Harmonic slopes vanish at a
// turning point, so one noisy control cannot create an overshoot in a gap.
fn target(points: &[Band], f: f64, e: usize) -> f64 {
    let i = points
        .partition_point(|b| b.hz < f)
        .clamp(1, points.len() - 1)
        - 1;
    let slope = |j: usize| {
        if j == 0 || j + 1 == points.len() {
            return 0.;
        }
        let delta = |k: usize| {
            (points[k + 1].gain[e] - points[k].gain[e]) / (points[k + 1].hz / points[k].hz).ln()
        };
        let (a, b) = (delta(j - 1), delta(j));
        if a * b > 0. { 2. * a * b / (a + b) } else { 0. }
    };
    let (a, b) = (points[i], points[i + 1]);
    let h = (b.hz / a.hz).ln();
    let t = ((f / a.hz).ln() / h).clamp(0., 1.);
    a.gain[e]
        + (b.gain[e] - a.gain[e]) * t * t * (3. - 2. * t)
        + h * t * (1. - t) * ((1. - t) * slope(i) - t * slope(i + 1))
}

struct Sample {
    sin: f64,
    cos: f64,
    desired: [f64; 2],
    weight: [f64; 2],
}

fn grid(s: &Session, points: &[Band], rate: u32) -> Vec<Sample> {
    let intervals = s.intervals();
    let confidence = |b: Band, e: usize| {
        let task = crate::tester::Task {
            ear: e,
            hz: b.hz as u32,
            retest: false,
        };
        let width = intervals
            .get(&task)
            .map_or(6., |q| (q[3] - q[0]) as f64 / 10.);
        (6. / width.max(1.)).powi(2).clamp(0.35, 1.5)
    };
    let sample = |f: f64, importance: f64| {
        let (sin, cos) = (TAU * f / rate as f64).sin_cos();
        let j = points
            .partition_point(|b| b.hz < f)
            .clamp(1, points.len() - 1);
        let (a, b) = (points[j - 1], points[j]);
        let t = (f / a.hz).ln() / (b.hz / a.hz).ln();
        Sample {
            sin,
            cos,
            desired: [0, 1].map(|e| target(points, f, e)),
            weight: [0, 1]
                .map(|e| importance * ((1. - t) * confidence(a, e) + t * confidence(b, e))),
        }
    };
    (0..=320)
        .map(|i| sample(250. * (i as f64 / 64.).exp2(), 1.))
        .chain(points.iter().map(|b| sample(b.hz, 8.)))
        .collect()
}

// Projected coordinate descent in dB. Differentiate the ideal APO Bell at
// unity gain, then re-evaluate every update with the actual f32 coefficients.
// Residuals always include all other filters in the cascade.
fn solve(bands: &mut [Band], grid: &[Sample], s: &Session, rate: u32) -> f64 {
    let n = grid.len();
    let mut basis = Vec::with_capacity(n * bands.len());
    for b in bands.iter() {
        let w = TAU * b.hz / rate as f64;
        let (sin, cos) = w.sin_cos();
        basis.extend(grid.iter().map(|p| {
            let a = sin * p.sin / (2. * b.q);
            a * a / (a * a + (p.cos - cos).powi(2))
        }));
    }
    let mut residual = vec![0.; n];
    let mut score = 0.;
    for e in 0..2 {
        for (r, p) in residual.iter_mut().zip(grid) {
            *r = p.desired[e];
        }
        for pass in 0..7 {
            for j in 0..bands.len() {
                let i = if pass % 2 == 0 {
                    j
                } else {
                    bands.len() - 1 - j
                };
                let b = &mut bands[i];
                let prev = b.gain[e];
                let mut dot = 0.;
                let mut norm = 0.;
                for ((p, r), x) in grid.iter().zip(&residual).zip(&basis[i * n..]) {
                    dot += p.weight[e] * x * r;
                    norm += p.weight[e] * x * x;
                }
                // Mild L2 penalty on mutually cancelling controls.
                let mut gain = ((prev * norm + dot) / (norm + 0.22))
                    .clamp(if s.cut { -s.cap } else { 0. }, s.cap);
                if gain.abs() < 0.04 {
                    gain = 0.;
                }
                if (gain - prev).abs() < 0.001 {
                    continue;
                }
                let old = Section::bell(*b, e, rate);
                b.gain[e] = gain;
                let new = Section::bell(*b, e, rate);
                for (p, r) in grid.iter().zip(&mut residual) {
                    *r += 10. * (old.power(p.cos, p.sin) / new.power(p.cos, p.sin)).log10();
                }
            }
        }
        let peak = grid
            .iter()
            .zip(&residual)
            .map(|(p, r)| (p.desired[e] - r).abs())
            .fold(0., f64::max);
        let scale = (s.cap / peak.max(1e-9)).min(1.);
        for b in bands.iter_mut() {
            b.gain[e] *= scale;
        }
        for (p, r) in grid.iter().zip(&residual) {
            score += p.weight[e] * (p.desired[e] * (1. - scale) + scale * r).powi(2);
        }
    }
    score
}

// Adjust bandwidth locally for abrupt reversals. Penalize the single worst
// residual as well as mean square error. A shared Q preserves stereo symmetry.
fn refine(bands: &mut [Band], grid: &[Sample], rate: u32, cap: f64) {
    let mut err: Vec<_> = grid.iter().map(|p| p.desired).collect();
    let change = |r: &mut [[f64; 2]], b: Band, sign: f64| {
        for e in 0..2 {
            let h = Section::bell(b, e, rate);
            for (v, p) in r.iter_mut().zip(grid) {
                v[e] += sign * 10. * h.power(p.cos, p.sin).log10();
            }
        }
    };
    for b in bands.iter() {
        change(&mut err, *b, -1.);
    }
    let mut work = err.clone();
    for b in bands.iter_mut() {
        change(&mut err, *b, 1.);
        let original = *b;
        let mut best = f64::INFINITY;
        for factor in [1., 1.25, 0.8, 1.55, 0.64] {
            let trial = Band {
                q: (original.q * factor).clamp(0.45, 4.5),
                ..original
            };
            work.copy_from_slice(&err);
            change(&mut work, trial, -1.);
            let (mut sum, mut peak) = (0., 0f64);
            for (v, p) in work.iter().zip(grid) {
                for (e, x) in v.iter().enumerate() {
                    let over = ((p.desired[e] - x).abs() - cap).max(0.);
                    sum += p.weight[e] * x * x + 20. * over * over;
                    peak = peak.max(x.abs());
                }
            }
            let score = sum + 25. * peak * peak;
            if score < best {
                best = score;
                *b = trial;
            }
        }
        change(&mut err, *b, -1.);
    }
}

pub fn fit(s: &Session, rate: u32) -> Result<Vec<Band>> {
    if !(20000..=384000).contains(&rate) {
        return Err(Error::Dsp);
    }
    let mut bands = bands(s);
    let measured: Vec<_> = bands.iter().copied().filter(|b| b.measured).collect();
    let grid = grid(s, &measured, rate);
    let mut winner = Vec::new();
    let mut best = f64::INFINITY;
    let original: Vec<_> = bands.iter().map(|b| b.q).collect();
    for scale in [0.42, 0.68, 1.04] {
        for (b, q) in bands.iter_mut().zip(&original) {
            let w = TAU * b.hz / rate as f64;
            b.q = (scale * q * w.sin() / w).clamp(0.45, 4.5);
            b.gain = [0.; 2];
        }
        let cost = solve(&mut bands, &grid, s, rate);
        if cost < best {
            best = cost;
            winner.clone_from(&bands);
        }
    }
    if !best.is_finite() {
        return Err(Error::Dsp);
    }
    winner.retain(|b| b.gain != [0., 0.]);
    refine(&mut winner, &grid, rate, s.cap);
    // A finer check includes the tails outside the measured region. Refit
    // the common scale after coefficient rounding, including negative peaks.
    for e in 0..2 {
        let mut tries = 0;
        loop {
            let filters = sections(&winner, e, rate);
            let peak = extreme(&filters, rate, 2048, true);
            if peak <= s.cap {
                break;
            }
            if tries == 4 || !peak.is_finite() {
                return Err(Error::Dsp);
            }
            for b in &mut winner {
                b.gain[e] *= 0.999 * s.cap / peak;
            }
            tries += 1;
        }
    }
    Ok(winner)
}

fn sections(bands: &[Band], e: usize, rate: u32) -> Vec<Section> {
    bands
        .iter()
        .filter(|b| b.gain[e] != 0.)
        .map(|&b| Section::bell(b, e, rate))
        .collect()
}
fn extreme(filters: &[Section], rate: u32, n: usize, absolute: bool) -> f64 {
    if filters.is_empty() {
        return 0.;
    }
    let power = |f: f64| {
        let (s, c) = (TAU * f / rate as f64).sin_cos();
        let p = filters.iter().map(|h| h.power(c, s)).product::<f64>();
        if absolute { p.max(1. / p) } else { p }
    };
    let end = rate as f64 / 2.;
    let step = (end / 10.).ln() / n as f64;
    let freq = |i: usize| {
        if i == 0 {
            0.
        } else {
            10. * (step * i as f64).exp()
        }
    };
    let mut best = power(0.);
    let (mut prev, mut cur) = (best, power(freq(1)));
    for i in 2..=n {
        let next = power(freq(i));
        if cur > prev && cur >= next {
            let (mut lo, mut hi) = (freq(i - 2), freq(i));
            for _ in 0..32 {
                let d = (hi - lo) / 3.;
                if power(lo + d) < power(hi - d) {
                    lo += d
                } else {
                    hi -= d
                }
            }
            best = best.max(power((lo + hi) / 2.));
        }
        best = best.max(cur).max(next);
        (prev, cur) = (cur, next);
    }
    10. * best.log10()
}

pub fn analyze(bands: &[Band], rate: u32, strict: bool) -> Result<Headroom> {
    let mut peak = [0.; 2];
    let mut l1 = [0.; 2];
    for e in 0..2 {
        let filters = sections(bands, e, rate);
        peak[e] = extreme(&filters, rate, 65536, false);
        l1[e] = 20. * impulse_norm(&filters)?.log10();
    }
    let chosen = if strict { l1 } else { peak };
    let required = chosen[0].max(chosen[1]).max(0.);
    let input = if required == 0. {
        0.
    } else {
        -(required * 100.).ceil() / 100. - 0.01
    };
    if !(-36.0..=0.).contains(&input) {
        return Err(Error::Dsp);
    }
    Ok(Headroom { peak, l1, input })
}

#[cfg(test)]
pub fn response(bands: &[Band], e: usize, f: f64, rate: u32) -> f64 {
    let (s, c) = (TAU * f / rate as f64).sin_cos();
    bands
        .iter()
        .filter(|b| b.gain[e] != 0.)
        .map(|&b| 10. * Section::bell(b, e, rate).power(c, s).log10())
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reference_and_log_interpolation() {
        for (f, expected) in [
            (250, 11.4),
            (315, 8.6),
            (400, 6.2),
            (500, 4.4),
            (630, 3.),
            (800, 2.2),
            (1000, 2.4),
            (1250, 3.5),
            (1600, 1.7),
            (2000, -1.3),
            (2500, -4.2),
            (3150, -6.),
            (4000, -5.4),
            (5000, -1.5),
            (6300, 6.),
            (8000, 12.6),
            (375, 6.848378808),
            (750, 2.416126269),
            (1500, 2.170587788),
            (3000, -5.620000686),
            (6000, 4.416669524),
        ] {
            assert!((shape(f) - expected).abs() < 1e-8);
        }
    }
    fn profile(values: [i32; 8]) -> Session {
        let mut s =
            Session::new("example".into(), "boost+cut", 6., "over-ear".into(), "left").unwrap();
        for (i, f) in [250, 500, 1000, 2000, 3000, 4000, 6000, 8000]
            .into_iter()
            .enumerate()
        {
            s.ears[0].insert(f, values[i]);
            s.ears[1].insert(f, values[i] + 4);
        }
        s
    }
    #[test]
    fn combined_response() {
        use std::time::Instant;
        for (name, values) in [
            ("smooth", [-65, -71, -75, -76, -78, -76, -64, -52]),
            ("notch", [-66, -71, -75, -79, -48, -82, -73, -60]),
            ("alternating", [-48, -89, -75, -92, -47, -88, -45, -97]),
            ("saturated", [-47, -48, -85, -52, -50, -54, -50, -48]),
        ] {
            let s = profile(values);
            let old = bands(&s);
            let points: Vec<_> = old.iter().copied().filter(|b| b.measured).collect();
            let mut baseline = f64::INFINITY;
            for fitted in [false, true] {
                let start = Instant::now();
                let mut b = Vec::new();
                for _ in 0..10 {
                    b = std::hint::black_box(if fitted {
                        fit(&s, 48000).unwrap()
                    } else {
                        bands(&s)
                    });
                }
                let cost = start.elapsed().as_secs_f64() * 1e5;
                let mut squared = 0.;
                let mut max: f64 = 0.;
                for e in 0..2 {
                    for i in 0..=4096 {
                        let f = 250. * (5. * i as f64 / 4096.).exp2();
                        let err = (response(&b, e, f, 48000) - target(&points, f, e)).abs();
                        max = max.max(err);
                        squared += err * err;
                    }
                }
                let rms = (squared / 8194.).sqrt();
                let h = analyze(&b, 48000, false).unwrap();
                let strict = analyze(&b, 48000, true).unwrap();
                println!(
                    "{name} fitted={fitted} rms={rms:.3} max={max:.3} sine={:.3} strict={:.3} us={cost:.2}",
                    h.peak[0].max(h.peak[1]),
                    strict.l1[0].max(strict.l1[1])
                );
                assert!(rms < baseline && strict.input <= h.input);
                baseline = rms;
            }
        }
    }
    #[test]
    fn strict_input_bounds_a_full_scale_transient() {
        let s = profile([-47, -48, -85, -52, -50, -54, -50, -48]);
        let b = fit(&s, 48000).unwrap();
        let h = analyze(&b, 48000, true).unwrap();
        let mut worst = 0f64;
        for e in 0..2 {
            let filters = sections(&b, e, 48000);
            let mut states = vec![[0.; 2]; filters.len()];
            let process = |states: &mut [[f64; 2]], input: f64| {
                filters
                    .iter()
                    .zip(states)
                    .fold(input, |x, (f, state)| f.step(state, x))
            };
            // Reversing the impulse signs aligns all contributions at one sample.
            let signs: Vec<_> = (0..8192)
                .map(|i| process(&mut states, f64::from(i == 0)).signum())
                .collect();
            states.fill([0.; 2]);
            for &x in signs.iter().rev() {
                worst = worst.max(process(&mut states, x).abs());
            }
        }
        let peak = 20. * worst.log10();
        assert!(peak > h.peak[0].max(h.peak[1]) + 1.);
        assert!(peak + h.input <= 0.);
        assert!((peak - h.l1[0].max(h.l1[1])).abs() < 0.001);
    }

    #[test]
    fn bounds_and_determinism() {
        let mut s = profile([-50, -90, -75, -95, -48, -82, -51, -99]);
        s.strength = 0.;
        assert!(fit(&s, 48000).unwrap().is_empty());
        s.strength = 1.;
        s.cap = 12.;
        for rate in [32000, 44100, 48000, 96000, 192000, 384000] {
            for cut in [true, false] {
                s.cut = cut;
                let b = fit(&s, rate).unwrap();
                for e in 0..2 {
                    assert!(b.iter().all(|b| b.gain[e].abs() <= s.cap
                        && (cut || b.gain[e] >= 0.)
                        && b.q <= 4.5));
                    assert!(extreme(&sections(&b, e, rate), rate, 65536, true) <= s.cap + 1e-5);
                }
                assert!(analyze(&b, rate, true).is_ok());
            }
        }
    }
}
