// Appended to the same Listener driver in all temporary checkouts.
#[test]
fn paired_rows() {
    let out = std::path::PathBuf::from(env::var_os("ROWS").unwrap());
    std::thread::scope(|scope| {
        for worker in 0..8 {
            let path = out.join(worker.to_string());
            scope.spawn(move || {
                let mut file = io::BufWriter::new(File::create(path).unwrap());
                for (first, cases, size) in [
                    (20000, 8, 2000),
                    (40000, 8, 2000),
                    (180000, 14, 2000),
                    (300000, 18, 2000),
                ] {
                    for case in 0..cases {
                        let start = first + case * size;
                        for id in (start + worker..start + size).step_by(8) {
                            let (l, result) = run(id, case);
                            write!(file, "{first} {case} {id} {}", l.count).unwrap();
                            if let Some(s) = result {
                                let filters = fit(&s, 48000).unwrap();
                                let anchor = l.truth[0][4].min(l.truth[1][4]) - shape(1000);
                                let intervals = s.intervals();
                                let mut hit = [0; 2];
                                let mut score = [0.; 2];
                                let mut ext = [0; 2];
                                let mut hard = [0; 2];
                                let mut alerts = [0; 2];
                                let mut positives = [0; 2];
                                for i in [1, 3, 5] {
                                    let needed =
                                        l.truth.iter().any(|a| (a[i - 1] - a[i + 1]).abs() >= 20.);
                                    positives[0] += usize::from(needed);
                                    if s.ears[0].contains_key(&FREQ[i]) != needed {
                                        ext[needed as usize] += 1;
                                    }
                                }
                                let (mut width, mut gain, mut mse) = (0., 0., 0.);
                                for i in CORE {
                                    let hz = FREQ[i];
                                    let real = (l.truth[0][i] - l.truth[1][i]).abs() >= 40.;
                                    positives[1] += usize::from(real);
                                    let flag = s.ears[0][&hz].abs_diff(s.ears[1][&hz]) >= 40;
                                    let [a, b] = [0, 1].map(|ear| {
                                        intervals[&Task {
                                            ear,
                                            hz,
                                            retest: false,
                                        }]
                                    });
                                    let caution =
                                        HAS_CAUTION && (a[3] - b[0]).max(b[3] - a[0]) >= 400;
                                    if flag != real {
                                        hard[real as usize] += 1;
                                    }
                                    if (flag || caution) != real {
                                        alerts[real as usize] += 1;
                                    }
                                    for ear in 0..2 {
                                        let t = Task {
                                            ear,
                                            hz,
                                            retest: false,
                                        };
                                        let actual = l.truth[ear][i];
                                        let b = intervals[&t].map(|v| v as f64 / 10.);
                                        for k in 0..2 {
                                            let (lo, hi) = (b[k], b[3 - k]);
                                            score[k] += hi - lo
                                                + [20., 4.][k]
                                                    * (lo - actual).max(actual - hi).max(0.);
                                            hit[k] +=
                                                usize::from((b[k]..=b[3 - k]).contains(&actual));
                                        }
                                        width += b[3] - b[0];
                                        let error = s.ears[ear][&hz] as f64 - actual;
                                        write!(file, " {error:.7}").unwrap();
                                        let ideal =
                                            (0.5 * (actual - shape(hz) - anchor)).clamp(-6., 6.);
                                        let db = response(&filters, ear, hz as f64, 48000) - ideal;
                                        gain += db.abs();
                                        mse += db * db;
                                    }
                                }
                                let warnings = (0..2)
                                    .filter(|&e| {
                                        retest_flag(s.repeat[e].unwrap().abs_diff(s.ears[e][&1000]))
                                    })
                                    .count();
                                write!(
                                    file,
                                    " {gain} {mse} {} {} {width} {warnings} {} {}",
                                    hit[0], hit[1], s.false_alarms, s.catches
                                )
                                .unwrap();
                                write!(file, " {} {}", score[0], score[1]).unwrap();
                                for pair in [ext, hard, alerts, positives] {
                                    write!(file, " {} {}", pair[0], pair[1]).unwrap();
                                }
                            }
                            writeln!(file).unwrap();
                        }
                    }
                }
            });
        }
    });
}
