use super::*;
use crate::{dsp::*, preset::Effects, tester::*};
use std::cell::RefCell;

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
impl Volume for Mock {
    fn full(&mut self) -> Result<()> {
        self.calls += 1;
        Ok(())
    }
    fn restore(&mut self) -> Result<()> {
        self.paused = true;
        Ok(())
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
    let (mut player, mut keys, mut volume) = (Mock::default(), Mock::default(), Mock::default());
    Test {
        player: &mut player,
        keys: &mut keys,
        volume: &mut volume,
        random: File::open("/dev/zero").unwrap(),
    }
    .run(&mut s, |s| {
        assert_eq!(Session::decode(&s.value()).unwrap().next(), s.next());
        Ok(())
    })
    .unwrap();
    assert_eq!(player.calls, volume.calls);
    if s.bayesian {
        assert_eq!(player.calls, 113);
    } else {
        assert_eq!(
            player.calls,
            if s.ear_order == EarOrder::Blocked {
                135
            } else {
                134
            }
        );
    }
    assert!(volume.paused);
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
    assert_eq!(s.ears[0].len(), 9);
    assert_eq!(s.ears[1][&375], -55);
    assert_eq!(s.repeat, [Some(-75), Some(-70)]);
    assert_eq!((s.catches, s.false_alarms), (5, 0));
    let b = bands(&s);
    let h = analyze(&b, 48000, false).unwrap();
    let strict = analyze(&b, 48000, true).unwrap();
    assert_eq!(h.input, -h.peak[0].max(h.peak[1]));
    assert_eq!(strict.input, -h.l1[0].max(h.l1[1]));
    assert!(strict.input < h.input);
    s.report(&b, &h, false);
}
#[test]
fn pause_restores_volume() {
    let mut vol = Mock::default();
    let mut s = session();
    let result = Test {
        player: &mut Mock::default(),
        keys: &mut Mock {
            paused: true,
            ..Mock::default()
        },
        volume: &mut vol,
        random: File::open("/dev/zero").unwrap(),
    }
    .run(&mut s, |_| panic!());
    assert!(matches!(result, Err(Error::Pause)));
    assert!(vol.paused && s.ears[0].is_empty());
}
#[test]
fn starting_levels_use_only_same_ear_neighbors_and_respect_bounds() {
    let mut s = session();
    let start = |s: &Session, hz| {
        s.start(Task {
            ear: 0,
            hz,
            retest: hz == 1000,
        })
    };
    s.ears[1].insert(750, -40);
    assert_eq!(start(&s, 750), START);
    s.ears[0].insert(1000, -75);
    assert_eq!(start(&s, 500), -80);
    assert_eq!(start(&s, 2000), -80);
    s.ears[0].extend([(500, -90), (2000, -40)]);
    assert_eq!(start(&s, 250), START);
    assert_eq!(start(&s, 3000), -65);
    assert_eq!(start(&s, 1000), -80);
    s.ears[0].insert(1000, -60);
    // Log spacing puts 750 Hz 58.5% of the way from 500 to 1000 Hz.
    // The prediction rounds from -72.45 to -70 before stepping down.
    assert_eq!(start(&s, 750), -75);
}
#[test]
fn staircase_ignores_descending_and_counts_misses() {
    let mut trials = vec![];
    // Start with a descending hit at -65, then hit/miss/hit on ascent.
    let got = threshold(-65, |db| {
        trials.push(db);
        Ok(db >= -65 && trials.len() != 7)
    })
    .unwrap();
    assert_eq!(got, -65);
    assert_eq!(trials, [-65, -75, -70, -65, -75, -70, -65, -60, -70, -65]);
}
#[test]
fn level_limits_are_exclusive() {
    let mut hi = START;
    assert!(matches!(
        threshold(START, |v| {
            hi = v;
            Ok(false)
        }),
        Err(Error::Limit)
    ));
    assert_eq!(hi, CEILING - 5);
    assert!(matches!(threshold(START, |_| Ok(true)), Err(Error::Limit)));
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
    let mut s = simulate(session());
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
    assert_eq!(analyze(&[b], 44100, false).unwrap().input, 0.);
}
#[test]
fn schema_and_order() {
    let b = Band {
        hz: 1000.,
        q: 2.,
        gain: [0., 5.],
        measured: true,
    };
    let v = preset::preset(&[b], -5., true);
    let o = &v["output"];
    assert_eq!(o["plugins_order"], json!(["equalizer#0", "limiter#0"]));
    let eq = &o["equalizer#0"];
    assert_eq!(eq.as_object().unwrap().len(), 12);
    assert_eq!(eq["mode"], "IIR");
    assert_eq!(eq["split-channels"], true);
    assert_eq!(eq["left"]["band0"]["gain"], 0.);
    assert_eq!(
        eq["right"]["band0"],
        json!({"type":"Bell","mode":"APO (DR)","slope":"x1",
        "frequency":1000.,"gain":5.,"solo":false,"mute":false,"width":4.,"q":2.})
    );
    assert_eq!(o["limiter#0"].as_object().unwrap().len(), 25);
    assert_eq!(o["limiter#0"]["gain-boost"], false);
    let v = preset::preset(&[b], -5., false);
    assert!(v["output"].get("limiter#0").is_none());
    assert_eq!(v["output"]["plugins_order"], json!(["equalizer#0"]));
}
struct FakeEE(RefCell<Vec<String>>, Option<&'static str>);
impl Effects for FakeEE {
    fn call(&self, args: &[&str]) -> Option<String> {
        self.0.borrow_mut().push(args.join(" "));
        self.1.map(String::from)
    }
}
#[test]
fn one_load_only() {
    let path = Path::new("Cargo.toml");
    for (help, reply, ok, n) in [
        (
            "--last-loaded-preset <preset-type>",
            Some("Demo\n"),
            true,
            2,
        ),
        (
            "--last-loaded-preset <preset-type>",
            Some("Demo 2"),
            false,
            2,
        ),
        (
            "--last-loaded-presets",
            Some("input: Other\noutput: Demo"),
            true,
            2,
        ),
        ("--presets", Some("Demo"), false, 1),
        ("--last-loaded-preset <preset-type>", None, false, 1),
    ] {
        let ee = FakeEE(RefCell::default(), reply);
        assert_eq!(preset::load(&ee, help, "Demo", path).is_ok(), ok);
        let calls = ee.0.borrow();
        assert_eq!(calls.len(), n);
        assert_eq!(calls[0], "-l Demo");
        assert_eq!(calls.iter().filter(|s| s.starts_with("-l ")).count(), 1);
    }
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
    v["version"] = json!(6);
    assert!(Session::decode(&v).is_none());
}

#[test]
fn legacy_sessions_keep_the_original_order_and_match_simulated_thresholds() {
    let mut v = session().value();
    v["version"] = json!(1);
    let old = Session::decode(&v).unwrap();
    assert_eq!(old.plan()[1].hz, 2000);
    let old = simulate(old);
    let new = simulate(session());
    assert_eq!(old.ears, new.ears);
    assert_eq!(old.repeat, new.repeat);
    assert_eq!(old.catches, new.catches);
}

#[test]
fn varied_leads_follow_answers_and_preserve_each_ears_sequence() {
    for bayesian in [false, true] {
        for first in [0, 1] {
            let mut s = session();
            s.first = first;
            s.bayesian = bayesian;
            let mut fixed = session();
            fixed.first = first;
            fixed.bayesian = bayesian;
            fixed.ear_order = EarOrder::Alternating;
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
                "Bayesian {bayesian}, first {first}: {}",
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
            assert!((2..=5).contains(&trial));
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
fn unanswered_trials_replay_without_advancing_the_staircase() {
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
    let mut volume = Mock::default();
    let mut s = session();
    Test {
        player: &mut player,
        keys: &mut Mock::default(),
        volume: &mut volume,
        random: File::open("/dev/zero").unwrap(),
    }
    .run(&mut s, |_| Ok(()))
    .unwrap();
    assert_eq!(volume.calls, player.answered * 2);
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
            volume: &mut Mock::default(),
            random: File::open("/dev/zero").unwrap(),
        }
        .run(&mut s, |_| Err(Error::Pause));
        assert!(matches!(result, Err(Error::Pause)));
        assert!(p.0.starts_with(&expected));
        assert_eq!(s.ears[0][&1000], level);
    }
}

#[test]
fn bayesian_report() {
    let mut s = Session::prompt(|_, default| Ok(default.into())).unwrap();
    s.bayesian = true;
    let s = simulate(s);
    let old = simulate(Session::prompt(|_, default| Ok(default.into())).unwrap());
    assert_eq!(s.ears, old.ears);
    assert_eq!(s.repeat, old.repeat);
    assert_eq!(s.catches, old.catches);
    assert!(Session::decode(&s.value()).unwrap().bayesian);
    let b = bands(&s);
    for (a, b) in b.iter().zip(bands(&old)) {
        assert_eq!(a.gain, b.gain);
    }
    s.report(&b, &analyze(&b, 48000, false).unwrap(), false);
}

#[path = "compare.rs"]
mod compare;
