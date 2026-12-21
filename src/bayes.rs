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

pub const MAX_PROBES: usize = 40;

pub fn measure(
    ear: &BTreeMap<u32, i32>,
    hz: u32,
    start: i32,
    mut trial: impl FnMut(i32) -> Result<bool>,
) -> Result<i32> {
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
    let mut weights = model.prior(k);
    // Ask for a second hit on uneven curves, where a smooth prior can mislead.
    let uneven = ear
        .values()
        .max()
        .zip(ear.values().min())
        .is_some_and(|(hi, lo)| hi - lo >= 20);
    let mut seen = [[0u8; 2]; M];
    let mut i = if hz == 1000 {
        ((start - FLOOR) / 5) as usize
    } else {
        best(&weights, START, -65).1
    };
    for attempt in 1..=MAX_PROBES {
        let db = level(i);
        let heard = trial(db)?;
        if (db == CEILING - 5 && !heard) || (db == FLOOR && heard) {
            return Err(crate::Error::Limit);
        }
        seen[i][usize::from(heard)] += 1;
        for (w, &(p, _)) in weights.iter_mut().zip(&LIKELIHOOD[i]) {
            *w *= if heard { p } else { 1. - p };
        }
        let sum = weights.iter().sum::<f64>();
        for w in &mut weights {
            *w /= sum;
        }
        let mode = weights
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap()
            .0;
        let mut next = best(&weights, db - 10, db + 5).1;
        // Require direct support at the candidate and the step below it.
        // Recheck the anchor more carefully because it shifts both EQ curves.
        if mode > 0 && seen[mode][1] > seen[mode][0] && seen[mode - 1][0] > seen[mode - 1][1] {
            let conflict =
                seen[..mode].iter().any(|v| v[1] > 0) || seen[mode..].iter().any(|v| v[0] > 0);
            let deviation = (level(mode) as f64 - model.mean[k]).abs();
            let careful = hz == 1000 || uneven || conflict || deviation > 5.;
            let confirmations = if conflict && (hz == 1000 || deviation >= 15.) {
                3
            } else {
                2
            };
            if seen[mode][1] < confirmations && careful {
                next = mode;
            } else if seen[mode - 1][0] < confirmations {
                next = mode - 1;
            } else if weights[mode - 1..=(mode + 1).min(M - 1)]
                .iter()
                .sum::<f64>()
                >= 0.95
            {
                return Ok(level(mode));
            }
        }
        // If the information score keeps revisiting a disputed level, probe
        // the missing side of the bracket without discarding earlier evidence.
        if attempt >= 12 && mode > 0 {
            if seen[mode][1] <= seen[mode][0] {
                next = mode;
            } else if seen[mode - 1][0] <= seen[mode - 1][1] {
                next = mode - 1;
            }
        }
        i = next.clamp(i.saturating_sub(2), i + 1);
    }
    // Do not accept an unconfirmed model prediction.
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
            let got = measure(&ear, 3000, START, |db| {
                assert!((FLOOR..CEILING).contains(&db));
                if let Some(&last) = probes.last() {
                    assert!((-10..=5).contains(&(db - last)));
                }
                probes.push(db);
                Ok(db >= actual)
            })
            .unwrap();
            assert_eq!(got, actual);
            assert!(probes.contains(&actual) && probes.contains(&(actual - 5)));
        }
    }

    #[test]
    fn long_search_retains_the_first_twelve_answers() {
        let mut probes = Vec::new();
        let db = measure(&BTreeMap::new(), 1000, START, |db| {
            probes.push(db);
            Ok(db >= -40)
        })
        .unwrap();
        assert_eq!(db, -40);
        // The two misses below the candidate still count after probe 12.
        assert_eq!(&probes[10..], &[-45, -45, -40, -40]);
    }

    #[test]
    fn never_infer_a_threshold_outside_the_search_or_swallow_pause() {
        for heard in [true, false] {
            let result = measure(&BTreeMap::new(), 1000, START, |db| {
                assert!((FLOOR..CEILING).contains(&db));
                Ok(heard)
            });
            assert!(matches!(result, Err(Error::Limit)));
        }
        assert!(matches!(
            measure(&BTreeMap::new(), 1000, START, |_| Err(Error::Pause)),
            Err(Error::Pause)
        ));
    }
}
