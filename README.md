# AdaptSound

AdaptSound is a Linux terminal listening test for stereo headphones. It estimates separate left and right thresholds through the current physical playback path, fits an EQ to their relative shape and can update **one existing EasyEffects output equalizer**. No headphone model database is involved.

**Use a familiar, comfortable volume before you begin.** Pause other media, lower external amplifiers, check fit and use a quiet room. During the test, AdaptSound tries to silence other playback, including calls and notifications. Test tones bypass software effects, including limiters. Pause immediately if anything is uncomfortable. A limit on digital samples cannot establish a safe sound pressure or exposure. See [WHO safe listening guidance](https://www.who.int/news-room/questions-and-answers/item/deafness-and-hearing-loss-safe-listening).

This is uncalibrated personal EQ. It measures the listener, transducer, seal, electronics and environment together. It cannot produce dB HL, diagnose hearing loss or prescribe a hearing aid. There is no masking. A tone can be perceived in the opposite ear.

## Quick start

Use PipeWire with WirePlumber, `pw-cat`, `pw-dump`, `stty` and an interactive terminal. WirePlumber’s `wpexec` enables automatic muting. The Nix flake supplies the command-line tools. Your desktop supplies the PipeWire session and EasyEffects.

Run **`adaptsound`** (or `nix run .` from the checkout) to test, generate a correction with strict headroom and choose whether to apply it. The test verifies the route automatically. You can keep EasyEffects open during the test. Quit it completely when prompted before applying, verify the output EQ number, then type `apply` and reopen EasyEffects.

To run the steps separately with Nix, use these commands. The first is an optional silent check. Quit EasyEffects before the last command.

```sh
nix run . -- check
nix run . -- test
nix run . -- generate
nix run . -- load
```

Or build with `cargo build --release --locked` and use `./target/release/adaptsound --help`. The pinned shell uses Rust 1.99.1. No root privileges, graphical test UI or changes to system audio policy are required.

| Command | What happens |
|---|---|
| `check` | Stream digital silence and verify both physical links and playback conditions. |
| `test` | Collect readings, checkpoint progress and preview the fitted controls and headroom. |
| `generate` | Refit the completed session for the selected output and stage a private correction. |
| `load` | Recompute and verify the staged correction, select the output EQ and offer to apply it while EasyEffects is closed. |
| `run` or no command | Test, generate and offer to apply. Cancelling application leaves the staged correction available for `load`. |

* The default output must be a physical stereo sink. Alternatively use `--output=NODE` with the exact PipeWire `node.name` on each command. Find it with `wpctl status -n`. No command changes the system default. Use the same headphones, output, profile, gain, fit and amplifier throughout.
* Enter a name, mode, cap, headphone type and better ear. Press Enter for left if unsure. Confirm the warning with `start`. During each ear's practice, **Space** means clear and comfortable. **N** increases the next practice pulse by 5 dB. Stop if the level is unsuitable and restart after adjusting it yourself.
* During measurement **Space** means heard, even faintly, and **N** means unheard. Wait to hear the same question again. No Enter is needed. The first answer ends the question. Wait for the counter to advance before the next answer. Silent trials work the same way.
* **U** or **Backspace** undoes one answer, including practice, catches and changes of ear or frequency. Undo remains available for two seconds after the last answer. **P**, **q**, Escape or Ctrl-C pauses. Use `test --resume` or `run --resume` to restart the incomplete frequency. Undo history starts fresh on resume.
* Set `NO_COLOR=1` for plain styling. A small terminal uses one status line. Allow several minutes with prompt answers. Repeats add listening time. The estimate is a pacing aid, with no time deadline. `--debug` enables command diagnostics. `--bayesian` remains accepted for testing.
* The default correction fraction is 0.5. Set `--strength=0` through `--strength=1` on test, generate or run. The cap defaults to 6 dB and accepts 0–12 dB. `boost+cut` is the default. `boost-only` constrains Bell gains to be nonnegative. `--no-limiter` is accepted for compatibility. AdaptSound never adds or changes a limiter.
* Strict headroom is the default for `run`, `test` previews and `generate`. The explicit `--strict-headroom` flag still works. Use `--sine-headroom` for the previous steady-sine setting, which can give louder output but allows transients to clip. This changes EQ input gain only. `load` keeps the staged mode, including for older corrections. Run `adaptsound generate` again to switch a completed test to strict headroom without retesting.

## Direct playback and recovery

The native [EasyEffects 8.3.3 hearing test](https://github.com/wwmm/easyeffects/blob/v8.3.3/src/contents/docs/user_interface/testsignals.md) links a [two-channel source to the selected output](https://github.com/wwmm/easyeffects/blob/v8.3.3/src/test_signals.cpp). AdaptSound keeps automated Bayesian testing, eight mandatory frequencies, conditional extensions, catches, retests, answer undo, checkpoints and a shared normal-hearing reference.

AdaptSound leaves the default output, device volume, device mute, app volume levels and routing unchanged. It accepts a device-backed ALSA or BlueZ stereo sink with an identifiable active output route and profile. It rejects virtual, ambiguous, muted, silent, amplified or uninspectable paths. A suspended output may need a short targeted silence probe to expose its active format. Supported negotiated rates are 20–384 kHz. A device lacking the required graph data fails closed.

[Using pw-cat](https://docs.pipewire.org/page_man_pw-cat_1.html), the stream targets the sink's serial and requests no fallback, move, reconnect, target restoration or remix. See [WirePlumber linking](https://pipewire.pages.freedesktop.org/wireplumber/policies/linking.html), [stream state](https://pipewire.pages.freedesktop.org/wireplumber/daemon/configuration/stream.html) and [PipeWire properties](https://docs.pipewire.org/page_man_pipewire-props_7.html). Policy can override requests. Before sending a tone, the program checks the child process, negotiated rates, active nodes and **exactly two** active outgoing links, FL to FL and FR to FR on the selected sink. An extra tap, a swapped channel or an effects node in the path fails verification. Existing connections belonging to other programs are left alone.

During `test` and the listening part of `run`, a temporary [WirePlumber script](src/quiet.lua) watches existing and new playback streams on the server. It temporarily sets the mixer ceiling (`channelmix.max-volume`) to zero on supported, unmuted application streams, including apps using other outputs. This preserves each app’s volume and mute controls. It leaves inputs and hardware sinks alone. When the test stream closes, including on pause or a route fault, the helper restores each surviving stream’s previous ceiling. The `check`, `generate` and `load` commands do not mute apps. If the helper itself is forcibly killed, a stream may stay silent until restarted.

**Waiting for quiet** (or **Audio busy**) means another unmuted application has an active playback link to the selected output. This can happen before a mute takes effect or if `wpexec` is unavailable. AdaptSound fades out the interrupted pulse, ignores answers during the interruption and waits for 300 ms of quiet before repeating the same question at the same level. The counter stays put. Pause and undo still work. If the message persists, pause the other app. A running stream can carry silence.

The [pw-dump monitor](https://docs.pipewire.org/page_man_pw-dump_1.html) checks each update against the verified route. A notification can change the media tag or latency on a shared port without changing either channel. These updates are harmless. A change in gain, mute, channel assignment, negotiated format, output, clock rate or test links still stops playback. A fresh graph check follows each presentation before an answer is accepted. The saved path includes the server cookie, device and node serials, route, profile, codec when available, format, rate and channel gains. Reconnection, a server restart or a different level can require a new test.

Monitoring and muting are asynchronous. Short sounds can slip through. The interference check covers direct application streams and can miss sound mixed through an effects chain. It cannot retract buffered samples, detect every coalesced event or observe physical knobs, firmware DSP or fit changes. If noise affected an answer, use **U** to repeat that question.

The digital peak range is **−120 to −40 dBFS inclusive**, including fine probes. Practice begins at −75 dBFS. If the first pulse is clear, measurement starts at −90 dBFS. Otherwise it begins 10 dB below the clear level. A miss at the top, hit at the floor or exhausted practice range stops the test (exit 6). Check fit and playback level. Avoid raising the volume to chase a threshold. Unresolved evidence stops with exit 7. No missing reading is guessed. A path fault exits with code 5.

State lives in `$XDG_STATE_HOME/adaptsound` (default `~/.local/state/adaptsound`). Keep it private. `session.json` contains readings, modeled intervals and playback identifiers. Each completed track and cross-track undo updates it by private file write, sync and rename under a session lock. New tests replace the checkpoint after the silent check. New sessions use version 8. Version 7 checkpoints keep their original schedule, local intervals and staging format when resumed. Start a new test to use the new rules. Completed versions 1–6 remain readable for generation. They may include coloration from the old chain. Partial legacy sessions lack a verified direct path and must restart. A forced kill can leave the terminal in noncanonical mode. Use `stty sane` if needed.

## How the estimate works

The [ASHA procedure](https://www.asha.org/policy/GL2005-00014/) and [BSA procedure](https://www.thebsa.org.uk/wp-content/uploads/2024/01/Recommended-Procedure-Pure-Tone-Audiometry-2018.pdf) describe controlled audiometry. AdaptSound uses self-paced 500 ms sine pulses with 20 ms raised-cosine ramps, an early-answer fade up to 5 ms, randomized 275–325 ms repeat gaps and 125–175 ms target gaps between questions. Its duration, decision rules, limits and priors are engineering choices. **Human accuracy and perceived improvement remain unverified.**

1. Measure 1 kHz in each ear first. Each ear gets 250, 500, 1000, 2000, 3000, 4000, 6000 and 8000 Hz. Complete one frequency per ear in each pair. Earlier readings vary the lead ear deterministically without three successive tracks on one side. Add 375, 750 or 1500 Hz in both ears when either ear's adjacent octave endpoints differ by at least 20 dB. Also measure a gap of 18 or 19 dB if the two local 90% intervals allow a difference of 20 dB. This 2 dB margin and including 250–500 Hz are project choices. The [ASHA procedure](https://www.asha.org/policy/GL2005-00014/) gives the 20 dB rule from 500 to 2000 Hz. Later reliability checks never change the schedule. Repeat 1 kHz independently in both ears. Flag differences over 5 dB and keep the original anchor.
2. For each ear, [Gaussian conditioning](https://gaussianprocess.org/gpml/chapters/RW2.pdf#page=10) uses a −75 dBFS mean, covariance `144 + 100 exp(−x²/2)` at distance x octaves, 49 dB² additional diagonal variance and 9 dB² observation variance. Frequency scheduling retains the original coarse information score for reproducible checkpoint order. Retests use a fresh prior and start 5 dB below the original reading, limited to −90 through −65 dBFS.
3. Within a track, 81 hypotheses represent detection midpoints spaced by 1 dB. Mix 90% normalized Gaussian and 10% uniform mass. For level L and midpoint T use `P(heard) = p + (0.98 − p)/(1 + exp(−(L − T)/1.65))`. The lower asymptote p is 0.02, rising to 0.08 on later tracks after a false alarm. One silent catch per complete group of four tracks is scheduled before probe two or three. Silent answers never count as threshold observations. Replays without answers add no evidence.
4. Maximize predicted answer entropy minus mean conditional entropy over allowed levels. Start non-anchor tracks between −90 and −65 dBFS. Probe on a relative 5 dB grid during broad unbracketed exploration, 2 dB near threshold or with conflicts and 1 dB when the bracket is consistent and the central 90% span is at most 10 dB. A move can span several grid steps, limited to +5 or −10 dB. Prioritize an unresolved bracket or missing confirmations near convergence. See [active audiometry research](https://pmc.ncbi.nlm.nih.gov/articles/PMC8521968/).
5. Require both a hit and a miss. Count confirmations within −2 to +6 dB of the median for hits, mirrored for misses. Require two each, three misses for inversions of at least 5 dB, three hits with conflict or an unexpectedly quiet estimate (over 4 dB below prediction), four hits after a previous false alarm or over 9 dB below prediction. The central 90% span must be at most 7.4 dB, tightened to 5.5 dB at 1 kHz or with a large inversion. A consistent bracket normally closes to 1 dB. After 12 probes a wider bracket can finish with span up to 9 dB, two local misses and two or three local hits. Stop unresolved after 36 answered probes.
6. Once a track otherwise qualifies to finish, check for a large difference. If the opposite ear has already been measured at that frequency and the gap to the rounded posterior median is 34–46 dB, seek five more answers. If that median is also at least 10 dB from the prediction and all five probes fit within the limit, divide out the cross-frequency prior before confirmation. This keeps the local responses and reduces bias toward neighboring frequencies. On the first side, seek two extra answers only for a prediction error of at least 18 dB outside 1 kHz. Apply this check once, skip final retests and keep the 36-probe limit. The usual convergence requirements still apply.
7. Report a rounded posterior median, using the first audible endpoint of a consistent 1 dB bracket if within 2 dB of the median and below the upper interval limit. Quantiles interpolate within unit-width cells, clipped to the test range. The displayed 90% interval rounds outward. **A 1 dB stimulus grid does not imply 1 dB accuracy.** Drift, false alarms and fatigue can make these intervals too narrow. Inspect the catches and retest flags before applying.

### How to read the ranges

The saved quantiles describe each track under the local response model. After both retests, version 8 also estimates how uncertain the thresholds were **at the start of the session**. It widens the ranges when the answers favor a noisier response model or the retests disagree. When both ears shift together sufficiently, the range also extends toward the possible starting level. Later readings get a larger allowance. This uses existing answers and never changes the recorded levels or 1 kHz anchor.

The displayed ranges and EQ confidence weights use this adjustment. The [simulation report](SIMULATION.md) gives the equations and measured coverage. These are empirical uncertainty ranges. A pair of retests cannot establish the cause or timing of a shift. A sudden change, drift in one ear or an unreliable retest can mislead the estimate. Repeat the test under stable conditions if the report warns about drift or inconsistent answers.

For on-ear and over-ear headphones, a 40 dB difference triggers an unmasked asymmetry warning. If the measured difference falls short, a precautionary warning appears when the two intervals still permit a 40 dB gap. These warnings prompt a recheck. [BSA masking rule 1](https://www.thebsa.org.uk/wp-content/uploads/2024/01/Recommended-Procedure-Pure-Tone-Audiometry-2018.pdf#page=16) concerns calibrated transducers. Its 55 dB insert criterion assumes suitable insertion. Consumer in-ear attenuation is unknown, so the CLI reports the difference without that flag.

## Why retain the relative threshold reference?

The existing [ISO 226:2003 Table 1](https://cdn.standards.iteh.ai/samples/34222/d93363dbdafa470aab734f04d091065b/ISO-226-2003.pdf#page=9) **Tf** values match the [2023 revision](https://www.iso.org/standard/83117.html) at every stored frequency. The [2023 table](https://cdn.standards.iteh.ai/samples/83117/6afa5bd94e0e4f32812c28c3b0a7b8ac/ISO-226-2023.pdf#page=10) updates other loudness parameters. AdaptSound uses the absolute threshold column only as a relative shape. A suprathreshold equal-loudness contour describes tones judged equally loud at a chosen loudness level. Flat acoustic response and preferred headphone tuning are different goals.

| Hz | 250 | 315 | 400 | 500 | 630 | 800 | 1000 | 1250 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Tf, dB SPL | 11.4 | 8.6 | 6.2 | 4.4 | 3.0 | 2.2 | 2.4 | 3.5 |
| Hz | 1600 | 2000 | 2500 | 3150 | 4000 | 5000 | 6300 | 8000 |
| Tf, dB SPL | 1.7 | −1.3 | −4.2 | −6.0 | −5.4 | −1.5 | 6.0 | 12.6 |

[ISO 389-7:2019](https://www.iso.org/standard/77365.html) uses binaural sound-field listening. The frontal free-field reference uses sinusoidal tones and sound pressure at the listener location with the listener absent. Its diffuse-field reference uses noise bands. Neither pressure is the pressure inside an occluded ear canal. [ISO 389-1](https://www.iso.org/standard/69855.html), [389-2](https://www.iso.org/standard/4378.html) and [389-8](https://www.iso.org/standard/32440.html) give monaural calibration references for supra-aural, insert and circumaural transducers with particular couplers or ear simulators. Those zeros cannot be transferred to arbitrary consumer headphones. [Research on ear-canal calibration](https://pmc.ncbi.nlm.nih.gov/articles/PMC4223983/) shows how insertion depth and canal acoustics change measured thresholds.

No reviewed reference establishes a universal monaural digital headphone threshold. Retaining the free-field shape avoids adding an unmeasured headphone transfer function. It leaves errors from pinna and ear-canal transfer, binaural versus monaural listening, ambient masking, playback level, individual variation and the specific detection task. A normal listener can still receive substantial correction.

Interpolate Tf linearly in log frequency with fraction `ln(f/a)/ln(b/a)`. At 375, 750, 1500, 3000 and 6000 Hz this gives 6.8484, 2.4161, 2.1706, −5.6200 and 4.4167 dB. The last four differ by at most 0.23 dB from the additional free-field entries in [ISO 389-7 Table 1](https://cdn.standards.iteh.ai/samples/77365/97393e65c9ad4562b34505e71374498a/ISO-389-7-2019.pdf#page=9). Those entries do not resolve the headphone calibration problem. Tests pin all stored and interpolated values.

```text
A = min(T_left(1000), T_right(1000)) − Tf(1000)
deviation_e(f) = T_e(f) − Tf(f) − A
target_e(f) = clamp(strength × deviation_e(f), lower, cap)
```

T is measured in peak dBFS. A removes one common offset, including any fixed peak-to-RMS convention. No absolute SPL conversion occurs. The same A preserves interaural differences before strength and clipping. The lower limit is −cap or zero. The default half-gain rule is a user-adjustable heuristic.

## Combined response and headroom

[EasyEffects 8.3.3](https://github.com/wwmm/easyeffects/blob/v8.3.3/src/equalizer.cpp) binds LSP `para_equalizer_x32_lr`. Verified [1.2.37](https://github.com/lsp-plugins/lsp-plugins/releases/download/1.2.37/lsp-plugins-src-1.2.37.tar.gz) and [1.2.38](https://github.com/lsp-plugins/lsp-plugins/releases/download/1.2.38/lsp-plugins-src-1.2.38.tar.gz) source bundles map split IIR, decramp Off, Bell, APO (DR), x1 to `FLT_DR_APO_PEAKING` in `para_equalizer.cpp`. In `Filter.cpp`, use w = 2π min(f, 0.49 Fs)/Fs, A = 10^(gain/40), α = sin(w)/(2 max(Q, 0.1)). The numerator is (1+αA, −2 cos w, 1−αA) and denominator (1+α/A, −2 cos w, 1−α/A). Normalize in f32 and analyze in f64. Disabled bands are identities.

* Build a continuous log-frequency Hermite curve through the target gains. Harmonic slopes vanish at extrema and endpoints. Include geometric midpoints across octave gaps as candidate filters, never as measurements. No target is extrapolated beyond 250–8000 Hz.
* Fit the cascade on 321 log-spaced points plus the measured frequencies. Each octave has equal grid density. Measured points get eight extra units of weight. Interpolate confidence from `clamp((6 / interval_width)², 0.35, 1.5)` with unit weight for legacy readings. The weights, bounds and gain penalty are engineering choices.
* Compare three bandwidth scales using seven alternating coordinate sweeps on the combined dB residual. Recompute each change using the rounded section response. Refine each shared Q against both channels with peak-error and cap penalties. Limit Q to 0.45–4.5 and remove inactive bands. Check absolute peaks through Nyquist and rescale each side if needed. This deterministic constrained fit has no global optimum guarantee.
* Compute both bounds for the final cascade. Use the larger of the two channels' values for the chosen mode, floored at zero, for shared attenuation. Round positive attenuation upward to 0.01 dB and add 0.01 dB margin.
* Strict headroom (default) uses 20 log10 of the impulse L1 norm. For input samples bounded by one, convolution bounds output magnitude by that norm. The residual state bound factors each denominator into two geometric series using its largest pole radius r and bounds the inverse norm by 1/(1−r)². Include downstream numerator norms. Check every 256 samples and add the remaining bound below 1e−10. Reject instability, failure to converge in two million samples or required input below −36 dB.
* `--sine-headroom` uses the peak from DC to Nyquist with 65,537 samples and refined local maxima. It covers a modeled full-scale steady sine. Multiple simultaneous tones and transients can exceed that peak.

These are numerical bounds for the selected linear EQ at the assumed rate. They exclude upstream overload, downstream processing, intersample reconstruction and acoustic exposure. The negotiated sink rate is a proxy for the plugin's processing rate. Resampling, a different EasyEffects output or a later rate change can invalidate the fit. Regenerate for the intended rate.

## Applying to EasyEffects

Use an existing **output** Equalizer in EasyEffects 8.3.3 with LSP LV2 EQ revision 0.41 or 0.42. Native takes precedence over Flatpak. Unknown versions fail closed. See the [pipeline schema](https://github.com/wwmm/easyeffects/blob/v8.3.3/src/contents/kcfg/easyeffects_db_streamoutputs.kcfg), [EQ schema](https://github.com/wwmm/easyeffects/blob/v8.3.3/src/contents/kcfg/easyeffects_db_equalizer.kcfg) and [channel schema](https://github.com/wwmm/easyeffects/blob/v8.3.3/src/contents/kcfg/easyeffects_db_equalizer_channel.kcfg).

1. Generate writes `NAME.eq.json` beside the session. This private file holds the session, output, rate, fitted controls and headroom choice. It is never imported as a full preset. Load checks the recomputed result against it. Regenerate if stale.
2. **Quit EasyEffects completely before applying.** The [live interface](https://github.com/wwmm/easyeffects/blob/v8.3.3/src/local_server.cpp) updates individual properties and has no transactional batch. AdaptSound checks the [native lock](https://github.com/wwmm/easyeffects/blob/v8.3.3/src/util.cpp) and socket or the Flatpak process list. Leave it closed until the command finishes. AdaptSound never kills or restarts it.
3. Choose an instance by number, for example `--eq=2` for `equalizer#2`. Multiple instances require an explicit choice. With one, verify the displayed number. Type `apply` to confirm. Changing the selected EQ overwrites its old filters. Save a copy first if you want to recover them later.
4. AdaptSound reads `StreamOutputs.plugins` in `easyeffectsrc`. It edits only the chosen `[soe][Equalizer#N]` and left/right groups of `equalizerrc` in `$XDG_CONFIG_HOME/easyeffects/db` (default `~/.config/easyeffects/db`) or the Flatpak app's config directory. It retains bypass, output trim, view state and other compatible fields. Positive output trim requires additional input attenuation. Balance and pitch reset to neutral. Unused band types and solos must be off because all 32 ports are bound. Input EQs, other output EQs, other effects, order, blocklists, routing and presets are untouched.
5. The program validates the complete edit, acquires the [KConfig writer lock](https://github.com/KDE/kconfig/blob/master/src/core/kconfiginibackendreader_p.h#L354-L368), stages and syncs one private file, rechecks closure and original file contents, renames atomically and syncs the directory. Interruption around rename leaves the complete old or new file. A post-rename sync error leaves durability uncertain. Avoid concurrent editors. The checks cannot exclude a noncooperating writer. Reopen EasyEffects and verify the active EQ. Bypass or automatic preset loading can hide or replace the change.

## Validation

See [the paired comparison, numerical tests, integration checks and limitations](SIMULATION.md).

On 15,997 completed pairs in a fresh synthetic cohort, the follow-up reduced missed extensions from 296 to 64 and missed hard 40 dB flags from 493 to 274. Including precautionary warnings, missed alerts changed from six to seven. Extra interoctave measurements rose from 312 to 666 pairs. Median presentations increased from 140 to 143 and P95 from 180 to 190.

The nominal 90% ranges covered 90.5% of initial thresholds when thresholds rose in both ears, 87.4% with strongly inconsistent answers and 81.4% when only one ear drifted. They covered 93.4% across standard cases. Coverage and error depend on the listener model. Human perceptual validation remains outstanding.
