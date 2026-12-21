# Bayesian mode compared with modified Hughson–Westlake

The experimental `--bayesian` mode used **17.1% fewer presentations** on average in a paired simulation. Average threshold and per-band gain errors were slightly lower. Large individual errors and missed extension triggers were a little more frequent. These results support offering a faster option but cannot establish equivalent accuracy on people. The conventional method remains the default.

## Results

Each method ran the same 16,000 virtual listeners. Both finished 15,917 pairs. The table uses those pairs for trial counts and accuracy. It counts failures separately across all attempts. Counts include both ears, familiarization, silent catches, triggered extensions and retests. The simulated listener answers on the first presentation. Replays and elapsed time on a real device are unknown.

| Metric | Conventional | Bayesian |
|---|---:|---:|
| Mean presentations | 165.43 | 137.15 |
| Mean absolute threshold error | 2.543 dB | 2.456 dB |
| Mean signed error (estimate minus truth) | +2.208 dB | +2.104 dB |
| 95th percentile absolute error | 6.36 dB | 6.18 dB |
| Threshold errors over 5 dB | 13.30% | 12.00% |
| Threshold errors over 10 dB | 0.16% | 0.19% |
| Mean absolute Bell gain error | 0.653 dB | 0.635 dB |
| Extra / missed interoctave triggers | 801 / 80 | 770 / 90 |
| Extra / missed 40 dB flags | 225 / 168 | 177 / 151 |
| 1 kHz retest warnings | 596 | 420 |
| Incomplete tests | 68 | 21 |

The original over-ear example took **134 vs 113 presentations** with identical thresholds, gains, asymmetry flags and modeled headroom. The earlier goal of 70–90 presentations was too optimistic for the confirmation rules retained here.

Each pair of numbers below gives the conventional result first and Bayesian second. Each row started with 2,000 listeners.

| Synthetic case | Completed pairs | Mean presentations | Threshold error (dB) | Gain error (dB) | Errors over 10 dB |
|---|---:|---:|---:|---:|---:|
| Consistent, on grid | 2000 | 113.11 / 93.93 | 0.000 / 0.000 | 0.000 / 0.000 | 0.00% / 0.00% |
| Smooth | 2000 | 152.95 / 126.58 | 2.838 / 2.726 | 0.768 / 0.740 | 0.03% / 0.02% |
| Single-frequency dip | 1994 | 162.25 / 136.11 | 2.823 / 2.731 | 0.743 / 0.722 | 0.08% / 0.07% |
| Unequal ears | 1985 | 168.14 / 136.80 | 2.739 / 2.547 | 0.450 / 0.443 | 0.04% / 0.06% |
| Irregular | 2000 | 208.87 / 176.10 | 2.903 / 2.776 | 0.574 / 0.538 | 0.09% / 0.09% |
| Frequent lapses | 1947 | 188.81 / 151.92 | 3.208 / 3.219 | 1.060 / 1.061 | 0.92% / 1.14% |
| 42 dB asymmetry | 1994 | 168.34 / 143.67 | 2.800 / 2.719 | 0.747 / 0.716 | 0.06% / 0.07% |
| Linear response curve | 1997 | 161.57 / 132.48 | 3.053 / 2.948 | 0.892 / 0.870 | 0.05% / 0.06% |

The largest tradeoff was in the frequent-lapse group. Errors above 10 dB rose from 0.92% to 1.14%, and 53 of the 2,000 pairs failed to finish on at least one method. In the single-frequency dip case, average error at the affected point fell from 2.558 to 2.410 dB, but missed extension triggers rose from 7 to 15. In the 42 dB asymmetry case, missed flags fell from 159 to 144. No masking or acoustic cross-hearing was simulated.

## Effect of varying the ear order

Rerunning all 16,000 cases with the new ear selection produced the same reported results in every group as strict alternation. The simulation assigns response variation by ear, frequency and visit, so it cannot evaluate attention, fatigue or how switching sides feels. The original Bayesian example now starts `L R R L L R L R R L` when starting on the left. Each letter represents a completed threshold.

## Reproduce the comparison

Run these silent tests from the checkout. The first prints the two presentation counts and the Bayesian audiogram. The second runs the longer simulation separately from routine tests.

```sh
cargo test --locked --release bayesian_report -- --nocapture
cargo test --locked --release compare_methods -- --ignored --nocapture
```

The simulation in `src/compare.rs` uses the production scheduling, threshold searches, level bounds and gain mapping with mock playback. It uses deterministic draws keyed by listener, ear, frequency, retest status, silent status and visit number. The two methods see the same draws at matching visits. Development used IDs 0–499 and 10000–17999. The table uses IDs 20000–35999. Rust 1.99.1 on x86-64 Linux reproduced the results in optimized test and release builds. The standard library's [DefaultHasher](https://doc.rust-lang.org/std/hash/struct.DefaultHasher.html) can change across Rust releases.

These synthetic distributions are engineering stress tests. The eight cases have equal starting weights and no assumed population prevalence. The basic curve combines a random offset and slope with a quadratic term in octaves from 1 kHz and local variation. Levels are limited to −95 through −50 dBFS. The consistent case rounds to 5 dB and always answers yes at or above the true level. Other cases normally use a logistic response with scale 1.6 dB and a 1% error floor at either extreme. The smooth case removes that floor. The dip raises one right-ear threshold by up to 25 dB. Unequal ears use a 22 dB offset before local variation and limits. The irregular case samples each level independently. Frequent lapses use a 2.5 dB scale and 5% floor. The asymmetry case fixes one point at −92 and −50 dBFS. The last case uses a linear transition over 10 dB with response probabilities from 1% to 97%.

Accuracy uses the known continuous generating levels at all eight mandatory frequencies in each ear. Optional frequencies are evaluated separately by comparing extension triggers. Gain error compares the actual boost+cut controls against half-gain with a ±6 dB cap computed from the true levels, including the shared anchor. It excludes interpolated controls and the acoustic output. The positive bias partly reflects comparing 5 dB first-audible steps with a continuous response midpoint. Retests use unchanged underlying levels. Incomplete tests stop at a level or consistency limit. Neither self-reported human reliability nor perceived EQ quality can be inferred from the averages.
