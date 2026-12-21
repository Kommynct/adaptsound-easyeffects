# adaptsound

A Linux terminal listening test that builds a separate left and right EQ for a pair of headphones. It measures relative thresholds through your current EasyEffects output chain. Loading the result **replaces that chain and its blocklist** with the new equalizer, an optional limiter and an empty blocklist. Save your current preset first. A response measured through an existing EQ can include its coloration.

**Before starting** stop other playback, silence notifications and lower any external amplifier. The test sets the default output to **100% before every presentation**. Other programs can play at that volume too. The digital ceiling applies only to the generated samples. Headphone sensitivity, gain, effects and fit determine sound pressure at your ears. Avoid testing on a system whose level you cannot control. Stop immediately for discomfort. See [WHO safe listening guidance](https://www.who.int/news-room/questions-and-answers/item/deafness-and-hearing-loss-safe-listening/).

This is uncalibrated, level-dependent personal EQ. It cannot measure dB HL, establish a safe exposure, diagnose hearing loss or replace clinical audiometry. There is no masking. A response may come from the opposite ear. Ambient noise, Bluetooth processing, crossfeed, auto-gain and headphone leakage can bias the results.

## Use

Keep EasyEffects running with bypass off, select the physical stereo headphones as the system default and use the same device and settings throughout. The supported schema is EasyEffects **8.3.3** with the LSP plugins described below. Build on Linux with the pinned Nix flake or Rust 1.99 as tested.

```sh
nix run . -- check
nix run . -- run
```

```sh
cargo build --release --locked
./target/release/adaptsound --help
./target/release/adaptsound test
./target/release/adaptsound test --bayesian
./target/release/adaptsound test --resume
./target/release/adaptsound generate --strict-headroom
./target/release/adaptsound load
```

| Command | Action |
|---|---|
| `check` | Send only silence, check both links, bypass and sink rate. Leave device volume alone. |
| `run` or no command | Test, generate, then load once. |
| `test` | Collect thresholds, save state and preview gains and headroom. |
| `generate` | Write a preset from the last complete test at the current sink rate. |
| `load` | Load the existing preset named by the completed session. |

If the default output is asleep, `adaptsound` sends digital silence through EasyEffects and waits up to two seconds for PipeWire to report the negotiated stereo rate. This can happen during startup or preset generation. The probe leaves the volume alone. If negotiation still fails, check that EasyEffects is running and routed to the selected headphones, then run `adaptsound check`. You can leave other audio stopped.

For a shorter experimental test, add [`--bayesian`](#experimental-bayesian-mode) to `test` or `run`.

Enter a name, mode, gain cap, headphone type and better ear. Press Enter for left if unsure. Type `start` at the warning. During practice, tap **Space** once the sound is clear, or **N** to go up a step. During measurement, tap **Space** even for a faint tone, or **N** if you heard nothing. No Enter is needed. The terminal acknowledges each answer immediately in a fixed status row. If unsure, wait. The same ear, frequency and level repeat until you answer, including during practice. You can answer between repeats. Silent catch trials also wait for an answer.

In xterm-compatible terminals the test uses a temporary panel. Ear, frequency, progress, time estimate and keys stay in place. The tone number advances only for a new question. Replaying a tone leaves the panel unchanged. Set `NO_COLOR=1` for plain styling. The layout adapts at the start of each frequency and uses a single-line fallback for small or basic terminals.

Use `p`, `q`, Escape or Ctrl-C to pause. Resume with `run --resume` or `test --resume`. The current frequency restarts with the same schedule. Older sessions retain their method and schedule. Version 1 tests one ear at a time and versions 2 and 3 alternate ears. New tests vary the ear order in both the default method (version 4) and Bayesian mode (version 5). A new test replaces the previous session once the silent check passes. The normal exit path, including a pause or a measurement failure, restores the initial volume at the precision reported by wpctl. A forced kill, device loss or external signal can prevent restoration. Check volume before resuming other audio.

`--strict-headroom` selects the impulse bound. `--no-limiter` omits the limiter. Specify these again when generating from state. `--debug` enables command diagnostics. Budget about 2–4 minutes if answering promptly. Waiting for repeats adds time. The 15-minute goal is flexible. No deadline forces an incomplete result.

State is a single private file at `$XDG_STATE_HOME/adaptsound/session.json`, defaulting to `~/.local/state/adaptsound/session.json`. Checkpoints follow each completed threshold. Writes use a temporary file in the destination directory, mode 0600, file sync, rename and directory sync. Keep the session private. It contains the chosen name and listening results.

## Measurement

### Ear selection in both modes

The first pair measures 1 kHz in the better ear and then the other ear. Each subsequent pair also covers both ears, but which ear goes first depends on earlier answers. You may stay on the same side for a second frequency. You will never get three consecutive frequency measurements on one side. Repeats and confirmations stay with the current ear until that threshold is complete.

This scheduling rule is a design choice for variety. After each completed pair, add its one-based pair number and the absolute gap between its two readings in 5 dB steps to a running total starting at zero. Remainders 0 and 1 modulo 4 put the initial ear first next time. Remainders 2 and 3 put the other ear first. If the same ear led twice in succession, the other one leads next. The readings can be at different frequencies, so this gap is used only for scheduling. Each ear's level predictions and frequency sequence remain independent.

### Default method

The modified Hughson–Westlake staircase follows the abbreviated ascending rule in [ISO 8253-1:2010 §6.2](https://standards.iteh.ai/catalog/standards/cen/b5d6089a-99c2-4a78-9086-be7da495e999/en-iso-8253-1-2010) and [ASHA, Threshold Measurement Procedure](https://www.asha.org/policy/GL2005-00014/). The [BSA 2018 procedure, lines 162–184](https://www.thebsa.org.uk/wp-content/uploads/2024/01/Recommended-Procedure-Pure-Tone-Audiometry-2018.pdf) also specifies the step sizes and allows a wider response series. These references describe controlled audiometry. The following adaptations suit a self-administered test.

* A hit steps down 10 dB. A miss steps up 5 dB. Only levels reached on an upward step count. Accept the lowest qualifying level once two of the last three ascending visits at that level are hits, including two of two. Ignore initial and descending hits for that count. Stop an inconsistent track after 40 answered trials. Replays never consume a trial or contribute a miss.
* Begin each ear with 1 kHz practice at −75 dBFS peak. Only an explicit N increases practice by 5 dB. ASHA and BSA recommend a clearly audible familiarization signal. A digital level cannot ensure audibility on every device. If the first practice tone is clear, start measurement at −90 dBFS. Otherwise start 10 dB below the confirmed practice level. Practice answers never count toward the threshold. The allowed range starts at −120 dBFS and ends **before −35 dBFS**. The loudest possible 5 dB step is −40 dBFS. Crossing either boundary stops the test. No preset is generated from missing thresholds.
* After the first threshold in each ear, predict the next starting level from that ear’s measurements alone. Use the nearest threshold when measurements are available on only one side of the target frequency. Between two measured frequencies, interpolate their thresholds linearly in log frequency and round to the nearest 5 dB. For the final 1 kHz retest, use the original 1 kHz threshold. Start 5 dB below the estimate, constrained to −90 through −65 dBFS. This is a time-saving design choice. Each threshold still requires fresh ascending responses.
* One 500 ms sine pulse repeats with 20 ms raised-cosine attack and release and 275–325 ms of randomized silence. After an answer, fade the pulse in up to 5 ms and target a shorter 125–175 ms gap before the next trial. Keep one player running and count control checks toward the gap. Device buffering, slow checks and scheduling can add latency. The cadence is a self-paced design choice to shorten the test. It departs from ASHA and ISO's 1–2 s presentations and BSA's 1–3 s manual protocol. Results may differ with stimulus duration.
* Terminal polling during the pulse runs independently of playback, nominally every 3 ms. The first answer closes the trial. Wait for the tone number to advance before answering again. A silent catch occurs once per complete group of four measurements. Previous thresholds and the group number determine which measurement includes it and where it falls before tone two through five. Practice has no catches. Catch answers are reported separately and never change the measurement.
* Measure 1 and 2 kHz in both ears first. Within each ear, if those readings are within 5 dB, measure 4 kHz before 3 kHz so both neighbors can inform the 3 kHz start. Otherwise measure 3 kHz first. Apply the same rule to the 2 and 4 kHz readings to choose between 8 and 6 kHz. Insert 500 Hz between the first pair and 250 Hz between the second pair.
* This ordering and the catch schedule are deterministic design choices. Only the silent gap timing is randomized. The aim is more variety while keeping useful predictions. Some simulated profiles needed fewer tones and others needed more. Real listening time and any improvement in accuracy are unverified.
* Add triggered points in both ears, then retest 1000 Hz in each ear. A difference greater than 5 dB from the initial 1000 Hz is flagged. Keep the initial reading for gain mapping. ASHA supports the 20 dB interoctave rule from 500 to 2000 Hz. Extending it down to 250 Hz, moving both retests to the end and the class labels are project choices.

| Class | Hz | When |
|---|---|---|
| Baseline | 250, 500, 1000, 2000, 4000, 8000 | Both ears, including the final 1000 Hz check |
| Extension | 3000, 6000 | Both ears every time, covering the two upper octaves |
| Extension | 375, 750, 1500 | The corresponding octave endpoints differ by ≥20 dB in either ear |

### Experimental Bayesian mode

Use `adaptsound test --bayesian` for a preview or `adaptsound run --bayesian` for the full workflow. The default remains modified Hughson–Westlake. Both modes use the same practice, varied ear order, explicit answers, required frequencies, extension triggers, final 1 kHz retests, level limits and EQ. Bayesian mode changes how the program picks a frequency, selects levels and decides when to stop. It moves silent checks to before trial two or three so even a short measurement includes its scheduled catch.

The [paired simulation](SIMULATION.md) found about 17% fewer presentations on average. Inconsistent listeners had slightly more large errors. Real accuracy, completion time and the model settings below are **unverified on people**. These settings are project choices tested in simulation. The model's probability estimates describe its assumptions and do not establish real-world confidence.

1. Start at 1 kHz in each ear. For each ear independently, fit a Gaussian process to completed thresholds using [Gaussian conditioning, equations 2.23–2.24](https://gaussianprocess.org/gpml/chapters/RW2.pdf#page=10). The prior mean is −75 dBFS. For a distance x in octaves, the covariance in dB² is `144 + 100 exp(−x² / 2)`, plus 49 on the diagonal. The shared offset and smooth term let nearby frequencies inform one another. The diagonal term allows local deviations. Treat a completed reading as an observation with noise variance 9 dB². The original 1 kHz threshold seeds the retest's starting level only. The retest uses a fresh prior.
2. At each frequency, assign probabilities to the 17 possible first audible levels from −120 through −40 dBFS in 5 dB steps. Mix 90% normalized Gaussian weights with 10% uniform mass to allow unexpected sharp changes. For tone level L and hypothesized first audible level T, use `P(heard) = 0.025 + 0.95 / (1 + exp(−(L − T + 2.5) / 1.5))`. The transition is halfway between adjacent steps and allows occasional mistakes. Each actual answer multiplies the weights by this probability or its complement, followed by normalization.
3. Choose the remaining regular frequency and starting level with the largest expected information gain, restricted to −90 through −65 dBFS after the initial track. The score is the entropy of the predicted answer minus the probability-weighted mean entropy given each hypothesis. Finish that frequency before switching ears. After each answer, choose the next level by the same score, subject to confirmation checks, at most 5 dB louder or 10 dB quieter. Triggered extensions and final retests retain their positions.
4. The most probable step must have more hits than misses, and the next quieter step more misses than hits. Require at least two misses on that quieter step. Require two hits at the candidate for 1 kHz, conflicting answers, a measured range of at least 20 dB in that ear or a prediction error over 5 dB. Otherwise one hit suffices. With conflicting answers at 1 kHz or at a deviation of at least 15 dB, require three hits and three misses at the respective steps. Require at least 95% of the modeled probability within one step of the candidate. After 12 inconclusive probes switch to a fresh conventional staircase at the next proposed level. A miss at the upper boundary or a hit at the lower boundary aborts the Bayesian search.

This hybrid uses [active audiometry research](https://pmc.ncbi.nlm.nih.gov/articles/PMC4709018/) and the [expected entropy reduction criterion](https://www.frontiersin.org/journals/digital-health/articles/10.3389/fdgth.2021.723348/full). It uses a Gaussian model between frequencies and a discrete Bayesian update within each frequency. The published validation results apply to the studies' own methods and equipment.

### Asymmetry

Show the absolute left/right difference at every frequency. [BSA 2018, lines 278–283 and masking rule 1, line 334](https://www.thebsa.org.uk/wp-content/uploads/2024/01/Recommended-Procedure-Pure-Tone-Audiometry-2018.pdf#page=16) gives a 40 dB criterion for circumaural and supra-aural earphones. For over-ear and on-ear, differences ≥40 dB therefore receive “threshold may be unreliable”. This is a screening heuristic on relative readings. It never blocks or changes gains.

BSA's 55 dB insert criterion assumes correct insertion. [Munro and Agnew (1999)](https://doi.org/10.3109/03005369909090106) examined specific transducers. **Unverified** for generic consumer in-ear products and their fit. For that choice the CLI prints “interaural attenuation not verified for in-ear” and the differences without a crossover flag.

## Gain and bandwidth

Use the free-field threshold shape from [ISO 226:2003 Table 1, column Tf](https://preview.sist.si/sist-preview/34222/d93363dbdafa470aab734f04d091065b/ISO-226-2003.pdf#page=9). The exact edition is intentional. This shape supplies a reference only. The headphones remain uncalibrated. Interpolate Tf linearly in log frequency where the table lacks a test frequency.

| Hz | 250 | 315 | 400 | 500 | 630 | 800 | 1000 | 1250 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Tf (dB) | 11.4 | 8.6 | 6.2 | 4.4 | 3.0 | 2.2 | 2.4 | 3.5 |
| Hz | 1600 | 2000 | 2500 | 3150 | 4000 | 5000 | 6300 | 8000 |
| Tf (dB) | 1.7 | −1.3 | −4.2 | −6.0 | −5.4 | −1.5 | 6.0 | 12.6 |

For measured peak level T in ear e, use the same anchor A for both sides.

```text
A = min(T_left(1000), T_right(1000)) − Tf(1000)
loss_e(f) = T_e(f) − Tf(f) − A
gain_e(f) = clamp(0.5 × loss_e(f), lower, cap)
```

New profiles default to `boost+cut`, which allows corrections from −cap to +cap. This can preserve a left/right difference when both ears fall below the shared reference. It can also apply cuts caused by headphone fit or inconsistent responses. Choose `boost-only` to set negative corrections to zero. Both modes use the same listening test. Resuming a test or generating a preset from a saved session keeps the original mode.

A shared anchor retains the inter-ear difference before half-gain and clipping. Cap defaults to 6 dB per Bell, configurable from 0 to 12. Overlapping filters can produce a larger total. **Unverified** complete NAL-RP coefficients from [Byrne and Dillon (1986)](https://pubmed.ncbi.nlm.nih.gov/3743918/) and [Byrne, Parkinson and Newall (1990)](https://pubmed.ncbi.nlm.nih.gov/2307302/). Only the requested half-gain rule is used.

Across gaps of a full octave, add a Bell at the geometric midpoint. Use cubic Hermite interpolation on log frequency with harmonic-mean slopes, zero at extrema and endpoints. The interpolation preserves the measured controls. For center f and adjacent centers a and b, use **Q = f / (√(fb) − √(af))**. Reflect the single neighbor in log frequency at each outer edge. Interpolated controls are explicitly separate from measured thresholds.

## Preset and clipping

The adapter uses the exact native [EasyEffects v8.3.3 source](https://github.com/wwmm/easyeffects/tree/v8.3.3/src) from the installed Nix derivation. See [preset assembly](https://github.com/wwmm/easyeffects/blob/v8.3.3/src/presets_manager.cpp), [EQ serialization](https://github.com/wwmm/easyeffects/blob/v8.3.3/src/equalizer_preset.cpp), [limiter serialization](https://github.com/wwmm/easyeffects/blob/v8.3.3/src/limiter_preset.cpp), [KConfig defaults and ranges](https://github.com/wwmm/easyeffects/tree/v8.3.3/src/contents/kcfg) and [output directory selection](https://github.com/wwmm/easyeffects/blob/v8.3.3/src/presets_directory_manager.cpp). Other versions stop with code 4. No verified instance exports were available for another version. Adding support requires checking its exact source first or, if unavailable, an export from that installation. There is no speculative schema fallback.

Native takes priority over Flatpak. The output directory is `$XDG_DATA_HOME/easyeffects/output` (normally `~/.local/share/easyeffects/output`) or `~/.var/app/com.github.wwmm.easyeffects/data/easyeffects/output`. See [XDG base directories](https://specifications.freedesktop.org/basedir/latest/) and [Flatpak conventions](https://docs.flatpak.org/en/latest/conventions.html). Flatpak runtime detection remains untested. Plugin discovery checks Nix wrapper paths, LV2_PATH and common LV2 directories, or the Flatpak app deployment. A plugin hidden elsewhere can fail detection.

* The output uses `equalizer#0`, split channels, IIR, decramp Off, Bell, APO (DR), x1. [EasyEffects equalizer.cpp](https://github.com/wwmm/easyeffects/blob/v8.3.3/src/equalizer.cpp) binds LSP `para_equalizer_x32_lr`. The installed [LSP 1.2.37 source bundle](https://github.com/lsp-plugins/lsp-plugins/releases/download/1.2.37/lsp-plugins-src-1.2.37.tar.gz) maps that mode to `FLT_DR_APO_PEAKING` in `modules/lsp-plugins-para-equalizer/src/main/plug/para_equalizer.cpp`. The coefficients come from `modules/lsp-dsp-units/src/main/filters/Filter.cpp`, routines `limit_params` and `calc_apo_filter`. Installed LV2 metadata revisions are 0.41 for the EQ and 0.38 for `sc_limiter_stereo`.
* Let w = 2π min(f, 0.49 Fs) / Fs, A = 10^(gain/40), α = sin(w) / (2 max(Q, 0.1)). Numerator coefficients are (1+αA, −2 cos w, 1−αA), denominator (1+α/A, −2 cos w, 1−α/A). Divide through by the leading denominator. Coefficients use single precision and analysis uses double. Zero-gain Bells are identities.
* Evaluate the product of section responses over 65,537 logarithmic samples from 20 Hz through min(20 kHz, Nyquist) at the negotiated default sink rate. Refine local maxima by 32 steps of interval subdivision. Report each peak P in dB. The shared EQ input is −max(0, P_left, P_right). This targets a single steady full-scale sinusoid in the modeled range. A numerical grid, floating-point processing or a later rate change can introduce error. It does not bound arbitrary audio.
* For strict mode compute 20 log10 of the sum of absolute impulse samples. For an input bounded by one, the triangle inequality on convolution bounds every output sample by this L1 norm. Each remaining transposed direct-form II state contributes a two-term numerator over its denominator, followed by the downstream filters. For largest pole magnitude r, each inverse denominator has norm at most 1/(1−r)² by factoring into two geometric series. Multiply by the sum of absolute numerator coefficients for each downstream stage. Include the residual bound once below 1e−10, checked every 256 samples. Fail after two million samples, on instability or if attenuation exceeds the 36 dB input range. `--strict-headroom` uses the larger L1 figure, floored at zero, for both ears. The bound covers the modeled linear EQ at sample instants. It excludes subsequent processing, intersample peaks and acoustic output.
* If the verified [limiter](https://github.com/wwmm/easyeffects/blob/v8.3.3/src/limiter.cpp) is available, append `limiter#0` with its KConfig defaults except a −1 dB threshold and gain boost disabled. Stereo link is 100%. This is a sample limiter. It has no role in calculating headroom.
* [EasyEffects command handling](https://github.com/wwmm/easyeffects/blob/v8.3.3/src/command_line_parser.cpp) can load input and output presets with the same name. The CLI rejects a local input collision. Otherwise it issues `-l NAME` once, then checks the exact name via `-a output` or the output line of `-s` according to installed help. Here `-p` lists available presets only. Missing confirmation, a mismatch or failure returns 10 with the path and no retry. Confirmation verifies the last-loaded name only.

## Implementation and verification

* [serde_json 1.0.149](https://docs.rs/serde_json/1.0.149/serde_json/) is the sole direct Cargo dependency. It safely handles state, the PipeWire graph and preset JSON without a custom parser. Rust std handles math, files, process control and terminal reads. The [release profile](https://doc.rust-lang.org/cargo/reference/profiles.html) enables LTO and one codegen unit. PCM buffers and impulse state allocate outside their sample loops.
* [pw-cat](https://pipewire.pages.freedesktop.org/pipewire/page_man_pw-cat_1.html) accepts raw native f32 stereo on stdin. The program targets the running EasyEffects virtual sink and checks both links to the default output with pw-link before each tone. For native 8.3.3, it reads bypass with the [same local socket query as EasyEffects](https://github.com/wwmm/easyeffects/blob/v8.3.3/src/local_client.cpp), using the [versioned message definitions](https://github.com/wwmm/easyeffects/blob/v8.3.3/src/tags_local_server.hpp). It falls back to `-b 3` if the socket is unavailable and uses that command on Flatpak. The chain remains unchanged during testing. The installed `pw-dump <id>` can return multiple nodes. Look up the exact sink ID and read `info.params.Format` after negotiation. Ignore the advertised rates in `EnumFormat`. While the silent test stream is connected, verify the rate again before changing volume. The two-second wake window and 50 ms polling interval are engineering choices. [wpctl](https://pipewire.pages.freedesktop.org/wireplumber/tools/wpctl.html) checks the default ID and serial and controls volume. GNU stty provides noncanonical input. A dedicated writer feeds paced blocks of audio or silence. A stalled playback aborts the test and the program terminates the child on exit. The Nix package supplies these tools while leaving the active EasyEffects installation up to the user.
* The digital limits, cap, practice starting point, pulse envelope, catches, response timing, pacing estimates, 40-trial guard, interpolation, numerical resolution and limiter adjustments are engineering choices. They are neither clinical norms nor exposure limits. Physical listening, completion time, attenuation for generic earbuds and Flatpak behavior remain unverified.
* Run `cargo test --locked` and `cargo test --locked simulated_report -- --nocapture` for the silent simulated listener. Tests cover threshold counting, bilateral extensions, state and pause, waveform isolation, gain and bandwidth, impulse norms, peak response, schema, plugin order and one-shot confirmation. See `--help` for exit codes.
