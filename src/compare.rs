// Synthetic stress cases, not population data. Run with the pinned Rust toolchain.
use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};

const FREQ: [u32; 11] = [250, 375, 500, 750, 1000, 1500, 2000, 3000, 4000, 6000, 8000];
const CORE: [usize; 8] = [0, 2, 4, 6, 7, 8, 9, 10];

fn draw(key: impl Hash) -> f64 {
    let mut h = DefaultHasher::new();
    key.hash(&mut h);
    (h.finish() >> 11) as f64 / (1u64 << 53) as f64
}

struct Listener {
    id: u32,
    case: u32,
    truth: [[f64; 11]; 2],
    visits: [[u32; 11]; 2],
    count: usize,
}
impl Listener {
    fn new(id: u32, case: u32) -> Self {
        let base = -83. + 16. * draw((id, 0));
        let slope = 10. * draw((id, 1)) - 4.;
        let notch = 6 + (draw((id, 2)) * 4.) as usize;
        let truth = std::array::from_fn(|ear| {
            std::array::from_fn(|i| {
                let x = (FREQ[i] as f64 / 1000.).log2();
                let offset = if case == 3 { 22. } else { 5. * draw((id, 3)) };
                let local = draw((id, ear, i));
                let mut db =
                    base + offset * ear as f64 + slope * x + 1.6 * x * x + 4. * (local - 0.5);
                match case {
                    0 => db = (db / 5.).round() * 5.,
                    2 if i == notch && ear == 1 => db += 25.,
                    4 => db = -92. + 42. * local,
                    6 if i == notch => db = [-92., -50.][ear],
                    // Continuous differences straddling both decision boundaries.
                    16 => {
                        let side = usize::from(draw((id, 16)) < 0.5);
                        db = match FREQ[i] {
                            500 if ear == side => -84.,
                            1000 if ear == side => -68. + 8. * draw((id, 17)),
                            500 | 1000 => -74.,
                            4000 if ear == side => -94.,
                            4000 => -58. + 8. * draw((id, 18)),
                            _ => db,
                        };
                    }
                    _ => (),
                }
                db.clamp(-95., -50.)
            })
        });
        Self {
            id,
            case,
            truth,
            visits: [[0; 11]; 2],
            count: 0,
        }
    }
}

impl Player for Listener {
    fn play(&mut self, t: Trial, _: &mut dyn Console) -> Result<Option<bool>> {
        self.count += 1;
        let i = FREQ.iter().position(|&hz| hz == t.task.hz).unwrap();
        let e = t.task.ear;
        let fatigue = (self.count as f64 / 160.).min(1.);
        let drift = match self.case {
            10 => 8. * fatigue,
            14 => -6. * (self.count as f64 / 135.).min(1.),
            17 if e == 0 => 8. * fatigue,
            _ => 0.,
        };
        let d = t.db as f64 - self.truth[e][i] - drift;
        let (scale, lapse) = match self.case {
            0 => return Ok(Some(!t.silent && d >= 0.)),
            1 => (1.6, 0.),
            5 => (2.5, 0.05),
            8 => (1.6, 0.12),
            9 => (1.6 + 1.6 * fatigue, 0.01 + 0.07 * fatigue),
            11 => return Ok(Some(false)),
            12 => return Ok(Some(true)),
            13 => (4., 0.10),
            15 if draw((self.id, (self.count - 1) / 4, 15)) < 0.14 => (1.6, 0.50),
            _ => (1.6, 0.01),
        };
        let n = &mut self.visits[e][i];
        let u = draw((self.id, e, i, t.task.retest, t.silent, *n));
        if !t.silent {
            *n += 1;
        }
        let p = if t.silent {
            lapse
        } else if self.case == 8 {
            lapse + (0.99 - lapse) / (1. + (-d / scale).exp())
        } else if self.case == 7 {
            0.01 + 0.96 * (0.5 + d / 10.).clamp(0., 1.)
        } else {
            lapse + (1. - 2. * lapse) / (1. + (-d / scale).exp())
        };
        Ok(Some(u < p))
    }
}
fn run(id: u32, case: u32) -> (Listener, Option<Session>) {
    let mut s = session();
    s.cut = true;
    let mut listener = Listener::new(id, case);
    let result = Test {
        player: &mut listener,
        keys: &mut Mock::default(),
        random: File::open("/dev/zero").unwrap(),
    }
    .run(&mut s, |_| Ok(()));
    assert!(matches!(
        result,
        Ok(()) | Err(Error::Inconsistent | Error::Limit)
    ));
    (listener, result.ok().map(|_| s))
}

#[derive(Default)]
struct Stats {
    failures: usize,
    trials: usize,
    errors: Vec<f64>,
    bias: f64,
    gains: f64,
    notch: f64,
    extensions: [usize; 2],
    asymmetry: [usize; 2],
    retest: usize,
}
impl Stats {
    fn collect(&mut self, l: &Listener, s: &Session) {
        self.trials += l.count;
        let anchor = l.truth[0][4].min(l.truth[1][4]) - shape(1000);
        let controls = bands(s);
        for i in CORE {
            let hz = FREQ[i];
            let real = (l.truth[0][i] - l.truth[1][i]).abs() >= 40.;
            let flagged = s.ears[0][&hz].abs_diff(s.ears[1][&hz]) >= 40;
            if real != flagged {
                self.asymmetry[usize::from(real)] += 1;
            }
            let b = controls.iter().find(|b| b.hz == hz as f64).unwrap();
            for e in 0..2 {
                let actual = l.truth[e][i];
                let error = s.ears[e][&hz] as f64 - actual;
                self.bias += error;
                self.errors.push(error.abs());
                let expected = (0.5 * (actual - shape(hz) - anchor)).clamp(-6., 6.);
                self.gains += (b.gain[e] - expected).abs();
                if e == 1 && i == 6 + (draw((l.id, 2)) * 4.) as usize {
                    self.notch += error.abs();
                }
            }
        }
        for e in 0..2 {
            self.retest +=
                usize::from(retest_flag(s.repeat[e].unwrap().abs_diff(s.ears[e][&1000])));
        }
        for i in [1, 3, 5] {
            let needed = l
                .truth
                .iter()
                .any(|ear| (ear[i - 1] - ear[i + 1]).abs() >= 20.);
            let measured = s.ears[0].contains_key(&FREQ[i]);
            if needed != measured {
                self.extensions[usize::from(needed)] += 1;
            }
        }
    }
    fn show(&mut self, name: &str, case: u32) {
        self.errors.sort_by(f64::total_cmp);
        let n = self.errors.len() as f64;
        let sessions = n / 16.;
        let tail = |d| 100. * self.errors.iter().filter(|&&v| v > d).count() as f64 / n;
        println!(
            "{case} {name} {sessions} {} {:.2} {:.3} {:.3} {:.2} {:.2}% {:.2}% {:.3} {:.3} {:?} {:?} {}",
            self.failures,
            self.trials as f64 / sessions,
            self.errors.iter().sum::<f64>() / n,
            self.bias / n,
            self.errors[(n * 0.95) as usize],
            tail(5.),
            tail(10.),
            self.gains / n,
            self.notch / sessions,
            self.extensions,
            self.asymmetry,
            self.retest
        );
    }
}

#[test]
#[ignore = "16,000 simulated listeners"]
fn simulate_listeners() {
    println!(
        "case method completed failures trials MAE bias P95 >5 >10 gainMAE targetMAE extensions[extra,missed] flags[extra,missed] retests"
    );
    let mut all = Stats::default();
    for case in 0..8 {
        let mut stats = Stats::default();
        let first = 20000 + case * 2000;
        for id in first..first + 2000 {
            let (listener, session) = run(id, case);
            if let Some(s) = session {
                stats.collect(&listener, &s);
                all.collect(&listener, &s);
            } else {
                stats.failures += 1;
                all.failures += 1;
            }
        }
        stats.show("GP", case);
        if case == 0 {
            assert_eq!(stats.failures, 0);
            assert!(stats.errors.iter().all(|&x| x == 0.));
        }
    }
    all.show("GP", 8);
}
