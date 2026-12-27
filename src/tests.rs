use super::*;
use crate::{dsp::*, tester::*};

#[derive(Default)]
struct Mock {
    calls: usize,
    paused: bool,
}
impl Console for Mock {
    fn poll(&mut self) -> Result<Option<bool>> {
        if self.paused {
            Err(Error::Pause)
        } else {
            Ok(None)
        }
    }
}
fn listener(t: Task) -> i32 {
    (match t.hz {
        250 => [-55, -50],
        375 => [-65, -55],
        500 => [-75, -60],
        1000 => [-75, -70],
        2000 => [-80, -65],
        3000 => [-85, -45],
        4000 => [-80, -60],
        6000 => [-70, -60],
        8000 => [-60, -55],
        _ => panic!("unexpected frequency"),
    })[t.ear]
}
impl Player for Mock {
    fn play(&mut self, t: Trial, keys: &mut dyn Console) -> Result<Option<bool>> {
        keys.poll()?;
        self.calls += 1;
        assert!(t.db < CEILING && (125..=175).contains(&t.gap_ms));
        Ok(Some(!t.silent && t.db >= listener(t.task)))
    }
}
fn session() -> Session {
    Session::new(
        "Simulated".into(),
        "boost-only",
        6.,
        "over-ear".into(),
        "left",
    )
    .unwrap()
}
fn simulate(mut s: Session) -> Session {
    let (mut player, mut keys) = (Mock::default(), Mock::default());
    Test {
        player: &mut player,
        keys: &mut keys,
        random: File::open("/dev/zero").unwrap(),
    }
    .run(&mut s, |s| {
        assert_eq!(Session::decode(&s.value()).unwrap().next(), s.next());
        Ok(())
    })
    .unwrap();

    println!(
        "{} presentations including practice and catches",
        player.calls
    );
    s
}
#[test]
fn new_profiles_default_to_cuts_and_saved_profiles_keep_their_mode() {
    let fresh = Session::prompt(|_, default| Ok(default.into())).unwrap();
    assert!(fresh.cut);
    assert!(Session::decode(&fresh.value()).unwrap().cut);
    assert!(!Session::decode(&session().value()).unwrap().cut);
}
#[test]
fn simulated_report() {
    let s = simulate(Session::prompt(|_, default| Ok(default.into())).unwrap());
    assert!(s.ears[0].len() >= 8);
    for t in s.plan() {
        assert!(s.level(t).unwrap().abs_diff(listener(t)) <= 3);
    }
    assert!(s.repeat.iter().all(Option::is_some));
    assert_eq!((s.catches, s.false_alarms), (s.plan().len() as u32 / 4, 0));
    let b = fit(&s, 48000).unwrap();
    let h = analyze(&b, 48000, false).unwrap();
    let strict = analyze(&b, 48000, true).unwrap();
    assert!(h.input <= -h.peak[0].max(h.peak[1]));
    assert!(strict.input <= -h.l1[0].max(h.l1[1]));
    assert!(strict.input < h.input);
    s.report(&b, &h, false);
}
#[test]
fn pause_leaves_checkpoint_and_levels_untouched() {
    let mut s = session();
    let result = Test {
        player: &mut Mock::default(),
        keys: &mut Mock {
            paused: true,
            ..Mock::default()
        },
        random: File::open("/dev/zero").unwrap(),
    }
    .run(&mut s, |_| panic!());
    assert!(matches!(result, Err(Error::Pause)));
    assert!(s.ears[0].is_empty());
}
#[test]
fn channels_and_envelope() {
    let mut data = vec![255; 48000 * 8];
    for ear in 0..2 {
        let mut t = Trial {
            task: Task {
                ear,
                hz: 1000,
                retest: false,
            },
            db: -40,
            silent: false,
            gap_ms: 150,
            replay: false,
        };
        synth(&mut data, 48000, t).unwrap();
        let sample = |frame: usize, channel: usize| {
            let offset = (frame * 2 + channel) * 4;
            f32::from_ne_bytes(data[offset..offset + 4].try_into().unwrap())
        };
        for i in 0..48000 {
            assert_eq!(sample(i, 1 - ear), 0.);
            assert!(sample(i, ear).abs() <= 0.01);
            if i >= 24000 {
                assert_eq!(sample(i, ear), 0.);
            }
        }
        assert!((sample(1212, ear) - 0.01).abs() < 1e-6);
        assert!((sample(22212, ear).abs() - 0.01).abs() < 1e-6);
        assert_eq!(sample(23999, ear), 0.);
        assert!(sample(12, ear).abs() < 0.00001);
        t.silent = true;
        synth(&mut data, 48000, t).unwrap();
        assert!(data.iter().all(|&x| x == 0));
        t.db = CEILING;
        assert!(synth(&mut data, 48000, t).is_err());
    }
}
#[test]
fn gain_anchor_cap_asymmetry_and_unverified_inserts() {
    let mut s = session();
    while let Some(t) = s.next() {
        s.record(t, listener(t));
    }
    let b = bands(&s);
    let get = |v: &[Band], f: f64| v.iter().find(|b| b.hz == f).unwrap().gain;
    assert_eq!(get(&b, 1000.), [0., 2.5]);
    assert_eq!(get(&b, 250.), [5.5, 6.]);
    assert_eq!(get(&b, 3000.), [0., 6.]);
    assert_eq!(s.warning(39), "");
    assert_eq!(s.warning(40), "threshold may be unreliable");
    s.kind = "in-ear".into();
    assert_eq!(s.warning(60), "");
    assert_eq!(get(&bands(&s), 3000.), get(&b, 3000.));
    s.cut = true;
    assert!(get(&bands(&s), 3000.)[0] < 0.);
    s.ears.swap(0, 1);
    assert_eq!(get(&bands(&s), 1000.), [2.5, 0.]);
}
#[test]
fn impulse_and_peak() {
    let mut b = Band {
        hz: 4000.,
        q: 1.5,
        gain: [6., 0.],
        measured: true,
    };
    let h = analyze(&[b], 48000, false).unwrap();
    assert!(h.peak[1].abs() < 1e-9 && h.l1[1].abs() < 1e-9);
    assert!((h.peak[0] - 6.).abs() < 1e-4);
    // Compare against a separate direct-form recurrence.
    let w = std::f64::consts::TAU / 12.;
    let a = w.sin() / 3.;
    let g = 10f64.powf(6. / 40.);
    let (mut y1, mut y2, mut sum) = (0., 0., 0.);
    for i in 0..2000 {
        let b = match i {
            0 => 1. + a * g,
            1 => -2. * w.cos(),
            2 => 1. - a * g,
            _ => 0.,
        };
        let y = (b + 2. * w.cos() * y1 - (1. - a / g) * y2) / (1. + a / g);
        sum += y.abs();
        (y1, y2) = (y, y1);
    }
    assert!((h.l1[0] - 20. * sum.log10()).abs() < 0.0001);
    b.gain = [-6., 0.];
    assert!(analyze(&[b], 44100, false).unwrap().input.abs() <= 0.02);
}
#[test]
fn invalid_state() {
    let mut v = session().value();
    v["results"] = json!([[0, 1000, false, 10]]);
    assert!(Session::decode(&v).is_none());
    v["name"] = json!("../outside");
    v["results"] = json!([]);
    assert!(Session::decode(&v).is_none());
    let mut v = session().value();
    v["version"] = json!(9);
    assert!(Session::decode(&v).is_none());
}

#[test]
fn legacy_checkpoints_keep_original_order() {
    let mut v = session().value();
    for version in 1..=6 {
        v["version"] = json!(version);
        let old = Session::decode(&v).unwrap();
        if version == 1 {
            assert_eq!(old.plan()[1].hz, 2000);
        }
        let mut old = old;
        while let Some(t) = old.next() {
            old.record(t, listener(t));
            old = Session::decode(&old.value()).unwrap();
        }
        assert_eq!(old.repeat, [Some(-75), Some(-70)]);
    }
}

#[test]
fn varied_leads_follow_answers_and_preserve_each_ears_sequence() {
    for (version, alternating) in [(4, 2), (6, 3)] {
        for first in [0, 1] {
            let mut s = session();
            s.first = first;
            s.version = version;
            let mut fixed = session();
            fixed.first = first;
            fixed.version = alternating;
            let mut tasks = Vec::new();
            while let Some(t) = s.next() {
                let saved = s.value();
                s = Session::decode(&saved).unwrap();
                assert_eq!(s.next(), Some(t));
                assert_eq!(s.value(), saved);
                tasks.push(t);
                s.record(t, listener(t));
                let old = fixed.next().unwrap();
                assert_eq!(old.ear, (first + tasks.len() - 1) % 2);
                fixed.record(old, listener(old));
                fixed = Session::decode(&fixed.value()).unwrap();
            }
            assert_eq!(tasks, s.plan());
            assert_eq!(tasks[0].ear, first);
            assert_eq!(tasks[1].ear, 1 - first);
            assert!(
                tasks
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .all(|p| p[0].ear != p[1].ear)
            );
            assert!(tasks.windows(2).any(|p| p[0].ear == p[1].ear));
            assert!(
                tasks
                    .windows(3)
                    .all(|p| p.iter().any(|t| t.ear != p[0].ear))
            );
            for ear in 0..2 {
                let side = |t: &&Task| t.ear == ear;
                assert!(
                    tasks
                        .iter()
                        .filter(side)
                        .eq(fixed.plan().iter().filter(side))
                );
            }
            println!(
                "Schedule {version}, first {first}: {}",
                tasks
                    .iter()
                    .map(|t| if t.ear == 0 { 'L' } else { 'R' })
                    .collect::<String>()
            );
        }
    }
}

#[test]
fn prior_thresholds_change_which_ear_leads_even_with_identical_frequencies() {
    let lead = |right| {
        let mut s = session();
        for level in [-75, right] {
            s.record(s.next().unwrap(), level);
        }
        s.next().unwrap().ear
    };
    assert_ne!(lead(-75), lead(-70));
}

#[test]
fn answers_control_each_ears_route_and_catches_across_resume() {
    let mut s = session();
    s.version = 4;
    s.first = 1;
    let mut catches = Vec::new();
    for done in 0..18 {
        let t = s.next().unwrap();
        if done % 2 == 1 {
            assert_ne!(s.plan()[done - 1].ear, t.ear);
        }
        let expected = [
            [1000, 2000, 3000, 500, 4000, 8000, 250, 6000, 1000],
            [1000, 2000, 4000, 500, 3000, 6000, 250, 8000, 1000],
        ];
        assert_eq!(t.hz, expected[t.ear][done / 2]);
        let catch = s.catch_before(&s.plan(), done);
        s = Session::decode(&s.value()).unwrap();
        assert_eq!(s.next(), Some(t));
        assert_eq!(s.catch_before(&s.plan(), done), catch);
        if let Some(trial) = catch {
            assert!((2..=3).contains(&trial));
            assert_eq!(done / 4, catches.len());
            catches.push((done % 4, trial));
        }
        let level = match (t.ear, t.hz) {
            (0, 2000) => -60,
            (1, 4000) => -55,
            (0, 4000) | (1, 2000) => -65,
            _ => -70,
        };
        s.record(t, level);
    }
    assert!(s.next().is_none());
    assert_eq!(catches.len(), 4);
    assert!(catches.iter().any(|c| c.0 != catches[0].0));
    assert!(catches.iter().any(|c| c.1 != catches[0].1));
}

#[test]
fn both_ears_get_only_triggered_extensions_and_retest_last() {
    let mut s = session();
    s.first = 1;
    assert_eq!(
        s.next(),
        Some(Task {
            ear: 1,
            hz: 1000,
            retest: false
        })
    );
    for _ in 0..16 {
        let t = s.next().unwrap();
        let level = match (t.ear, t.hz) {
            (0, 500) => -50,
            (1, 2000) => -50,
            _ => -70,
        };
        s.record(t, level);
        s.bounds
            .insert(t, [-30, -10, 10, 30].map(|x| level * 10 + x));
    }
    assert_eq!(s.plan().len(), 24);
    let mut resumed = Session::decode(&s.value()).unwrap();
    for f in [1500, 750, 375, 1000] {
        let lead = resumed.next().unwrap().ear;
        for ear in [lead, 1 - lead] {
            let t = resumed.next().unwrap();
            assert_eq!(
                t,
                Task {
                    ear,
                    hz: f,
                    retest: f == 1000
                }
            );
            resumed.record(t, -70);
        }
    }
    assert!(resumed.next().is_none());
    assert!(!retest_flag(5));
    assert!(retest_flag(10));
}
#[test]
fn interpolation_stays_between_endpoints() {
    let mut s = session();
    while let Some(t) = s.next() {
        s.record(t, -65)
    }
    let b = bands(&s);
    assert_eq!(b.iter().filter(|b| !b.measured).count(), 3);
    for w in b.windows(3).filter(|w| !w[1].measured) {
        let [a, m, z] = [0, 1, 2].map(|i| w[i].gain[0]);
        assert!((a.min(z)..=a.max(z)).contains(&m));
        assert!((w[1].hz.powi(2) - w[0].hz * w[2].hz).abs() < 1e-7);
    }
    assert!((b[1].q - 1. / (2f64.powf(0.25) - 2f64.powf(-0.25))).abs() < 1e-10);
}
#[test]
fn atomic_state_replacement_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = env::temp_dir().join(format!("adaptsound-test-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let target = dir.join("state.json");
    let mut s = session();
    atomic(&target, &s.value()).unwrap();
    s.record(s.next().unwrap(), -60);
    atomic(&target, &s.value()).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&target).unwrap()).unwrap(),
        s.value()
    );
    assert_eq!(
        fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        0o600
    );
    fs::remove_file(target).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn unanswered_trials_replay_without_advancing_the_search() {
    #[derive(Default)]
    struct Repeat {
        previous: Option<Trial>,
        answered: usize,
    }
    impl Player for Repeat {
        fn play(&mut self, t: Trial, _: &mut dyn Console) -> Result<Option<bool>> {
            if let Some(previous) = self.previous.take() {
                assert!(t.replay && (275..=325).contains(&t.gap_ms));
                assert_eq!(t.task, previous.task);
                assert_eq!(t.db, previous.db);
                assert_eq!(t.silent, previous.silent);
                self.answered += 1;
                Ok(Some(!t.silent && t.db >= listener(t.task)))
            } else {
                assert!(!t.replay);
                self.previous = Some(t);
                Ok(None)
            }
        }
    }
    let mut player = Repeat::default();

    let mut s = session();
    Test {
        player: &mut player,
        keys: &mut Mock::default(),
        random: File::open("/dev/zero").unwrap(),
    }
    .run(&mut s, |_| Ok(()))
    .unwrap();
    assert!(player.answered > 0);
    assert_eq!(s.value(), simulate(session()).value());
}

#[test]
fn clearer_practice_does_not_replace_threshold_search() {
    struct Practice(Vec<i32>, i32);
    impl Player for Practice {
        fn play(&mut self, t: Trial, _: &mut dyn Console) -> Result<Option<bool>> {
            self.0.push(t.db);
            assert_eq!(t.task.hz, 1000);
            assert!(!t.silent && !t.replay);
            Ok(Some(t.db >= self.1))
        }
    }
    for (level, expected) in [
        (-85, vec![-75, -90, -85]),
        (-70, vec![-75, -70, -80, -75, -70]),
    ] {
        let mut p = Practice(vec![], level);
        let mut s = session();
        let result = Test {
            player: &mut p,
            keys: &mut Mock::default(),
            random: File::open("/dev/zero").unwrap(),
        }
        .run(&mut s, |_| Err(Error::Pause));
        assert!(matches!(result, Err(Error::Pause)));
        assert!(p.0.starts_with(&expected));
        assert_eq!(s.ears[0][&1000], level);
    }
}

#[path = "compare.rs"]
mod compare;

#[test]
fn undo_reasks_each_answer_and_rewinds_saved_tracks() {
    // Capture a clean run, then undo every answer once, including the last.
    #[derive(Default)]
    struct Script {
        trials: Vec<(Task, i32, bool)>,
        replay: bool,
        step: usize,
    }
    impl Player for Script {
        fn play(&mut self, t: Trial, _: &mut dyn Console) -> Result<Option<bool>> {
            let trial = (t.task, t.db, t.silent);
            let answer = !t.silent && t.db >= listener(t.task);
            if !self.replay {
                self.trials.push(trial);
                return Ok(Some(answer));
            }
            // Undo with no history first, then answer / undo / correct.
            // The final undo is handled by finish() instead of play().
            let step = self.step;
            self.step += 1;
            if step == 0 || (step % 3 == 2 && step / 3 + 1 < self.trials.len()) {
                return Err(Error::Undo);
            }
            assert_eq!(trial, self.trials[(step - 1) / 3]);
            // Supply a wrong answer on practice and catches before correcting it.
            let wrong = step % 3 == 1 && (step == 1 || t.silent);
            Ok(Some(answer ^ wrong))
        }
    }
    struct LastAnswer(bool);
    impl Console for LastAnswer {
        fn poll(&mut self) -> Result<Option<bool>> {
            Ok(None)
        }
        fn finish(&mut self) -> Result<()> {
            if std::mem::take(&mut self.0) {
                Err(Error::Undo)
            } else {
                Ok(())
            }
        }
    }
    let mut script = Script::default();
    let mut expected = vec![session().value()];
    for replay in [false, true] {
        script.replay = replay;
        let mut s = session();
        let mut last = LastAnswer(replay);
        let mut rewinds = 0;
        let mut previous = 0;
        Test {
            player: &mut script,
            keys: &mut last,
            random: File::open("/dev/zero").unwrap(),
        }
        .run(&mut s, |s| {
            let checkpoint = s.value();
            let n = checkpoint["results"].as_array().unwrap().len();
            if replay {
                assert_eq!(Session::decode(&checkpoint).unwrap().value(), checkpoint);
                assert_eq!(checkpoint, expected[n]);
                rewinds += usize::from(previous > n);
            } else {
                expected.push(checkpoint);
            }
            previous = n;
            Ok(())
        })
        .unwrap();
        if replay {
            assert!(!last.0);
            assert_eq!(rewinds, expected.len() - 2);
            assert_eq!(s.value(), *expected.last().unwrap());
            assert_eq!(script.step, script.trials.len() * 3);
        }
    }
}

#[test]
fn repeated_undo_stops_at_resume_boundary() {
    struct Edit(usize);
    impl Player for Edit {
        fn play(&mut self, t: Trial, _: &mut dyn Console) -> Result<Option<bool>> {
            self.0 += 1;
            match self.0 {
                1 => Ok(Some(true)),
                2 => Ok(Some(false)),
                3..=5 => Err(Error::Undo),
                _ => {
                    assert_eq!((t.task.ear, t.db), (1, PRACTICE));
                    Err(Error::Pause)
                }
            }
        }
    }
    let mut s = session();
    s.record(s.next().unwrap(), -75);
    let checkpoint = s.value();
    let result = Test {
        player: &mut Edit(0),
        keys: &mut Mock::default(),
        random: File::open("/dev/zero").unwrap(),
    }
    .run(&mut s, |_| panic!("cannot change a prior session"));
    assert!(matches!(result, Err(Error::Pause)));
    assert_eq!(checkpoint, s.value());
}

#[test]
fn adaptive_checkpoint_retains_uncertainty_and_rejects_corruption() {
    let s = simulate(session());
    assert_eq!(s.bounds.len(), s.plan().len());
    assert_eq!(Session::decode(&s.value()).unwrap().bounds, s.bounds);
    let mut v = s.value();
    v["results"][0][4] = json!([-800, -700, -850, -600]);
    assert!(Session::decode(&v).is_none());
    v["results"][0][4] = Value::Null;
    assert!(Session::decode(&v).is_none());
    let mut v = s.value();
    v["results"][0][3] = json!(-39);
    assert!(Session::decode(&v).is_none());
}

#[test]
fn borderline_extension_is_bilateral_and_stable_across_resume() {
    for (version, gap, extra) in [
        (7, 19, false),
        (8, 17, false),
        (8, 18, true),
        (8, 19, true),
        (8, 20, true),
    ] {
        let mut s = session();
        s.version = version;
        for _ in 0..16 {
            let t = s.next().unwrap();
            let level = if t.hz == 2000 && t.ear == 1 {
                -75 + gap
            } else {
                -75
            };
            s.record(t, level);
            s.bounds
                .insert(t, [-30, -10, 10, 30].map(|q| 10 * level + q));
        }
        let restored = Session::decode(&s.value()).unwrap();
        assert_eq!(s.plan(), restored.plan());
        assert_eq!(
            restored.plan().iter().filter(|t| t.hz == 1500).count(),
            if extra { 2 } else { 0 }
        );
    }
}

#[test]
fn retest_evidence_is_reserved_for_large_or_borderline_differences() {
    let count = |other| {
        let peer = BTreeMap::from([(2000, other)]);
        let mut n = 0;
        let r = crate::bayes::measure(&BTreeMap::new(), 2000, START, false, Some(&peer), |db| {
            n += 1;
            Ok(db >= -85)
        })
        .unwrap();
        assert!(r.db.abs_diff(-85) <= 1);
        assert!(n <= crate::bayes::MAX_PROBES);
        n
    };
    assert_eq!(count(-85), count(-70));
    assert!(count(-45) >= count(-85) + 5);
}

#[test]
fn retest_changes_adjust_ranges_without_rewriting_readings_or_schedule() {
    let mut s = simulate(session());
    let raw = s.bounds.clone();
    let initial = s.ears.clone();
    let plan = s.plan();
    let first = plan[0];
    let last = plan[plan.len() - 3];
    let baseline = [0, 1].map(|e| s.ears[e][&1000]);
    s.noise = -4000;
    s.repeat = baseline.map(Some);
    let stable = s.intervals();
    for shift in [-8, 8] {
        s.repeat = baseline.map(|db| Some(db + shift));
        let changed = s.intervals();
        assert_eq!(s.calibration().drift, f64::from(shift));
        let (side, fixed) = if shift > 0 { (0, 3) } else { (3, 0) };
        assert_eq!(stable[&last][fixed], changed[&last][fixed]);
        assert!(stable[&last][side].abs_diff(changed[&last][side]) > 65);
        assert!(stable[&first][side].abs_diff(changed[&first][side]) < 5);
        assert_eq!(s.ears, initial);
        assert_eq!(s.bounds, raw);
        assert_eq!(s.plan(), plan);
    }
    s.repeat = [Some(baseline[0] + 7), Some(baseline[1] - 7)];
    assert_eq!(s.calibration().drift, 0.);
    s.noise = 6000;
    let noisy = s.intervals();
    for (t, b) in stable {
        assert!(noisy[&t][0] < b[0] && noisy[&t][3] > b[3]);
        assert!(noisy[&t].is_sorted());
    }
    let mut v = s.value();
    v["noise"] = json!(i32::MIN);
    assert!(Session::decode(&v).is_none());
    s.version = 7;
    assert_eq!(s.intervals(), raw);
    assert!(s.value().get("noise").is_none());
}

#[test]
fn calibration_is_conservative_at_playback_limits() {
    let c = Calibration {
        widening: 1.7,
        drift: 10.,
    };
    let b = c.adjust([-1190, -1180, -1160, -1150], 1.);
    assert_eq!(b[0], FLOOR * 10);
    assert!(b.is_sorted());
    let c = Calibration { drift: -10., ..c };
    let b = c.adjust([-450, -440, -420, -410], 1.);
    assert_eq!(b[3], (CEILING - 5) * 10);
    assert!(b.is_sorted());
}
