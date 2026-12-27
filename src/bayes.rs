// Bayesian threshold search. UNVERIFIED with human listeners. Kernel scales, likelihood,
// stopping rules and bounds on search effort are engineering choices (README).
use crate::{
    Result,
    tester::{CEILING, FLOOR, PRACTICE, START},
};
use std::{array::from_fn, collections::BTreeMap, sync::LazyLock};

const HZ: [u32; 11] = [1000, 2000, 3000, 4000, 6000, 8000, 500, 250, 375, 750, 1500];
const N: usize = HZ.len();
const M: usize = ((CEILING - FLOOR) / 5) as usize;
type Grid = [f64; M];

fn level(i: usize) -> i32 {
    FLOOR + i as i32 * 5
}

// GP over log-frequency threshold, conditioned on finished readings in one ear.
// Rank-one Gaussian conditioning, Rasmussen & Williams (2006), equations 2.23-24.
#[derive(Clone)]
struct Model {
    mean: [f64; N],
    cov: [[f64; N]; N],
}
static INITIAL: LazyLock<Model> = LazyLock::new(|| Model {
    mean: [PRACTICE as f64; N],
    cov: from_fn(|i| {
        from_fn(|j| {
            let distance = (HZ[i] as f64 / HZ[j] as f64).log2();
            144. + 100. * (-0.5 * distance * distance).exp() + if i == j { 49. } else { 0. }
        })
    }),
});

impl Model {
    fn observe(&mut self, k: usize, db: i32) {
        let row = self.cov[k];
        let delta = db as f64 - self.mean[k];
        for (i, weights) in self.cov.iter_mut().enumerate() {
            let gain = row[i] / (row[k] + 9.);
            self.mean[i] += gain * delta;
            for (w, c) in weights.iter_mut().zip(row) {
                *w -= gain * c;
            }
        }
    }

    fn prior(&self, k: usize) -> Grid {
        let mut p = from_fn(|i| {
            let d = level(i) as f64 - self.mean[k];
            (-0.5 * d * d / self.cov[k][k]).exp()
        });
        let sum = p.iter().sum::<f64>();
        // Keep support for abrupt changes even if neighboring bands agree.
        for w in &mut p {
            *w = 0.9 * *w / sum + 0.1 / M as f64;
        }
        p
    }
}

fn entropy(p: f64) -> f64 {
    -p * p.ln() - (1. - p) * (1. - p).ln()
}

// Each hypothesis denotes the first audible step, with the transition halfway
// between it and the next quieter step. Cache P(heard) and binary entropy.
static LIKELIHOOD: LazyLock<[[(f64, f64); M]; M]> = LazyLock::new(|| {
    from_fn(|i| {
        from_fn(|j| {
            let x = (level(i) - level(j)) as f64 + 2.5;
            let p = 0.025 + 0.95 / (1. + (-x / 1.5).exp());
            (p, entropy(p))
        })
    })
});

// Expected entropy reduction H(answer) - E[H(answer | threshold)].
fn best(weights: &Grid, low: i32, high: i32) -> (f64, usize) {
    let mut best = (f64::NEG_INFINITY, 0);
    for (i, row) in LIKELIHOOD.iter().enumerate() {
        if !(low..=high).contains(&level(i)) {
            continue;
        }
        let (mut heard, mut noise) = (0., 0.);
        for (w, (p, h)) in weights.iter().zip(row) {
            heard += w * p;
            noise += w * h;
        }
        let score = entropy(heard) - noise;
        if score > best.0 {
            best = (score, i);
        }
    }
    best
}

// Recreate the same prefix after a checkpoint. Never use later measurements
// to decide an earlier round. The initial 1 kHz track always comes first.
pub fn order(ear: &BTreeMap<u32, i32>) -> [u32; 8] {
    let mut model = INITIAL.clone();
    let mut order = [0, 1, 2, 3, 4, 5, 6, 7];
    for i in 0..8 {
        if i > 0 {
            let mut top = f64::NEG_INFINITY;
            for j in i..8 {
                let score = best(&model.prior(order[j]), START, -65).0;
                if score > top {
                    top = score;
                    order.swap(i, j);
                }
            }
        }
        let k = order[i];
        let Some(&db) = ear.get(&HZ[k]) else { break };
        model.observe(k, db);
    }
    order.map(|i| HZ[i])
}

// Hypotheses are now detection midpoints. The coarse GP scheduling quadrature
// above remains unchanged so legacy checkpoint order is reproducible.
pub const MAX_PROBES: usize = 36;
const SIZE: usize = (TOP - FLOOR + 1) as usize;
const TOP: i32 = CEILING - 5;
type Posterior = [f64; SIZE];

#[derive(Clone, Copy, Debug)]
pub struct Reading {
    pub db: i32,
    pub noise: i32,
    // Central 50% and 90% posterior bounds, in tenths of a dB for scoring.
    pub bounds: [i32; 4],
}

type Responses = [(f64, f64); 2 * SIZE - 1];
fn responses(floor: f64, ceiling: f64, scale: f64) -> Responses {
    from_fn(|i| {
        let x = i as f64 - (SIZE - 1) as f64;
        let p = floor + (ceiling - floor) / (1. + (-x / scale).exp());
        (p, entropy(p))
    })
}
static RESPONSE: LazyLock<Responses> = LazyLock::new(|| responses(0.02, 0.98, 1.65));
static CAUTIOUS: LazyLock<Responses> = LazyLock::new(|| responses(0.08, 0.98, 1.65));

static NOISY: LazyLock<Responses> = LazyLock::new(|| responses(0.08, 0.92, 3.3));

fn likelihood(db: i32, table: &Responses) -> &[(f64, f64)] {
    let end = (db - FLOOR) as usize + SIZE;
    &table[end - SIZE..end]
}

// Compare the same answered probes under two psychometric curves, marginalizing
// the unknown threshold with the same initial prior. No catches or practice.
// Bound each track's influence and store thousandths for exact undo.
pub const MAX_NOISE: i32 = 4000;
fn noise_score(prior: &Posterior, history: &[(i32, bool)], standard: &Responses) -> i32 {
    let evidence = |table: &Responses| {
        let mut joint = *prior;
        for &(db, heard) in history {
            for (w, &(p, _)) in joint.iter_mut().rev().zip(likelihood(db, table)) {
                *w *= if heard { p } else { 1. - p };
            }
        }
        joint.iter().sum::<f64>()
    };
    let score = (evidence(&NOISY) / evidence(standard)).ln() * 1000.;
    (score.round() as i32).clamp(-MAX_NOISE, MAX_NOISE)
}

fn quantile(weights: &Posterior, mut q: f64) -> f64 {
    for (i, &w) in weights.iter().enumerate() {
        if q <= w {
            return (FLOOR as f64 + i as f64 - 0.5 + q / w).clamp(FLOOR as f64, TOP as f64);
        }
        q -= w;
    }
    TOP as f64
}

fn choose(
    table: &Responses,
    weights: &Posterior,
    low: i32,
    high: i32,
    step: i32,
    origin: i32,
) -> i32 {
    let mut best = (f64::NEG_INFINITY, low.clamp(FLOOR, TOP));
    for db in low.max(FLOOR)..=high.min(TOP) {
        if (db - origin) % step != 0 && db != FLOOR && db != TOP {
            continue;
        }
        let (mut heard, mut noise) = (0., 0.);
        for (&w, &(p, h)) in weights.iter().rev().zip(likelihood(db, table)) {
            heard += w * p;
            noise += w * h;
        }
        let score = entropy(heard) - noise;
        if score > best.0 {
            best = (score, db)
        }
    }
    best.1
}

pub fn measure(
    ear: &BTreeMap<u32, i32>,
    hz: u32,
    start: i32,
    false_alarm: bool,
    other: Option<&BTreeMap<u32, i32>>,
    mut trial: impl FnMut(i32) -> Result<bool>,
) -> Result<Reading> {
    let mut model = INITIAL.clone();
    for (k, f) in HZ.iter().enumerate() {
        if hz != 1000
            && let Some(&db) = ear.get(f)
        {
            model.observe(k, db);
        }
    }
    let k = HZ
        .iter()
        .position(|&f| f == hz)
        .ok_or(crate::Error::Internal)?;
    let mut weights: Posterior = from_fn(|i| {
        let d = (FLOOR + i as i32) as f64 - model.mean[k];
        (-0.5 * d * d / model.cov[k][k]).exp()
    });
    let sum = weights.iter().sum::<f64>();
    for w in &mut weights {
        *w = 0.90 * *w / sum + 0.10 / SIZE as f64;
    }
    let table = if false_alarm { &CAUTIOUS } else { &RESPONSE };
    let mut db = if hz == 1000 {
        start
    } else {
        choose(table, &weights, START, -65, 5, 0)
    };
    let prior = weights;
    let mut confirm_at = 0;
    let mut history = [(0, false); MAX_PROBES];
    let (mut miss, mut hit) = (FLOOR - 1, TOP + 1);
    for n in 1..=MAX_PROBES {
        let yes = trial(db)?;
        if (db == TOP && !yes) || (db == FLOOR && yes) {
            return Err(crate::Error::Limit);
        }
        if yes {
            hit = hit.min(db)
        } else {
            miss = miss.max(db)
        }
        history[n - 1] = (db, yes);
        let mut sum = 0.;
        for (w, &(p, _)) in weights.iter_mut().rev().zip(likelihood(db, table)) {
            *w *= if yes { p } else { 1. - p };
            sum += *w;
        }
        for w in &mut weights {
            *w /= sum;
        }
        let lo = quantile(&weights, 0.05);
        let hi = quantile(&weights, 0.95);
        let center = quantile(&weights, 0.5).round() as i32;
        let width = hi - lo;
        let bracket = hit <= TOP && miss >= FLOOR;
        let conflict = miss >= hit;
        // Require local evidence in both directions. Isolated lapses far
        // from the estimated transition cannot supply a confirmation.
        let mut support = [0; 2];
        for &(level, answer) in &history[..n] {
            let delta = if answer {
                level - center
            } else {
                center - level
            };
            if (-2..=6).contains(&delta) {
                support[answer as usize] += 1;
            }
        }
        let careful = hz == 1000 || miss - hit >= 5;
        let misses = if miss - hit >= 5 { 3 } else { 2 };
        // Several chance hits can otherwise establish a spuriously quiet
        // bracket. A previous catch also raises the likelihood floor.
        let offset = model.mean[k] - center as f64;
        let hits = if offset > 9. || false_alarm {
            4
        } else if conflict || offset > 4. {
            3
        } else {
            misses
        };
        let goal = if careful { 5.5 } else { 7.4 };
        let precise = (conflict || hit - miss == 1 || n >= 12)
            && width <= goal
            && support[0] >= misses
            && support[1] >= hits;
        let uncertain = n >= 12 && width <= 9. && support[0] >= 2 && support[1] >= hits.min(3);
        let ready = bracket && (precise || uncertain);
        // Only extend an otherwise finished track once. Never pool the ears.
        // Recheck a possible 40 dB crossing from either side. On the first
        // side spend two extra probes only for a large prediction error.
        if ready
            && confirm_at == 0
            && let Some(peer) = other
        {
            let extra = match peer.get(&hz) {
                Some(db) if (34..=46).contains(&db.abs_diff(center)) => 5,
                None if hz != 1000 && offset.abs() >= 18. => 2,
                _ => 0,
            };
            confirm_at = (n + extra).min(MAX_PROBES);
            if extra == 5 && offset.abs() >= 10. && n + extra <= MAX_PROBES {
                // A strong local discontinuity can be pulled toward adjacent
                // frequencies. Keep all answers but confirm with a flat prior.
                let mut total = 0.;
                for (w, p) in weights.iter_mut().zip(&prior) {
                    *w /= p;
                    total += *w;
                }
                for w in &mut weights {
                    *w /= total;
                }
            }
        }
        if ready && n >= confirm_at {
            let db = if hit - miss == 1 && (center - hit).abs() <= 2 && hit <= hi.floor() as i32 {
                hit
            } else {
                center
            };
            return Ok(Reading {
                db,
                noise: noise_score(&prior, &history[..n], table),
                bounds: [lo, quantile(&weights, 0.25), quantile(&weights, 0.75), hi]
                    .map(|x| (x * 10.).round() as i32),
            });
        }
        let step = if !bracket && width > 11. && db > FLOOR + 5 && db < TOP - 5 {
            5
        } else if bracket && !conflict && width <= 10. {
            1
        } else {
            2
        };
        let (mut low, mut high) = (db - 10, db + 5);
        // A candidate near the median can be repeatedly disputed. Seek
        // independent support on the missing side within the slew limits.
        if bracket && !conflict && step == 1 && hit - miss > 1 && miss < high && hit > low {
            low = low.max(miss + 1);
            high = high.min(hit - 1);
        } else if bracket && width <= goal + 1. {
            if support[0] < misses && support[1] >= hits {
                high = high.min((center - step).max(low + step));
            }
            if support[1] < hits && support[0] >= misses {
                low = low.max((center + step).min(high - step));
            }
        }
        db = if miss < FLOOR && db <= FLOOR + 2 {
            FLOOR
        } else if hit > TOP && db >= TOP - 2 {
            TOP
        } else {
            if !bracket && hit > TOP && db >= TOP - 5 {
                low = db + 1;
                high = TOP - 1;
            }
            if !bracket && miss < FLOOR && db <= FLOOR + 5 {
                high = db - 1;
                low = FLOOR + 1;
            }
            choose(table, &weights, low, high, step, db)
        };
    }
    Err(crate::Error::Inconsistent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;

    #[test]
    fn conditioning_and_information_are_local_and_finite() {
        let mut model = INITIAL.clone();
        model.observe(0, -55);
        assert!(model.mean[1] > model.mean[5]);
        assert!(model.cov[0][0] < model.cov[1][1]);
        assert_eq!(INITIAL.mean[0], PRACTICE as f64);
        for k in 0..N {
            let p = model.prior(k);
            assert!((p.iter().sum::<f64>() - 1.).abs() < 1e-12);
            let (info, i) = best(&p, START, -65);
            assert!((0.0..=std::f64::consts::LN_2).contains(&info));
            assert!((START..=-65).contains(&level(i)));
        }
    }

    #[test]
    fn search_checks_the_bracket_even_for_an_unexpected_dip() {
        let ear = BTreeMap::from([(1000, -75), (2000, -80), (4000, -80)]);
        for actual in (FLOOR + 5..CEILING).step_by(5) {
            let mut probes = Vec::new();
            let got = measure(&ear, 3000, START, false, None, |db| {
                assert!((FLOOR..CEILING).contains(&db));
                if let Some(&last) = probes.last() {
                    assert!((-10..=5).contains(&(db - last)));
                }
                probes.push(db);
                Ok(db >= actual)
            })
            .unwrap();
            assert!((got.db - actual).abs() <= 2, "{actual} {got:?} {probes:?}");
            assert!(probes.iter().any(|&x| x >= actual) && probes.iter().any(|&x| x < actual));
            assert!(got.bounds[0] <= 10 * actual && got.bounds[3] >= 10 * actual);
        }
    }

    #[test]
    fn fine_probes_are_conditional_and_bounded() {
        let mut probes = vec![];
        let r = measure(&BTreeMap::new(), 1000, START, false, None, |db| {
            probes.push(db);
            Ok(db >= -72)
        })
        .unwrap();
        for step in [5, 2, 1] {
            assert!(
                probes.windows(2).any(|w| (w[1] - w[0]).abs() == step),
                "{probes:?}"
            );
        }
        assert!((r.db + 72).abs() <= 1);
        assert!(r.bounds[3] - r.bounds[0] > 10);
    }

    #[test]
    fn never_infer_a_threshold_outside_the_search_or_swallow_pause() {
        for heard in [true, false] {
            let result = measure(&BTreeMap::new(), 1000, START, false, None, |db| {
                assert!((FLOOR..CEILING).contains(&db));
                Ok(heard)
            });
            assert!(matches!(result, Err(Error::Limit)));
        }
        assert!(matches!(
            measure(&BTreeMap::new(), 1000, START, false, None, |_| Err(
                Error::Pause
            )),
            Err(Error::Pause)
        ));
    }
}

#[test]
fn prior_false_alarm_raises_model_floor_and_requires_local_hits() {
    assert!(CAUTIOUS[0].0 > RESPONSE[0].0);
    let mut hits = 0;
    let reading = measure(&BTreeMap::new(), 3000, START, true, None, |level| {
        let heard = level >= -75;
        hits += usize::from(heard);
        Ok(heard)
    })
    .unwrap();
    assert!(hits >= 3 && reading.db.abs_diff(-75) <= 2);
}

#[test]
fn repeated_inversions_favor_the_broader_response_model() {
    let prior = [1. / SIZE as f64; SIZE];
    let clean = [(-85, false), (-80, false), (-75, true), (-70, true)];
    let noisy = [(-85, true), (-80, false), (-75, true), (-70, false)];
    assert!(noise_score(&prior, &clean, &RESPONSE) < 0);
    assert!(noise_score(&prior, &noisy, &RESPONSE) > 0);
}
