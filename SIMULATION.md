# Measuring the tradeoffs in the hearing test

These are simulations, numerical checks and software integration tests. No participants were tested. The [first adaptive report](https://github.com/Kommynct/adaptsound-easyeffects/blob/a7e03b7/SIMULATION.md) describes the original 5/2/1 dB implementation. The follow-up tests whether a small number of targeted confirmations can recover missed decisions and whether existing responses can reveal unreliable ranges.

On **15,997 completed pairs** from the fresh standard set, the follow-up reduced missed extensions by 78% and missed hard asymmetry flags by 44%. Median presentations rose from 140 to 143. More borderline gaps received extra measurements. The proportion of initial thresholds inside the nominal 90% ranges went from 48% to 91% under rising thresholds and from 55% to 87% under strongly inconsistent responses. Performance varies by case.

## Reproduction

Use a checkout with [2be373d](https://github.com/Kommynct/adaptsound-easyeffects/tree/2be373d) (the 5 dB Bayesian version on main) and [a7e03b7](https://github.com/Kommynct/adaptsound-easyeffects/tree/a7e03b7) (the previous feature branch) available. Runs used x86-64 Linux and Rust 1.99.1. The comparison needs Python 3, Git and tar. These commands use mock listeners and produce no audio.

```sh
nix build --no-link
nix develop
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --release
cargo test --locked --release simulate_listeners -- --ignored --nocapture
cargo test --locked --release simulated_report -- --nocapture
cargo test --locked --release combined_response -- --nocapture
python3 tools/paired.py
```

Before this follow-up, a rerun reproduced the previously reported paired results. [The comparison driver](tools/paired.py) instruments temporary copies of the production code. It exposes quantiles in the 5 dB version without changing its decisions. [The scorer](tools/paired.rs) runs the same [listener generator](src/compare.rs) against each version. Matching visits share a deterministic draw keyed by ID, ear, frequency index, retest status, silent status and number of prior non-silent presentations at that point. Schedules can diverge. The mock scheduling random source is zero. Rust's [DefaultHasher](https://doc.rust-lang.org/std/hash/struct.DefaultHasher.html) can change across releases.

Each version attempted 96,000 sessions. Every case has 2,000 attempts. Equal case weights make no assumption about the prevalence of each condition.

* IDs 20000–35999 reproduce the original eight cases. IDs 40000–55999 repeat them with other draws. IDs 180000–207999 repeat the previous feature branch's eight standard and six stress cases. These are historical results, available during development. Exploratory runs also included additional stress cases starting at 36000.
* IDs 300000–335999 were reserved for this follow-up. The first 16,000 cover the eight standard cases, the next 12,000 repeat the stress cases and the final 8,000 test four additional scenarios. The measurement and calibration rules were fixed before this run.
* Each comparison scores the intersection of completed sessions in that pair. Failure counts include all attempts. Differences in completion can change the subset scored against each baseline. The simulator also reports the unpaired historical sweep. Case −1 pools only cases 0–7.
* Each session contributes 16 mandatory readings. Error is the estimate minus the initial generating threshold in dB. MAE averages absolute errors. RMSE is the square root of mean squared error. The tail columns use strict absolute-error cutoffs.
* EQ error compares the combined 48 kHz Bell response at those readings, excluding global attenuation, with ideal half gain from the true levels and true shared 1 kHz anchor, capped at ±6 dB. Optional filters affect this metric. The separate dense-grid benchmark isolates fitting.
* Trial counts include both ears, practice, catches, extensions and retests. Each presentation gets one answer. The median and P95 index the sorted counts at floor(pN) starting at zero. A full pulse plus mean question gap is 650 ms. Reaction time, repeats, breaks and wall-clock duration remain unmeasured.

## How the intervals change

The local midpoint posterior still drives the search. A large provisional discontinuity can cause the last probes to use a flat prior as described in the README. Its quantiles use uniform interpolation within cells and are rounded to 0.1 dB. The historical 5 dB first-audible bin T covers (T−5,T]. Current midpoint cells extend ±0.5 dB within the test range.

After both retests, the follow-up computes **empirical ranges for the initial threshold**. This step adds no questions. It leaves the measured level and local posterior in the checkpoint. The ranges affect the display, precautionary warnings and confidence weights in the fit. They cannot change measurement order or the extension schedule.

1. For each track compare two response models on the answered probes. Integrate each model's joint likelihood over the same initial threshold prior. The standard model is the [search likelihood](README.md#how-the-estimate-works). The broader model uses scale 3.3 dB and response limits 0.08 and 0.92. Sum the natural log ratios (broad over standard) after rounding to 0.001 and clipping each to ±4. Call the result S. Practice and silence are excluded. Undo reverses the score for each removed track.
2. Let a and b be each ear's 1 kHz retest minus its original reading. Their difference cancels a common shift. Use `M = min(4, 0.04(a−b)² − 0.9)` as a disagreement score and `W = 1.7 / (1 + exp(2 − S − M))` as the fractional widening. M approximates a Gaussian log density ratio between broad and narrow retest differences. The scores share evidence. W is an engineering weight. It has no probability interpretation.
3. Extend each side of the local 90% interval by W times its half-width. For a possible common drift, require same-sign changes and `|(a+b)/2| ≥ 3.5(1+W)` dB. Extend only the side toward the starting level by the absolute mean change times the track's fractional position. Use the track midpoint divided by the number of non-retest tracks and cap the fraction at one. The 50% bounds receive 35% of the noise allowance and 75% of the drift allowance. Round changes to 0.1 dB and clip to the test limits. Displayed 90% endpoints round outward.
4. The constants were chosen using synthetic development cases. These ranges include allowances beyond the posterior. Coverage measures how often each contains the true starting level. The [interval score](https://scoringrules.readthedocs.io/en/latest/generated/scoringrules.interval_score.html) penalizes excessive width as well as misses. For 90% ranges it is width plus 20 times the distance outside, zero distance inside. For 50% ranges the multiplier is four. Lower scores are better.

## Pooled standard cases

Each pair of rows shares a completion denominator. The first block compares the two feature revisions. The second compares main with the follow-up. All errors are in dB. P95 refers to presentations.

| Start ID | Version | Pairs | Failed | Mean | Median | P95 | MAE | RMSE | Bias | >5 dB % | >10 dB % | EQ MAE | EQ RMSE |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 20000 | a7e03b7 | 15997 | 3 | 143.83 | 140 | 181 | 1.399 | 1.954 | +0.380 | 1.83 | 0.068 | 0.647 | 0.958 |
| 20000 | Current | 15997 | 3 | 146.72 | 143 | 191 | 1.385 | 1.935 | +0.359 | 1.77 | 0.067 | 0.646 | 0.955 |
| 40000 | a7e03b7 | 15999 | 1 | 143.75 | 140 | 180 | 1.401 | 1.955 | +0.382 | 1.79 | 0.060 | 0.646 | 0.955 |
| 40000 | Current | 15999 | 1 | 146.64 | 143 | 189 | 1.387 | 1.938 | +0.362 | 1.74 | 0.060 | 0.645 | 0.953 |
| 180000 | a7e03b7 | 16000 | 0 | 143.75 | 140 | 181 | 1.402 | 1.958 | +0.365 | 1.88 | 0.066 | 0.648 | 0.960 |
| 180000 | Current | 16000 | 0 | 146.62 | 143 | 190 | 1.389 | 1.941 | +0.344 | 1.83 | 0.065 | 0.648 | 0.958 |
| 300000 | a7e03b7 | 15997 | 3 | 143.76 | 140 | 180 | 1.397 | 1.953 | +0.371 | 1.82 | 0.067 | 0.644 | 0.954 |
| 300000 | Current | 15997 | 3 | 146.68 | 143 | 190 | 1.383 | 1.937 | +0.351 | 1.77 | 0.066 | 0.643 | 0.952 |
| 20000 | 2be373d | 15991 | 7 | 132.35 | 132 | 175 | 2.444 | 3.242 | +2.094 | 11.86 | 0.180 | 1.826 | 2.161 |
| 20000 | Current | 15991 | 3 | 146.71 | 143 | 191 | 1.384 | 1.935 | +0.359 | 1.76 | 0.066 | 0.646 | 0.955 |
| 40000 | 2be373d | 15993 | 6 | 132.38 | 132 | 175 | 2.446 | 3.250 | +2.094 | 11.91 | 0.175 | 1.825 | 2.160 |
| 40000 | Current | 15993 | 1 | 146.64 | 143 | 189 | 1.387 | 1.937 | +0.362 | 1.74 | 0.060 | 0.645 | 0.953 |
| 180000 | 2be373d | 15995 | 5 | 132.25 | 132 | 175 | 2.436 | 3.233 | +2.082 | 11.81 | 0.172 | 1.829 | 2.161 |
| 180000 | Current | 15995 | 0 | 146.62 | 143 | 190 | 1.389 | 1.941 | +0.344 | 1.83 | 0.065 | 0.648 | 0.958 |
| 300000 | 2be373d | 15991 | 6 | 132.31 | 132 | 175 | 2.437 | 3.234 | +2.088 | 11.75 | 0.178 | 1.820 | 2.152 |
| 300000 | Current | 15991 | 3 | 146.68 | 143 | 190 | 1.383 | 1.936 | +0.351 | 1.77 | 0.066 | 0.643 | 0.952 |

## Decisions at the cutoffs

All arrows below compare **a7e03b7 → current**. Count each possible extension once per session, triggered by either ear. Score the 40 dB interaural difference at each mandatory frequency. A hard flag means that the estimated difference reaches 40 dB. An alert includes the CLI's precautionary warning when the outer endpoints of the two intervals permit that difference. Extra decisions refer to true differences below the cutoff. These are engineering comparisons for the over-ear setting.

| Standard IDs start or fresh case | True extensions | Missed | Extra | True ≥40 dB | Hard missed | Hard extra | Alerts missed | Alerts extra |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 20000 | 3662 | 278 → 74 | 329 → 712 | 2045 | 534 → 276 | 51 → 49 | 6 → 4 | 520 → 422 |
| 40000 | 3570 | 264 → 67 | 313 → 708 | 2037 | 528 → 317 | 63 → 55 | 12 → 9 | 557 → 464 |
| 180000 | 3620 | 254 → 56 | 246 → 628 | 2038 | 480 → 286 | 60 → 48 | 7 → 3 | 542 → 459 |
| 300000 | 3690 | 296 → 64 | 312 → 666 | 2035 | 493 → 274 | 57 → 52 | 6 → 7 | 547 → 430 |
| Irregular | 2927 | 222 → 56 | 246 → 537 | 35 | 15 → 7 | 57 → 52 | 0 → 0 | 542 → 422 |
| Asymmetry | 462 | 42 → 3 | 25 → 35 | 2000 | 478 → 267 | 0 → 0 | 6 → 7 | 0 → 0 |
| Near cutoffs | 1606 | 358 → 116 | 294 → 744 | 992 | 259 → 162 | 248 → 264 | 10 → 7 | 917 → 888 |

On the fresh standard set the extension miss rate fell from 8.02% to 1.73%. The price was 354 more unnecessary interoctave pairs. Each additional pair measures both ears. Hard asymmetry misses fell from 24.23% to 13.46%. The previous precautionary warning already caught almost all the remaining cases. **Seven** true differences received no alert, versus **six** previously. Extra alerts fell from 547 to 430. There is no clear improvement in the already low rate of missed alerts.

On the fresh comparison with main (15,991 common completions), 5 dB rounding yielded fewer missed hard asymmetries than the follow-up (128 versus 274) and more extra hard flags (194 versus 52). Main had no interval-based precaution. Missed extensions were 96 versus 64, and extra extensions were 721 versus 666. The number of true crossings in this comparison was also 2,035 for asymmetry and 3,690 for extensions.

The deliberately borderline cohort also recovered more true crossings, with more extra extensions and hard flags. Its median rose from 157 to 170 presentations. The ordinary pooled median rose by three, about two seconds at the nominal pulse and gap duration. The pooled P95 rose by ten. People near several boundaries can see a larger time cost than the average.

## Held-out accuracy and effort

All rows here and in the next table use the fresh cohort. Failures count all 2,000 attempts per case. The error columns use dB. Dashes identify cases where neither method returned estimates.

| Case | Pairs | Failures | Median | P95 | MAE | RMSE | Bias | >10 dB % | EQ MAE |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0 Grid aligned | 2000 | 0 → 0 | 124 → 124 | 133 → 135 | 0.000 → 0.000 | 0.000 → 0.000 | +0.000 → +0.000 | 0.000 → 0.000 | 0.209 → 0.208 |
| 1 Smooth | 2000 | 0 → 0 | 133 → 134 | 146 → 147 | 1.415 → 1.412 | 1.794 → 1.788 | +0.404 → +0.391 | 0.000 → 0.000 | 0.641 → 0.641 |
| 2 Dip | 2000 | 0 → 0 | 139 → 141 | 157 → 160 | 1.457 → 1.450 | 1.880 → 1.870 | +0.416 → +0.400 | 0.013 → 0.013 | 0.638 → 0.638 |
| 3 Unequal | 2000 | 0 → 0 | 144 → 145 | 158 → 159 | 1.448 → 1.447 | 1.866 → 1.862 | +0.388 → +0.379 | 0.006 → 0.006 | 0.497 → 0.495 |
| 4 Irregular | 2000 | 0 → 0 | 175 → 184 | 207 → 219 | 1.483 → 1.446 | 1.905 → 1.863 | +0.441 → +0.393 | 0.037 → 0.034 | 0.736 → 0.743 |
| 5 Lapses | 1997 | 3 → 3 | 147 → 148 | 169 → 171 | 2.216 → 2.209 | 2.930 → 2.921 | +0.356 → +0.349 | 0.435 → 0.432 | 0.934 → 0.932 |
| 6 Asymmetry | 2000 | 0 → 0 | 145 → 152 | 164 → 172 | 1.451 → 1.401 | 1.880 → 1.825 | +0.405 → +0.346 | 0.025 → 0.019 | 0.762 → 0.755 |
| 7 Linear | 2000 | 0 → 0 | 135 → 136 | 150 → 152 | 1.705 → 1.702 | 2.132 → 2.126 | +0.561 → +0.547 | 0.022 → 0.022 | 0.735 → 0.735 |
| 8 False positives | 1999 | 0 → 1 | 151 → 152 | 175 → 177 | 1.934 → 1.926 | 3.068 → 3.055 | -0.539 → -0.540 | 1.379 → 1.376 | 0.878 → 0.878 |
| 9 Fatigue | 2000 | 0 → 0 | 145 → 146 | 166 → 168 | 2.024 → 2.027 | 2.657 → 2.661 | +0.431 → +0.417 | 0.234 → 0.237 | 0.790 → 0.789 |
| 10 Rising thresholds | 1976 | 21 → 22 | 138 → 139 | 156 → 158 | 3.818 → 3.858 | 4.443 → 4.485 | +3.679 → +3.721 | 0.455 → 0.484 | 1.012 → 1.010 |
| 11 Always no | 0 | 2000 → 2000 | — | — | — | — | — | — | — |
| 12 Always yes | 0 | 2000 → 2000 | — | — | — | — | — | — | — |
| 13 Inconsistent | 1982 | 17 → 18 | 160 → 161 | 189 → 192 | 3.522 → 3.513 | 4.684 → 4.667 | +0.091 → +0.085 | 3.519 → 3.466 | 1.402 → 1.400 |
| 14 Falling thresholds | 2000 | 0 → 0 | 136 → 137 | 149 → 150 | 2.736 → 2.768 | 3.305 → 3.337 | -2.438 → -2.487 | 0.056 → 0.050 | 0.887 → 0.890 |
| 15 Bursts | 1970 | 18 → 22 | 148 → 149 | 177 → 180 | 2.163 → 2.153 | 3.627 → 3.595 | +0.334 → +0.319 | 2.405 → 2.383 | 0.944 → 0.942 |
| 16 Near cutoffs | 2000 | 0 → 0 | 157 → 170 | 177 → 189 | 1.473 → 1.416 | 1.911 → 1.848 | +0.443 → +0.381 | 0.009 → 0.009 | 0.858 → 0.853 |
| 17 One-ear drift | 1989 | 10 → 10 | 136 → 137 | 152 → 155 | 2.641 → 2.652 | 3.409 → 3.427 | +2.019 → +2.029 | 0.185 → 0.192 | 0.867 → 0.868 |

## Calibration

Coverage is in percent. Width and interval scores are in dB. The intervals are evaluated before outward display rounding.

| Fresh case | Coverage at 50% | Coverage at 90% | 90% width dB | 90% score | 50% score |
|---|---:|---:|---:|---:|---:|
| Standard | 55.97 → 59.19 | 91.06 → 93.44 | 6.24 → 6.92 | 8.159 → 8.195 | 4.566 → 4.558 |
| Grid aligned | 97.65 → 97.65 | 100.00 → 100.00 | 6.36 → 6.37 | 6.359 → 6.372 | 2.517 → 2.501 |
| Smooth | 54.77 → 56.15 | 93.60 → 94.41 | 6.27 → 6.53 | 7.152 → 7.281 | 4.248 → 4.258 |
| Dip | 53.62 → 55.23 | 92.45 → 93.42 | 6.24 → 6.56 | 7.528 → 7.658 | 4.423 → 4.425 |
| Unequal | 52.83 → 53.92 | 93.13 → 93.76 | 6.31 → 6.54 | 7.530 → 7.632 | 4.423 → 4.431 |
| Irregular | 51.87 → 52.52 | 92.04 → 92.41 | 6.09 → 6.11 | 7.442 → 7.354 | 4.420 → 4.348 |
| Lapses | 37.31 → 53.45 | 76.52 → 89.45 | 6.20 → 10.09 | 13.687 → 13.559 | 7.032 → 7.123 |
| Asymmetry | 54.33 → 55.85 | 92.51 → 93.37 | 6.19 → 6.30 | 7.456 → 7.384 | 4.385 → 4.279 |
| Linear | 45.39 → 48.72 | 88.19 → 90.68 | 6.26 → 6.90 | 8.125 → 8.328 | 5.081 → 5.104 |
| False positives | 46.00 → 62.66 | 84.41 → 92.34 | 6.16 → 10.06 | 14.072 → 14.937 | 6.349 → 6.677 |
| Fatigue | 41.28 → 54.85 | 80.80 → 90.14 | 6.20 → 9.35 | 11.739 → 12.153 | 6.315 → 6.473 |
| Rising thresholds | 17.63 → 50.64 | 48.17 → 90.53 | 6.24 → 9.37 | 26.363 → 11.824 | 11.712 → 7.756 |
| Inconsistent | 23.55 → 48.33 | 55.16 → 87.41 | 6.15 → 14.26 | 31.244 → 21.419 | 11.948 → 11.343 |
| Falling thresholds | 19.98 → 49.44 | 53.12 → 87.10 | 6.21 → 8.75 | 22.100 → 12.175 | 10.319 → 7.497 |
| Bursts | 46.41 → 62.08 | 83.17 → 90.75 | 6.22 → 10.23 | 17.190 → 17.267 | 7.052 → 7.430 |
| Near cutoffs | 52.80 → 54.33 | 92.67 → 93.37 | 6.13 → 6.17 | 7.432 → 7.289 | 4.408 → 4.288 |
| One-ear drift | 35.18 → 45.20 | 70.48 → 81.38 | 6.25 → 8.31 | 16.860 → 14.403 | 8.067 → 7.778 |

The historical stress cases give a second comparison using the same listener IDs as the previous report. The paired denominator now depends on completion by these two feature revisions.

| IDs 180000–207999 | Coverage at 50% | Coverage at 90% | 90% width dB | 90% score | 50% score |
|---|---:|---:|---:|---:|---:|
| Lapses | 36.95 → 52.72 | 76.38 → 89.33 | 6.19 → 10.06 | 13.738 → 13.478 | 7.058 → 7.098 |
| False positives | 46.61 → 62.24 | 84.62 → 92.35 | 6.17 → 9.94 | 13.772 → 14.672 | 6.250 → 6.576 |
| Fatigue | 40.66 → 53.82 | 80.28 → 89.32 | 6.20 → 9.18 | 11.891 → 12.291 | 6.365 → 6.505 |
| Rising thresholds | 17.47 → 49.53 | 47.99 → 89.66 | 6.24 → 9.36 | 26.438 → 12.116 | 11.760 → 7.882 |
| Inconsistent | 23.53 → 48.03 | 54.56 → 87.24 | 6.16 → 14.30 | 31.930 → 21.688 | 12.125 → 11.494 |

* Rising and falling thresholds both show better coverage and much lower interval scores. The extra questions can add a little drift exposure. The rising case still has +3.72 dB bias relative to the start. The procedure does not estimate and subtract a drift trajectory.
* In the inconsistent case, the 90% width more than doubled and the score improved. Coverage still falls short of 90%. Unilateral drift is harder to detect because the common-shift rule looks for agreement between the ears.
* For standard listeners the 90% ranges now overcover by 3.44 percentage points and the score is slightly worse. Under false positives, fatigue and bursts the wider ranges improved coverage but also increased the 90% score. Interpreting a warning as a reason to rest and repeat remains important.
* The unpaired sweep of IDs 20000–35999 completed 15,997 sessions with each feature revision. Mean presentations rose from 143.83 to 146.72. P95 absolute threshold error fell from 3.99 to 3.94 dB. Raw target control MAE fell from 0.496 to 0.494 dB. The number of flagged ear retests changed from 775 to 773.

## Simulated listeners

The base curve in peak dBFS is a random offset, a random slope times octaves from 1 kHz, a quadratic term and local variation, clipped to [−95, −50]. With d equal to stimulus minus threshold, the default detection probability is `p + (1 − 2p)/(1 + exp(−d/s))` with s = 1.6 dB and p = 0.01. Silence has probability p. The following cases use the indicated changes.

| Case | Assumption |
|---|---|
| 0 | Round truth to 5 dB. Hear every tone at or above threshold, never silence. |
| 1 | Smooth logistic transition, p = 0. |
| 2 | Raise one right-ear threshold by 25 dB before clipping. |
| 3 | Apply a 22 dB interaural offset before local variation and clipping. |
| 4 | Independent levels between −92 and −50 dBFS. |
| 5 | Frequent lapses, s = 2.5 dB, p = 0.05. |
| 6 | One frequency fixed at −92 and −50 dBFS. |
| 7 | Linear transition from 1% to 97% across 10 dB. |
| 8 | False positives at 12%, upper asymptote 99%. |
| 9 | With f = min(presentation number / 160, 1), s = 1.6 + 1.6f, p = 0.01 + 0.07f. |
| 10 | Add 8f dB to the threshold during testing. |
| 11–12 | Always answer no or always answer yes, including during practice and catches. |
| 13 | Inconsistent answers, s = 4 dB, p = 0.10. |
| 14 | Subtract 6 dB linearly over the first 135 presentations, then hold steady. |
| 15 | Each consecutive block of four presentations has a 14% probability of random answers at p = 0.5, including catches. |
| 16 | Randomly pick a side. Set its 500 Hz threshold to −84 dBFS and the 1 kHz threshold 16–24 dB higher. Fix the peer at −74 dBFS for both. At 4 kHz set the chosen side to −94 dBFS and the other 36–44 dB higher. Draw both gaps independently and uniformly. |
| 17 | Add 8f dB only in the left ear. |

Constant answers exercise session rejection. Separate unit tests exercise individual track limits. The generator uses the same draws for matching visits. Fatigue, drift and bursts depend on absolute presentation number, so differences in schedule can also change exposure to these conditions.

## Numerical response and headroom

The `combined_response` test in [dsp.rs](src/dsp.rs) uses four fixed eight-point profiles, the same right channel shift of +4 dB, unit weights, 48 kHz, half gain and a ±6 dB cap. It deliberately omits extra measurements even at sharp jumps. The control baseline places the target gains directly on bells. The fit optimizes their sum in dB. Score both against the same continuous target at 4,097 log-spaced points per ear from 250 Hz to 8 kHz. RMS combines both channels. Max is the worst absolute error. Sine and strict are the larger channel's required attenuation before margin and output trim, evaluated on the full cascade.

| Profile | RMS dB | Max dB | Sine dB | Strict dB | Construction time µs |
|---|---:|---:|---:|---:|---:|
| Smooth | 1.020 → 0.202 | 2.551 → 0.805 | 8.032 → 5.994 | 12.179 → 8.641 | 1.77 → 3459.43 |
| Notch | 0.805 → 0.219 | 2.068 → 0.741 | 7.237 → 5.813 | 9.908 → 8.056 | 1.03 → 4196.75 |
| Alternating | 1.114 → 0.884 | 2.009 → 1.941 | 5.641 → 5.546 | 11.664 → 11.859 | 1.01 → 3393.74 |
| Saturated | 1.858 → 0.374 | 3.314 → 0.901 | 9.314 → 5.993 | 15.437 → 11.645 | 0.99 → 4774.44 |

Times are one release-mode run averaged over ten constructions per row on an AMD Ryzen 9 3900XT. They include the optimizer's cap check and exclude subsequent headroom analysis and I/O. The increase to about 3–5 ms is paid during fitting. A better magnitude fit can still need **more** transient headroom, as in the alternating case. Tests also exercise zero strength, both gain modes, impulse and peak bounds, and rates from 32 to 384 kHz. A separate stress test reverses the signs of 8,192 impulse samples to construct a bounded input whose responses align. Its peak exceeds the sine estimate by over 1 dB and stays below full scale with strict attenuation.

## Integration and remaining validation

The playback revision passed 44 routine tests. The ignored listener sweep was run separately. Formatting, Clippy with warnings denied and the pinned Nix build passed. To reproduce the native integration test, build with `cargo build --release --locked` and run `bash tools/isolated.sh` on a host with native EasyEffects 8.3.3 and compatible LSP, PipeWire, WirePlumber with `wpexec`, Bash, dbus-run-session, Python 3 and jq.

* **Isolated integration** used a private D-Bus and PipeWire session, temporary home, offscreen Qt, disabled hardware discovery and a null sink. The unmodified null sink was rejected. Only missing physical card, route and profile metadata were then supplied as fixtures. Actual stereo links, format, stream, server and volume were used. Checks preserved 43% volume and mute state. Pause left no reading. A test-only change to 39% during practice aborted the session and resume at the new level was refused.
* **Notifications** use real playback streams on the same private output. The test verifies that `check` leaves other streams alone, existing and new playback are silenced during practice, pause restores the original properties and a previously muted stream stays muted. A recording of the private output checks the left practice pulse at −75 dBFS, silence on the right during three notifications and identical playback amplitude before and after the test for an app set to 40%. With `wpexec` absent, a notification interrupts practice. Answers during the interruption are ignored and the same question repeats. An additional compatibility check resumed a v0.1.1 checkpoint after the original notification failure and verified mute restoration after forced CLI termination and a gain fault.
* **Headroom selection** uses the same legacy session at 0.4 strength for all three invocations. The default must produce a byte-identical correction to `--strict-headroom`. On this fixture, `--sine-headroom` must reduce attenuation and leave every filter unchanged. The test checks that `load` honors each saved mode, rejects attempts to override it and that conflicting flags fail in either order.
* **Configuration** used two output EQs separated by a limiter. Cancelling the sine-mode load left the EQ file unchanged. Applying the strict correction to #2 left the main configuration byte-identical. After startup, EasyEffects IPC reported the expected active fields on both sides and #0 retained its −3 dB input. A live write was refused. Unit fixtures additionally cover input EQs, unrelated groups, malformed settings and stale edits.
* **Plugin response** used a low-level impulse through that private chain with the other effects bypassed. At 81 points spaced 1/16 octave apart from 250 Hz to 8 kHz, the maximum difference relative to DC versus an independent double-precision APO calculation was 0.0032 dB left and 0.0033 dB right. This single 48 kHz fixture checks response shape. Absolute acoustic levels and transient safety on real hardware remain unmeasured.
* **Physical routing** was checked in the first feature revision with digital silence on a 48 kHz Bluetooth output. Both direct links were verified and the existing volume was unchanged. No audible test tones were sent to physical headphones and no desktop EQ was applied.
* **Outstanding** work includes repeat testing with consenting listeners, subjective comparisons, fit and channel checks on real transducers, physical ALSA and hot-plug coverage, other plugin rates, Flatpak and aarch64 runtime checks. The [README](README.md) describes the uncalibrated reference, routing assumptions and scope of the headroom bounds.
