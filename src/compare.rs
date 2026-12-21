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
        let d = t.db as f64 - self.truth[e][i];
        let (scale, lapse) = match self.case {
            0 => return Ok(Some(!t.silent && d >= 0.)),
            1 => (1.6, 0.),
            5 => (2.5, 0.05),
            _ => (1.6, 0.01),
        };
        let n = &mut self.visits[e][i];
        let u = draw((self.id, e, i, t.task.retest, t.silent, *n));
        if !t.silent {
            *n += 1;
        }
        let p = if t.silent {
            lapse
        } else if self.case == 7 {
            0.01 + 0.96 * (0.5 + d / 10.).clamp(0., 1.)
        } else {
            lapse + (1. - 2. * lapse) / (1. + (-d / scale).exp())
        };
        Ok(Some(u < p))
    }
}
fn run(id: u32, case: u32, bayesian: bool) -> (Listener, Option<Session>) {
    let mut s = session();
    s.cut = true;
    s.bayesian = bayesian;
    let mut listener = Listener::new(id, case);
    let result = Test {
        player: &mut listener,
        keys: &mut Mock::default(),
        volume: &mut Mock::default(),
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
#[ignore = "paired simulation benchmark"]
fn compare_methods() {
    println!(
        "case method paired failures trials MAE bias P95 >5 >10 gainMAE targetMAE extensions[extra,missed] flags[extra,missed] retests"
    );
    let mut all = [Stats::default(), Stats::default()];
    for case in 0..8 {
        let mut stats = [Stats::default(), Stats::default()];
        // Development used IDs 0..500 and 10000..18000. Keep these cases separate.
        let first = 20000 + case * 2000;
        for id in first..first + 2000 {
            let results = [run(id, case, false), run(id, case, true)];
            let paired = results.iter().all(|r| r.1.is_some());
            for ((stat, total), (l, s)) in stats.iter_mut().zip(&mut all).zip(results) {
                if let Some(s) = s {
                    if paired {
                        stat.collect(&l, &s);
                        total.collect(&l, &s);
                    }
                } else {
                    stat.failures += 1;
                    total.failures += 1;
                }
            }
        }
        stats[0].show("HW", case);
        stats[1].show("GP", case);
        if case == 0 {
            assert!(stats[1].errors.iter().all(|&x| x == 0.));
        }
        assert!(stats[1].trials < stats[0].trials);
    }
    all[0].show("HW", 8);
    all[1].show("GP", 8);
    assert!(all[1].errors.iter().sum::<f64>() <= all[0].errors.iter().sum());
    assert!(all[1].gains <= all[0].gains);
}
