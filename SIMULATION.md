# Validation of the adaptive test and fitted EQ

On **15,995 completed pairs** in the held-out standard mixture, threshold MAE fell 42.4% and combined EQ response MAE fell 64.5%. The median cost increased by eight presentations and the 95th percentile by six. The largest remaining problems are drift, unreliable answers and hard decisions near the 20 and 40 dB boundaries. These are synthetic and electrical results. No participants were tested.

## Comparisons and reproducibility

The comparator is the original Bayesian test from [2be373d](https://github.com/Kommynct/adaptsound-easyeffects/tree/2be373d). The [previous report](https://github.com/Kommynct/adaptsound-easyeffects/blob/2be373d/SIMULATION.md) paired that version with a retired procedure and therefore included a different subset of listeners. Before changing the estimator, the original 30 tests passed and the separate simulation finished 15,993 of 16,000 tests. Across those completions it averaged 132.35 presentations, MAE 2.445 dB, bias +2.094 dB and 0.18% errors over 10 dB.

Use a checkout with that commit available. On x86-64 Linux with the flake's Rust 1.99.1, run these commands from the root. The comparison needs Python 3, Git and tar. All listener simulations use mock playback.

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

[The driver](tools/paired.py) instruments temporary copies of both trees. It exposes posterior quantiles in the older test without changing its decisions. [The paired scorer](tools/paired.rs) runs each production scheduler and EQ model with the same [listener generator](src/compare.rs). Matching visits use a deterministic draw keyed by ID, ear, frequency index, retest status, silent status and number of previous non-silent presentations there. The mock scheduling random source is zero in both runs. Sequences diverge when the policies choose different stimuli. Rust's [DefaultHasher](https://doc.rust-lang.org/std/hash/struct.DefaultHasher.html) can change across versions.

* Both methods attempted **60,000** sessions each. IDs 20000–35999 replicate the original conditions. IDs 40000–55999 repeat them with other draws. These two cohorts and exploratory runs starting at 80000 and 120000 informed development, including stronger confirmations after false alarms.
* After choosing the algorithm, IDs 180000–195999 provided fresh draws for the eight standard cases. IDs 196000–207999 tested six additional stress conditions. Each case has 2,000 attempts. Equal weighting is a test design choice with no assumed population prevalence. Stress cases are excluded from the standard averages.
* Count failures over all attempts. Score accuracy and cost only on listeners completed by **both** methods. Each session contributes 16 mandatory readings. Threshold error is the reading minus the generating midpoint in dB. Large errors are absolute and use strict inequalities. MAE averages absolute errors. RMSE is the square root of mean squared error.
* EQ error compares the combined 48 kHz Bell response at those same frequencies, excluding global attenuation, with ideal half-gain boost+cut from the true levels and true shared 1 kHz anchor, capped at ±6 dB. Optional filters affect the result. This measures the complete estimation and fitting path. The separate dense-grid benchmark below isolates fitting.
* Cost counts both ears, practice, catches, extensions and retests, with one answer per presentation. Median and P95 index the sorted counts at floor(pN) starting at zero. These counts approximate listening effort. At 500 ms per pulse and a mean 150 ms inter-question gap, the held-out median would take 85.8 versus 91.0 seconds of nominal stimulus and gap time. This excludes early answers, replays, setup, I/O and breaks. Actual time per listener remains unmeasured.
* Central 50% and 90% intervals use uniform interpolation within posterior cells and quantiles rounded to 0.1 dB before scoring. For historical first-audible level T the implied cell is (T−5,T]. Current midpoint cells extend ±0.5 dB within the test limits. Displayed 90% intervals round outwards. Calibration refers to coverage of the generating value under these assumptions.

## Standard cases

Each row pools eight cases. All errors and interval widths are in dB. Pairs share the same listeners within a cohort.

| IDs start | Method | Pairs | Failed | Mean trials | Median | P95 | MAE | RMSE | Bias | >5 dB % | >10 dB % | EQ MAE | EQ RMSE |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 20000 | Baseline | 15991 | 7 | 132.35 | 132 | 175 | 2.444 | 3.242 | +2.094 | 11.86 | 0.180 | 1.826 | 2.161 |
| 20000 | Adaptive | 15991 | 3 | 143.82 | 140 | 181 | 1.399 | 1.954 | +0.380 | 1.82 | 0.068 | 0.647 | 0.958 |
| 40000 | Baseline | 15993 | 6 | 132.38 | 132 | 175 | 2.446 | 3.250 | +2.094 | 11.91 | 0.175 | 1.825 | 2.160 |
| 40000 | Adaptive | 15993 | 1 | 143.74 | 140 | 180 | 1.400 | 1.954 | +0.382 | 1.79 | 0.060 | 0.646 | 0.955 |
| 180000 | Baseline | 15995 | 5 | 132.25 | 132 | 175 | 2.436 | 3.233 | +2.082 | 11.81 | 0.172 | 1.829 | 2.161 |
| 180000 | Adaptive | 15995 | 0 | 143.74 | 140 | 181 | 1.402 | 1.957 | +0.365 | 1.88 | 0.066 | 0.649 | 0.960 |

| IDs start | Method | 50% coverage | 90% coverage | Mean 90% width | Flagged ear retests | Positive catches |
|---:|---|---:|---:|---:|---:|---:|
| 20000 | Baseline | 40.31% | 86.17% | 6.98 | 392 | 1.28% |
| 20000 | Adaptive | 56.03% | 91.10% | 6.24 | 774 | 1.30% |
| 40000 | Baseline | 40.13% | 86.30% | 6.98 | 355 | 1.18% |
| 40000 | Adaptive | 55.74% | 91.05% | 6.24 | 749 | 1.31% |
| 180000 | Baseline | 40.09% | 86.17% | 6.98 | 321 | 1.27% |
| 180000 | Adaptive | 55.75% | 90.94% | 6.23 | 798 | 1.17% |

The 90% coverage is close to nominal in aggregate. The deterministic case substantially overcovers, while the frequent-lapse case undercovers. Retest flags increase even with stationary thresholds. A >5 dB rule on a 5 dB grid required at least a 10 dB difference. The finer scale can flag a 6 dB difference.

### Held-out detail

Values run from baseline to adaptive. Failures are per 2,000 attempts. The last six cases are additional stress tests. Case 10 compares with the **initial** threshold while sensitivity changes. Constant answers should produce no estimates.

| Listener | Pairs | Failures | Median | P95 | MAE | RMSE | Bias | >10 dB % | EQ MAE | 90% coverage % |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0 Consistent | 2000 | 0 → 0 | 94 → 124 | 104 → 133 | 0.000 → 0.000 | 0.000 → 0.000 | +0.000 → +0.000 | 0.000 → 0.000 | 1.440 → 0.210 | 87.65 → 100.00 |
| 1 Smooth | 2000 | 0 → 0 | 123 → 133 | 141 → 146 | 2.708 → 1.429 | 3.290 → 1.816 | +2.423 → +0.415 | 0.019 → 0.003 | 1.781 → 0.639 | 89.50 → 93.38 |
| 2 Dip | 2000 | 0 → 0 | 131 → 139 | 152 → 158 | 2.708 → 1.467 | 3.341 → 1.879 | +2.392 → +0.404 | 0.078 → 0.006 | 1.819 → 0.653 | 87.09 → 92.13 |
| 3 Unequal ears | 2000 | 0 → 0 | 133 → 144 | 151 → 158 | 2.493 → 1.456 | 3.253 → 1.874 | +2.194 → +0.372 | 0.037 → 0.016 | 2.169 → 0.509 | 87.23 → 93.10 |
| 4 Irregular | 2000 | 0 → 0 | 168 → 175 | 202 → 208 | 2.742 → 1.473 | 3.324 → 1.904 | +2.435 → +0.408 | 0.103 → 0.034 | 1.763 → 0.737 | 89.66 → 91.75 |
| 5 Frequent lapses | 1995 | 5 → 0 | 141 → 147 | 165 → 170 | 3.176 → 2.232 | 3.989 → 2.942 | +2.251 → +0.362 | 0.999 → 0.429 | 2.075 → 0.930 | 75.28 → 76.37 |
| 6 Asymmetry | 2000 | 0 → 0 | 137 → 144 | 159 → 162 | 2.719 → 1.450 | 3.334 → 1.863 | +2.440 → +0.414 | 0.059 → 0.006 | 1.683 → 0.771 | 87.05 → 92.51 |
| 7 Linear | 2000 | 0 → 0 | 129 → 136 | 148 → 150 | 2.944 → 1.708 | 3.604 → 2.139 | +2.520 → +0.543 | 0.078 → 0.037 | 1.905 → 0.740 | 85.87 → 88.22 |
| 8 False positives | 2000 | 0 → 0 | 137 → 151 | 163 → 174 | 2.808 → 1.908 | 3.867 → 3.017 | +1.414 → -0.499 | 1.500 → 1.256 | 2.042 → 0.875 | 80.16 → 84.62 |
| 9 Fatigue | 1999 | 1 → 0 | 136 → 143 | 161 → 165 | 3.048 → 2.026 | 3.801 → 2.665 | +2.323 → +0.394 | 0.757 → 0.253 | 1.912 → 0.794 | 78.96 → 80.29 |
| 10 Drift | 1901 | 81 → 27 | 127 → 138 | 154 → 154 | 5.581 → 3.821 | 6.158 → 4.445 | +5.541 → +3.676 | 4.547 → 0.487 | 2.406 → 1.025 | 53.86 → 48.17 |
| 11 Always no | 0 | 2000 → 2000 | — | — | — | — | — | — | — | — |
| 12 Always yes | 0 | 2000 → 2000 | — | — | — | — | — | — | — | — |
| 13 Inconsistent | 1943 | 50 → 15 | 156 → 160 | 188 → 188 | 4.150 → 3.570 | 5.388 → 4.736 | +1.785 → +0.173 | 5.790 → 3.780 | 2.577 → 1.413 | 57.18 → 54.54 |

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

In the drift case only 48.17% of nominal 90% intervals covered the starting value, down from 53.86%. The adaptive test flagged 2,087 ear retests across 1,901 completed pairs, up from 845. High inconsistency also produces undercoverage and a long error tail. The posterior assumes a stationary listener and the model cannot recover a changing baseline. Stop and repeat under stable conditions if answers or levels change. Constant answers exercise rejection, while separate limit tests exercise endpoints of individual tracks.

### Boundary decisions and the older metrics

For comparison with the original stand-alone test, these totals use each method's own completions on IDs 20000–35999. The raw target control error ignores filter overlap. The 40 dB counts concern the hard threshold only. The CLI also gives a precautionary warning when intervals permit 40 dB.

| Metric | Baseline | Adaptive |
|---|---:|---:|
| Completions | 15,993 | 15,997 |
| P95 absolute error, dB | 6.16 | 3.99 |
| Raw target control MAE, dB | 0.632 | 0.496 |
| Extra / missed extension decisions | 771 / 92 | 329 / 278 |
| Extra / missed hard asymmetry flags | 175 / 134 | 51 / 534 |
| Flagged ear retests | 394 | 775 |

Finer estimates reduce spurious extensions and hard flags but miss more true boundary crossings. With coarse levels, sub-boundary differences could round up to the trigger. Better average accuracy does not ensure better sensitivity at a fixed cutoff. In the deterministic grid-aligned case both estimators already achieve zero error and the extra confirmation cost has no accuracy benefit.

## Numerical response and headroom

The `combined_response` test in [dsp.rs](src/dsp.rs) uses four fixed eight-point profiles, the same right channel shift of +4 dB, unit weights, 48 kHz, half gain and a ±6 dB cap. It deliberately omits extra measurements even at sharp jumps. The control baseline places the target gains directly on bells. The fit optimizes their sum in dB. Score both against the same continuous target at 4,097 log-spaced points per ear from 250 Hz to 8 kHz. RMS combines both channels. Max is the worst absolute error. Sine and strict are the larger channel's required attenuation before margin and output trim, evaluated on the full cascade.

| Profile | RMS dB | Max dB | Sine dB | Strict dB | Construction time µs |
|---|---:|---:|---:|---:|---:|
| Smooth | 1.020 → 0.202 | 2.551 → 0.805 | 8.032 → 5.994 | 12.179 → 8.641 | 0.67 → 3576.23 |
| Notch | 0.805 → 0.219 | 2.068 → 0.741 | 7.237 → 5.813 | 9.908 → 8.056 | 1.10 → 3292.42 |
| Alternating | 1.114 → 0.884 | 2.009 → 1.941 | 5.641 → 5.546 | 11.664 → 11.859 | 0.69 → 3048.29 |
| Saturated | 1.858 → 0.374 | 3.314 → 0.901 | 9.314 → 5.993 | 15.437 → 11.645 | 0.68 → 4286.64 |

Times are one release-mode run averaged over ten constructions per row on an AMD Ryzen 9 3900XT. They include the optimizer's cap check and exclude subsequent headroom analysis and I/O. The increase to about 3–4 ms is paid during fitting. A better magnitude fit can still need **more** transient headroom, as in the alternating case. Tests also exercise zero strength, both gain modes, impulse and peak bounds, and rates from 32 to 384 kHz. A separate stress test reverses the signs of 8,192 impulse samples to construct a bounded input whose responses align. Its peak exceeds the sine estimate by over 1 dB and stays below full scale with strict attenuation.

## Integration and remaining validation

The release suite passed 37 tests. The ignored listener sweep was run separately. Formatting, Clippy with warnings denied and the pinned Nix build passed. To reproduce the native integration test, build with `cargo build --release --locked` and run `bash tools/isolated.sh` on a host with native EasyEffects 8.3.3 and compatible LSP, PipeWire, WirePlumber, Bash, dbus-run-session, Python 3 and jq.

* **Isolated integration** used a private D-Bus and PipeWire session, temporary home, offscreen Qt, disabled hardware discovery and a null sink. The unmodified null sink was rejected. Only missing physical card, route and profile metadata were then supplied as fixtures. Actual stereo links, format, stream, server and volume were used. Checks preserved 43% volume and mute state. Pause left no reading. A test-only change to 39% during practice aborted the session and resume at the new level was refused.
* **Configuration** used a legacy session, 0.4 strength, strict headroom and two output EQs separated by a limiter. Cancellation left the EQ file unchanged. Applying to #2 left the main configuration byte-identical. After startup, EasyEffects IPC reported the expected active fields on both sides and #0 retained its −3 dB input. A live write was refused. Unit fixtures additionally cover input EQs, unrelated groups, malformed settings and stale edits.
* **Plugin response** used a low-level impulse through that private chain with the other effects bypassed. At 81 points spaced 1/16 octave apart from 250 Hz to 8 kHz, the maximum difference relative to DC versus an independent double-precision APO calculation was 0.0032 dB left and 0.0033 dB right. This single 48 kHz fixture checks response shape. Absolute acoustic levels and transient safety on real hardware remain unmeasured.
* **Physical routing** was checked with digital silence on a 48 kHz Bluetooth output. Both direct links were verified and the existing volume was unchanged. No audible test tones were sent to physical headphones and no desktop EQ was applied.
* **Outstanding** work includes repeat testing with consenting listeners, subjective comparisons, fit and channel checks on real transducers, physical ALSA and hot-plug coverage, other plugin rates, Flatpak and aarch64 runtime checks. The [README](README.md) describes the uncalibrated reference, routing assumptions and scope of the headroom bounds.
