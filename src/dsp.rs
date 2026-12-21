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
        // UNVERIFIED: NAL-RP constants. Use only the requested half-gain rule.
        let gain = [0, 1].map(|ear| {
            let loss = s.ears[ear][&f] as f64 - shape(f) - anchor;
            (0.5 * loss).clamp(if s.cut { -s.cap } else { 0. }, s.cap)
        });
        let b = Band {
            hz: f as f64,
            q: 0.,
            gain,
            measured: true,
        };
        measured.push(b);
    }
    // Log-frequency Hermite midpoint with sign-preserving harmonic slopes.
    // Flatten at extrema and the two endpoints, retaining every measured gain.
    let slope = |i: usize, e: usize| {
        if i == 0 || i + 1 == measured.len() {
            return 0.;
        }
        let secant = |j: usize| {
            (measured[j + 1].gain[e] - measured[j].gain[e])
                / (measured[j + 1].hz / measured[j].hz).ln()
        };
        let (l, r) = (secant(i - 1), secant(i));
        if l * r > 0. { 2. * l * r / (l + r) } else { 0. }
    };
    let mut out = Vec::with_capacity(11);
    for (i, &b) in measured.iter().enumerate() {
        out.push(b);
        if let Some(next) = measured.get(i + 1)
            && next.hz >= 2. * b.hz
        {
            let h = (next.hz / b.hz).ln();
            out.push(Band {
                hz: (b.hz * next.hz).sqrt(),
                q: 0.,
                measured: false,
                gain: [0, 1].map(|e| {
                    (b.gain[e] + next.gain[e]) * 0.5 + h * (slope(i, e) - slope(i + 1, e)) / 8.
                }),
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
    // EE 8.3.3 util.cpp and LSP 1.2.37 Filter::calc_apo_filter,
    // FLT_DR_APO_PEAKING. Normalize in f32, analyze in f64.
    fn bell(b: Band, ear: usize, rate: u32) -> Self {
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
pub fn analyze(bands: &[Band], rate: u32, strict: bool) -> Result<Headroom> {
    let mut peak = [0.; 2];
    let mut l1 = [0.; 2];
    let end = (rate as f64 / 2.).min(20000.);
    const N: usize = 65536;
    for e in 0..2 {
        let filters: Vec<_> = bands
            .iter()
            .filter(|b| b.gain[e] != 0.)
            .map(|&b| Section::bell(b, e, rate))
            .collect();
        let power = |f: f64| {
            let (s, c) = (TAU * f / rate as f64).sin_cos();
            filters.iter().map(|h| h.power(c, s)).product::<f64>()
        };
        let step = (end / 20.).ln() / N as f64;
        let freq = |i: usize| 20. * (step * i as f64).exp();
        let mut best = power(20.);
        let (mut prev, mut cur) = (best, power(freq(1)));
        for i in 2..=N {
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
        peak[e] = 10. * best.log10();
        l1[e] = 20. * impulse_norm(&filters)?.log10();
    }
    let chosen = if strict { l1 } else { peak };
    let input = -chosen[0].max(chosen[1]).max(0.);
    if !(-36.0..=0.).contains(&input) {
        return Err(Error::Dsp);
    }
    Ok(Headroom { peak, l1, input })
}
