# Bayesian hearing test simulation

The Bayesian search used **20.0% fewer presentations** than the retired modified Hughson–Westlake test. Mean absolute error improved slightly. Individual errors above 10 dB were slightly more frequent, especially with inconsistent answers. These simulations cannot establish equivalent accuracy on people.

## Paired results

Each method attempted the same 16,000 virtual listeners. Both finished 15,927 pairs. Trial counts and accuracy below use these pairs. Incomplete tests count all attempts. Presentations include practice, silent catches, both ears, extensions and final retests. The simulated listener always answers on the first presentation. The simulation measures neither repeat listening nor time.

| Metric | Historical test | Bayesian only |
|---|---:|---:|
| Mean presentations | 165.44 | 132.30 |
| Mean absolute threshold error | 2.543 dB | 2.442 dB |
| Mean signed error (estimate minus truth) | +2.208 dB | +2.093 dB |
| 95th percentile absolute error | 6.36 dB | 6.15 dB |
| Threshold errors over 5 dB | 13.30% | 11.84% |
| Threshold errors over 10 dB | 0.16% | 0.18% |
| Mean absolute Bell gain error | 0.653 dB | 0.632 dB |
| Extra / missed interoctave triggers | 802 / 80 | 770 / 92 |
| Extra / missed 40 dB flags | 225 / 168 | 175 / 134 |
| 1 kHz retest warnings | 598 | 386 |
| Incomplete tests | 68 | 7 |

The over-ear example took **134 vs 113 presentations**, with identical thresholds, gains, asymmetry flags and modeled headroom. The chosen starting ear and previous results vary the lead ear deterministically. Because response variation is keyed to each ear and frequency, this experiment cannot measure the effect of switching sides on concentration or fatigue.

Each pair below gives the historical result first and Bayesian second. Each group started with 2,000 listeners.

| Synthetic case | Completed pairs | Mean presentations | Threshold error (dB) | Gain error (dB) | Errors over 10 dB |
|---|---:|---:|---:|---:|---:|
| Consistent, on grid | 2000 | 113.11 / 93.93 | 0.000 / 0.000 | 0.000 / 0.000 | 0.00% / 0.00% |
| Smooth | 2000 | 152.95 / 123.50 | 2.838 / 2.709 | 0.768 / 0.739 | 0.03% / 0.02% |
| Single-frequency dip | 1994 | 162.25 / 131.71 | 2.823 / 2.720 | 0.743 / 0.720 | 0.08% / 0.07% |
| Unequal ears | 1985 | 168.14 / 133.15 | 2.739 / 2.545 | 0.450 / 0.442 | 0.04% / 0.05% |
| Irregular | 2000 | 208.87 / 168.68 | 2.903 / 2.755 | 0.574 / 0.539 | 0.09% / 0.08% |
| Frequent lapses | 1957 | 188.83 / 141.44 | 3.208 / 3.191 | 1.059 / 1.048 | 0.92% / 1.10% |
| 42 dB asymmetry | 1994 | 168.34 / 137.99 | 2.800 / 2.703 | 0.747 / 0.711 | 0.06% / 0.07% |
| Linear response curve | 1997 | 161.57 / 128.20 | 3.053 / 2.932 | 0.892 / 0.868 | 0.05% / 0.06% |

All seven incomplete Bayesian tests came from the frequent-lapse group. In the single-frequency dip case, average error at the affected point fell from 2.558 to 2.393 dB, while missed extension triggers rose from 7 to 15. In the 42 dB asymmetry case, missed flags fell from 159 to 126. No masking or acoustic cross-hearing was simulated.

## Removing the fallback

The earlier hybrid invoked its fallback 12,824 times across the 16,000 sessions. Simply continuing the information-gain search for up to 40 probes left 169 sessions incomplete. Prioritizing the missing side of the confirmation check after 12 probes cut that to seven. The search retains all previous evidence and keeps the same stopping criteria.

We used these cases to refine the search, then repeated the comparison with **16,000 fresh listener IDs** (40000–55999). Both methods finished 15,942 pairs. Presentations averaged 165.41 vs 132.34, threshold errors 2.547 vs 2.444 dB and gain errors 0.656 vs 0.633 dB. Errors above 10 dB occurred in 0.13% vs 0.17% of measurements. There were 53 vs 6 incomplete sessions.

## Reproduce

Run these silent tests in the current checkout. The first prints the example audiogram. The second includes **all** completed Bayesian sessions, including those the historical test could not finish. It measured 15,993 completions, 132.35 presentations on average and 2.445 dB mean absolute error.

```sh
cargo test --locked --release simulated_report -- --nocapture
cargo test --locked --release simulate_listeners -- --ignored --nocapture
```

For the paired table, use the historical comparison harness in a temporary directory with the current Bayesian search. The historical algorithm exists only in Git history. For the fresh comparison, change the starting ID in the temporary copy of `src/compare.rs` from 20000 to 40000.

```sh
scratch=$(mktemp -d)
git archive e86e211 Cargo.toml Cargo.lock src | tar -xf - -C "$scratch"
cp src/bayes.rs "$scratch/src/"
(cd "$scratch" && CARGO_PROFILE_TEST_OPT_LEVEL=2 cargo test --locked compare_methods -- --ignored --nocapture)
```

The simulation in `src/compare.rs` uses the production scheduler, level bounds and gain mapping with mock playback. Deterministic draws depend on listener, ear, frequency, retest status, silent status and visit number. Matching visits use the same draws. The table uses IDs 20000–35999. Results were computed with Rust 1.99.1 on x86-64 Linux. The standard library's [DefaultHasher](https://doc.rust-lang.org/std/hash/struct.DefaultHasher.html) can change across Rust releases.

These synthetic distributions are engineering stress tests. The eight cases have equal starting weights and no assumed population prevalence. The basic curve combines a random offset and slope with a quadratic term in octaves from 1 kHz and local variation. Levels are limited to −95 through −50 dBFS. The consistent case rounds to 5 dB and always answers yes at or above the true level. Other cases normally use a logistic response with scale 1.6 dB and a 1% error floor at either extreme. The smooth case removes that floor. The dip raises one right-ear threshold by up to 25 dB. Unequal ears use a 22 dB offset before local variation and limits. The irregular case samples each level independently. Frequent lapses use a 2.5 dB scale and 5% floor. The asymmetry case fixes one point at −92 and −50 dBFS. The last case uses a linear transition over 10 dB with response probabilities from 1% to 97%.

Accuracy uses the known continuous generating levels at all eight mandatory frequencies in each ear. Optional frequencies are evaluated separately by comparing extension triggers. Gain error compares the actual boost+cut controls against half-gain with a ±6 dB cap computed from the true levels, including the shared anchor. It excludes interpolated controls and the acoustic output. The positive bias partly reflects comparing 5 dB first-audible steps with a continuous response midpoint. Retests use unchanged underlying levels. Incomplete tests stop at a level or consistency limit. Neither self-reported human reliability nor perceived EQ quality can be inferred from the averages.
