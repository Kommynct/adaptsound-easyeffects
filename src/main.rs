#![forbid(unsafe_code)]
mod audio;
mod bayes;
mod dsp;
mod panel;
mod preset;
mod route;
mod tester;
#[cfg(test)]
mod tests;

use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    env,
    fs::{self, File},
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    sync::atomic::{AtomicBool, Ordering},
};
use tester::{EAR, Test};

const HELP: &str = "adaptsound [run|test|generate|load|check] [options]
run (default)   test, generate and offer to update one output EQ
test            run the Bayesian test and save only
generate        stage a private correction for the completed session
load            apply the staged correction with EasyEffects closed
--eq=N          select output equalizer#N for run or load
check           verify the route with digital silence and unchanged volume
--resume        continue the saved test from the last completed frequency
--strict-headroom   use the impulse L1 bound for transients (default)
--sine-headroom     use the steady sine peak only (transients may clip)
--no-limiter    accepted for compatibility. No limiter changes
--output=NODE   physical PipeWire node.name (default system output)
--strength=F    fraction of relative deviation to correct (0–1, default 0.5)
--debug         show command diagnostics
Space = heard, N = not heard, no key = repeat at the same level.
U / Backspace = undo one answer, P / q / Esc / Ctrl-C = save and pause.
Exit codes
0 success   2 usage/input   3 missing EasyEffects   4 schema unknown
5 audio/terminal   6 level limit   7 inconsistent responses   8 state
9 write failure   10 stale correction   11 headroom   12 paused   13 internal";
static DEBUG: AtomicBool = AtomicBool::new(false);
#[derive(Debug)]
enum Error {
    Input(&'static str),
    Missing,
    Schema(String),
    Audio(&'static str),
    Limit,
    Inconsistent,
    State,
    Write,
    Stale,
    Dsp,
    Pause,
    Undo,
    Internal,
}
type Result<T> = std::result::Result<T, Error>;
impl Error {
    fn explain(self) -> (u8, String) {
        match self {
            Self::Input(m) => (2, m.into()),
            Self::Missing => (3, "EasyEffects unavailable".into()),
            Self::Schema(v) => (4, format!("schema unknown for {v}, no preset written")),
            Self::Audio(m) => (5, m.into()),
            Self::Limit => (6, "threshold unreachable at this playback level. Check fit and comfortable volume, then start a new test".into()),
            Self::Inconsistent => (
                7,
                "inconsistent responses, stopping without a preset".into(),
            ),
            Self::State => (8, "state missing, invalid, busy or inaccessible".into()),
            Self::Write => (9, "write or sync failed, check the destination before retrying".into()),
            Self::Stale => (10, "correction missing or stale, check output and run generate".into()),
            Self::Dsp => (11, "headroom cannot be bounded within EQ range".into()),
            Self::Pause => (12, "paused, use --resume to continue".into()),
            Self::Undo | Self::Internal => (13, "internal error".into()),
        }
    }
}
fn main() -> ExitCode {
    std::panic::set_hook(Box::new(|_| {}));
    if let Err(err) = std::panic::catch_unwind(run).unwrap_or(Err(Error::Internal)) {
        let (code, s) = err.explain();
        let _ = writeln!(io::stderr(), "adaptsound: {}", s.replace(['\n', '\r'], " "));
        return code.into();
    }
    ExitCode::SUCCESS
}
fn command(c: &mut Command) -> Option<String> {
    let out = c.env("LC_ALL", "C").output();
    if DEBUG.load(Ordering::Relaxed) {
        eprintln!(
            "{c:?} {:?}",
            out.as_ref()
                .map(|o| (o.status, String::from_utf8_lossy(&o.stderr)))
        );
    }
    let o = out.ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}
fn home() -> Result<PathBuf> {
    env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(Error::State)
}
fn xdg(key: &str, fallback: &str) -> Result<PathBuf> {
    Ok(env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or(home()?.join(fallback)))
}
fn atomic(path: &Path, value: &Value) -> Result<()> {
    let data = serde_json::to_vec_pretty(value).map_err(|_| Error::Write)?;
    replace(path, &data, || Ok(()))
}
fn replace(path: &Path, data: &[u8], validate: impl FnOnce() -> Result<()>) -> Result<()> {
    let dir = path.parent().ok_or(Error::Write)?;
    fs::create_dir_all(dir).map_err(|_| Error::Write)?;
    let tmp = dir.join(format!(".adaptsound-{}.tmp", std::process::id()));
    let mut f = File::options()
        .create_new(true)
        .mode(0o600)
        .write(true)
        .open(&tmp)
        .map_err(|_| Error::Write)?;
    let result = (|| {
        f.write_all(data)
            .and_then(|_| f.sync_all())
            .map_err(|_| Error::Write)?;
        validate()?;
        fs::rename(&tmp, path).map_err(|_| Error::Write)?;
        File::open(dir)
            .and_then(|f| f.sync_all())
            .map_err(|_| Error::Write)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
fn ask(label: &str, default: &str) -> Result<String> {
    print!("{label} [{default}] ");
    io::stdout()
        .flush()
        .map_err(|_| Error::Input("terminal unavailable"))?;
    let mut line = String::new();
    if io::stdin().read_line(&mut line).unwrap_or(0) == 0 {
        return Err(Error::Input("input closed"));
    }
    Ok(if line.trim().is_empty() {
        default
    } else {
        line.trim()
    }
    .to_owned())
}
#[derive(Debug, Default)]
struct Session {
    name: String,
    cut: bool,
    cap: f64,
    strength: f64,
    kind: String,
    first: usize,
    version: u64,
    ears: [BTreeMap<u32, i32>; 2],
    repeat: [Option<i32>; 2],
    catches: u32,
    noise: i32,
    false_alarms: u32,
    path: Value,
    bounds: BTreeMap<tester::Task, [i32; 4]>,
}
impl Session {
    fn new(name: String, mode: &str, cap: f64, kind: String, first: &str) -> Result<Self> {
        if name.is_empty()
            || name.len() > 96
            || name.trim() != name
            || name.starts_with(['.', '-'])
            || name
                .chars()
                .any(|c| !c.is_alphanumeric() && !" _-".contains(c))
        {
            return Err(Error::Input(
                "use letters, digits, spaces, underscores or hyphens in the profile name",
            ));
        }
        if !(0.0..=12.0).contains(&cap)
            || !matches!(mode, "boost-only" | "boost+cut")
            || !matches!(&*kind, "over-ear" | "on-ear" | "in-ear")
            || !EAR.contains(&first)
        {
            return Err(Error::Input(
                "invalid mode, cap (0–12 dB), headphone type or ear",
            ));
        }
        Ok(Self {
            name,
            version: 8,
            strength: 0.5,
            cut: mode == "boost+cut",
            cap,
            kind,
            first: usize::from(first == "right"),
            ..Self::default()
        })
    }
    fn prompt(ask: impl Fn(&str, &str) -> Result<String>) -> Result<Self> {
        let name = ask("Profile name", "AdaptSound")?;
        let mode = ask("Mode (boost+cut | boost-only)", "boost+cut")?;
        let cap = ask("Cap in dB (0–12)", "6")?
            .parse()
            .map_err(|_| Error::Input("invalid cap"))?;
        let kind = ask("Headphones (over-ear | on-ear | in-ear)", "over-ear")?;
        let first = ask("Better ear (left | right, Enter if unsure)", "left")?;
        Self::new(name, &mode, cap, kind, &first)
    }
    fn value(&self) -> Value {
        let mut results = Vec::new();
        for t in self.plan() {
            if let Some(v) = self.level(t) {
                let mut row = json!([t.ear, t.hz, t.retest, v]);
                if self.version >= 7 {
                    row.as_array_mut().unwrap().push(json!(self.bounds.get(&t)));
                }
                results.push(row);
            }
        }
        let mut state = json!({"version":self.version,"name":self.name,"mode":if self.cut{"boost+cut"}else{"boost-only"},
            "strength":self.strength,"path":self.path,"cap":self.cap,"kind":self.kind,"first":EAR[self.first],"results":results,
            "catches":self.catches,"false-alarms":self.false_alarms});
        if self.version >= 8 {
            state["noise"] = json!(self.noise);
        }
        state
    }
    fn decode(v: &Value) -> Option<Self> {
        let mut s = Self::new(
            v["name"].as_str()?.into(),
            v["mode"].as_str()?,
            v["cap"].as_f64()?,
            v["kind"].as_str()?.into(),
            v["first"].as_str()?,
        )
        .ok()?;
        if let Some(strength) = v.get("strength") {
            s.strength = strength.as_f64()?;
            if !(0.0..=1.).contains(&s.strength) {
                return None;
            }
        }
        s.path = v["path"].clone();
        s.version = v["version"].as_u64()?;
        if !(1..=8).contains(&s.version) {
            return None;
        }
        for row in v["results"].as_array()? {
            let t = s.next()?;
            let db = i32::try_from(row[3].as_i64()?).ok()?;
            if !(tester::FLOOR..=tester::CEILING - 5).contains(&db) {
                return None;
            }
            let mut expected = json!([t.ear, t.hz, t.retest, db]);
            if s.version >= 7 {
                let b: [i32; 4] = serde_json::from_value(row[4].clone()).ok()?;
                if !b.is_sorted()
                    || b[0] < tester::FLOOR * 10
                    || b[3] > (tester::CEILING - 5) * 10
                    || b[0] == b[3]
                    || !(b[0]..=b[3]).contains(&(10 * db))
                {
                    return None;
                }
                s.bounds.insert(t, b);
                expected.as_array_mut()?.push(row[4].clone());
            }
            if row != &expected || (s.version < 7 && db % 5 != 0) {
                return None;
            }
            s.record(t, db);
        }
        if s.version >= 8 {
            s.noise = v["noise"].as_i64()?.try_into().ok()?;
            if s.noise.unsigned_abs() > s.bounds.len() as u32 * bayes::MAX_NOISE as u32 {
                return None;
            }
        }
        s.catches = v["catches"].as_u64()?.try_into().ok()?;
        s.false_alarms = v["false-alarms"].as_u64()?.try_into().ok()?;
        (s.false_alarms <= s.catches && s.catches <= 24).then_some(s)
    }
    fn warning(&self, diff: u32) -> &'static str {
        // BSA 2018 rule 1, supra/circumaural. UNVERIFIED: arbitrary
        // in-ear products are not necessarily correctly fitted clinical inserts.
        if self.kind != "in-ear" && diff >= 40 {
            "threshold may be unreliable"
        } else {
            ""
        }
    }
    fn report(&self, bands: &[dsp::Band], h: &dsp::Headroom, strict: bool) {
        if self.version >= 7 {
            println!("Bayesian test");
        } else {
            println!(
                "Legacy session • version {} • may include processing from the previous chain",
                self.version
            );
        }
        println!(
            "{} • {} • {:.0}% correction • {} • cap {} dB",
            self.name,
            self.kind,
            self.strength * 100.,
            if self.cut { "boost+cut" } else { "boost-only" },
            self.cap
        );
        println!(
            "Headroom (dB)          Left    Right\nSine peak           {:7.3}  {:7.3}\nImpulse L1          {:7.3}  {:7.3}",
            h.peak[0], h.peak[1], h.l1[0], h.l1[1]
        );
        println!(
            "Base EQ input {:+.3} dB ({})",
            h.input,
            if strict { "L1" } else { "sine peak" }
        );
        println!("Catch responses {}/{}", self.false_alarms, self.catches);
        if self.false_alarms > 0 {
            println!("Flag • responses to silence. Consider repeating the test before applying EQ.")
        }
        if self.kind == "in-ear" {
            println!("interaural attenuation not verified for in-ear")
        }
        println!(
            "Relative audiogram • pulsed sine • dBFS peak • no masking\n   Hz  class       left right |Δ| dB"
        );
        let intervals = self.intervals();
        for (&f, &l) in &self.ears[0] {
            let r = self.ears[1][&f];
            let d = l.abs_diff(r);
            let bounds = |ear| {
                intervals.get(&tester::Task {
                    ear,
                    hz: f,
                    retest: false,
                })
            };
            if self.kind != "in-ear"
                && d < 40
                && let (Some(a), Some(b)) = (bounds(0), bounds(1))
                && (a[3] - b[0]).max(b[3] - a[0]) >= 400
            {
                println!("Flag • {f} Hz intervals allow a 40 dB difference. Consider a retest.");
            }

            println!(
                "{f:5}  {:10} {l:5} {r:5} {d:4}  {}",
                dsp::class(f),
                self.warning(d)
            );
        }
        if !intervals.is_empty() {
            let c = self.calibration();
            if c.widening >= 0.5 {
                println!("Flag • inconsistent responses. Consider repeating after a break.");
            }
            if c.drift != 0. {
                println!(
                    "Flag • both retests shifted (mean {:+.1} dB). Repeat under stable conditions before applying EQ.",
                    c.drift
                );
            }
            println!(
                "Estimated 90% ranges in dBFS, rounded outward. A 1 dB probe does not imply 1 dB accuracy."
            );
            if self.version >= 8 {
                println!(
                    "Ranges allow for inconsistent answers and possible drift since the start. Measured levels are unchanged."
                );
            }
            for (t, b) in &intervals {
                println!(
                    "{} {:5} Hz {} [{} … {}]",
                    EAR[t.ear],
                    t.hz,
                    if t.retest { "retest" } else { "" },
                    b[0].div_euclid(10),
                    -(-b[3]).div_euclid(10)
                );
            }
        }
        let [l, r] = self.repeat.map(Option::unwrap);
        println!(
            " 1000  baseline   {l:5} {r:5} {:4}  retest {}",
            l.abs_diff(r),
            self.warning(l.abs_diff(r))
        );
        for (e, ear) in EAR.iter().enumerate() {
            let d = self.ears[e][&1000].abs_diff(self.repeat[e].unwrap());
            if retest_flag(d) {
                println!("Flag • {ear} 1000 Hz baseline retest differs by {d} dB")
            }
        }
        println!("Final Bell controls • dB\n      Hz  class             Q     left    right");
        for b in bands {
            println!(
                "{:8.2}  {:12}  {:5.2}  {:+7.2}  {:+7.2}",
                b.hz,
                if b.measured {
                    dsp::class(b.hz as u32)
                } else {
                    "interpolated"
                },
                b.q,
                b.gain[0],
                b.gain[1]
            );
        }
    }
}

// A sensitivity analysis for the beginning of the session. Keep the local
// posterior and measured level intact. Use the same bounds in reports and EQ.
#[derive(Default)]
struct Calibration {
    widening: f64,
    drift: f64,
}
impl Calibration {
    fn adjust(&self, b: [i32; 4], progress: f64) -> [i32; 4] {
        let pad = self.widening * f64::from(b[3] - b[0]) * 0.5;
        let shift = 10. * self.drift * progress;
        let delta = [
            -pad - shift.max(0.),
            -0.35 * pad - 0.75 * shift.max(0.),
            0.35 * pad - 0.75 * shift.min(0.),
            pad - shift.min(0.),
        ];
        std::array::from_fn(|i| {
            (b[i] + delta[i].round() as i32).clamp(tester::FLOOR * 10, (tester::CEILING - 5) * 10)
        })
    }
}

impl Session {
    fn calibration(&self) -> Calibration {
        let [Some(l), Some(r)] = self.repeat else {
            return Calibration::default();
        };
        if self.version < 8 {
            return Calibration::default();
        }
        // Empirical sensitivity weights, not a clinical estimate of reliability.
        let a = l - self.ears[0][&1000];
        let b = r - self.ears[1][&1000];
        // Subtract the shifts to cancel common drift. Approximate the log
        // density ratio of broad versus narrow centered Gaussian errors.
        let mismatch = (0.04 * f64::from(a - b).powi(2) - 0.9).min(4.);
        let widening = 1.7 / (1. + (2. - self.noise as f64 / 1000. - mismatch).exp());
        let shift = f64::from(a + b) * 0.5;
        let drift = if a * b > 0 && shift.abs() >= 3.5 * (1. + widening) {
            shift
        } else {
            0.
        };
        Calibration { widening, drift }
    }

    fn intervals(&self) -> BTreeMap<tester::Task, [i32; 4]> {
        if self.bounds.is_empty() {
            return BTreeMap::new();
        }
        let c = self.calibration();
        let plan = self.plan();
        let tracks = (plan.len() - 2) as f64;
        plan.into_iter()
            .enumerate()
            .filter_map(|(i, t)| {
                let b = self.bounds.get(&t)?;
                let progress = ((i as f64 + 0.5) / tracks).min(1.);
                Some((t, c.adjust(*b, progress)))
            })
            .collect()
    }
}

fn retest_flag(difference: u32) -> bool {
    difference > 5
}

fn run() -> Result<()> {
    let (mut sub, mut resume) = (None, false);
    let mut headroom = None;
    let mut output = None;
    let mut eq = None;
    let mut strength = None;
    let mut explicit_bayesian = false;
    for arg in env::args().skip(1) {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{HELP}");
                return Ok(());
            }
            _ if arg.starts_with("--output=") && output.is_none() => {
                output = Some(arg[9..].to_owned())
            }
            _ if arg.starts_with("--strength=") && strength.is_none() => {
                strength = Some(
                    arg[11..]
                        .parse::<f64>()
                        .ok()
                        .filter(|v| (0.0..=1.).contains(v))
                        .ok_or(Error::Input("strength must be 0 to 1"))?,
                )
            }
            "--debug" => DEBUG.store(true, Ordering::Relaxed),
            "--bayesian" => explicit_bayesian = true, // compatibility with older commands
            "--resume" => resume = true,
            flag @ ("--strict-headroom" | "--sine-headroom") => {
                let strict = flag == "--strict-headroom";
                if headroom.is_some_and(|previous| previous != strict) {
                    return Err(Error::Input("choose only one headroom mode"));
                }
                headroom = Some(strict);
            }
            "--no-limiter" => (),
            _ if arg.starts_with("--eq=") && eq.is_none() => {
                eq = Some(
                    arg[5..]
                        .parse::<u32>()
                        .map_err(|_| Error::Input("invalid EQ number"))?,
                )
            }
            "run" | "test" | "generate" | "load" | "check" if sub.is_none() => sub = Some(arg),
            _ => return Err(Error::Input("invalid arguments, see --help")),
        }
    }
    let sub = sub.as_deref().unwrap_or("run");
    let testing = matches!(sub, "run" | "test");
    if resume && !testing {
        return Err(Error::Input("--resume requires run or test"));
    }
    if explicit_bayesian && !testing {
        return Err(Error::Input("--bayesian requires run or test"));
    }
    if eq.is_some() && !matches!(sub, "load" | "run") {
        return Err(Error::Input("--eq requires load or run"));
    }
    if sub == "load" && (strength.is_some() || headroom.is_some()) {
        return Err(Error::Input("specify strength or headroom on generate"));
    }
    if sub == "check" {
        let sink = route::Sink::detect(output.as_deref())?.negotiated()?;
        return audio::Pipe::new(&sink)?.route().confirm();
    }
    let dir = xdg("XDG_STATE_HOME", ".local/state")?.join("adaptsound");
    fs::create_dir_all(&dir).map_err(|_| Error::State)?;
    let lock = File::options()
        .create(true)
        .write(true)
        .truncate(false)
        .open(dir.join("lock"))
        .map_err(|_| Error::State)?;
    lock.try_lock().map_err(|_| Error::State)?;
    let file = dir.join("session.json");
    let mut s = if testing && !resume {
        Session::prompt(ask)?
    } else {
        let v = serde_json::from_slice(&fs::read(&file).map_err(|_| Error::State)?)
            .map_err(|_| Error::State)?;
        let saved = Session::decode(&v).ok_or(Error::State)?;
        if saved.version >= 7 && !saved.path.is_object() {
            return Err(Error::State);
        }
        saved
    };
    if let Some(value) = strength {
        s.strength = value;
    }
    if !testing && s.next().is_some() {
        return Err(Error::State);
    }
    let sink = route::Sink::detect(output.as_deref())?.negotiated()?;
    if !s.path.is_null() && s.path["sink"]["name"] != sink.name {
        return Err(Error::Audio(
            "choose the same physical output as the saved test",
        ));
    }
    let path = dir.join(format!("{}.eq.json", s.name));
    let (saved, strict) = if sub == "load" {
        let v: Value = serde_json::from_slice(&fs::read(&path).map_err(|_| Error::Stale)?)
            .map_err(|_| Error::Stale)?;
        let strict = v["strict"].as_bool().ok_or(Error::Stale)?;
        s.strength = v["session"]["strength"]
            .as_f64()
            .filter(|x| (0.0..=1.).contains(x))
            .ok_or(Error::Stale)?;
        (Some(v), strict)
    } else {
        (None, headroom.unwrap_or(true))
    };
    if testing && s.next().is_some() {
        println!("Bayesian test • accuracy on headphones unverified");
        if resume && (s.version < 7 || s.path.is_null()) {
            return Err(Error::Input(
                "legacy readings have no verified direct path. Start a new test",
            ));
        }
        // UNVERIFIED on physical hardware. This is a pacing estimate, not a timeout.
        println!("Estimate 2–4 minutes with prompt answers. Pause with p, q, Esc or Ctrl-C.");
        println!(
            "Tap Space for heard or N for not heard. Wait to repeat. U or Backspace undoes the last answer."
        );
        println!(
            "The test temporarily mutes other apps, including notifications and calls. Pause media first.
Use a familiar comfortable volume and leave it fixed.
Practice • Space confirms clear and comfortable, N goes up 5 dB.\nUse a quiet room, check headphone fit and lower any hardware amp. Stop for discomfort."
        );
        println!("Only the digital signal is capped. Acoustic level is unknown.");
        if sub == "run" {
            println!(
                "Applying requires an existing output equalizer and a fully closed EasyEffects."
            );
        }
        if !resume && file.exists() {
            println!("Starting replaces the previous test state. Use --resume to continue it.")
        }
        if ask("Type start to proceed", "cancel")? != "start" {
            return Err(Error::Input("cancelled"));
        }
        let save = |s: &Session| atomic(&file, &s.value()).map_err(|_| Error::State);
        let mut player = audio::Pipe::new(&sink)?;
        let path = player.route().fingerprint();
        if resume && s.path != path {
            return Err(Error::Audio(
                "saved playback conditions differ or are unknown. Start a new test",
            ));
        }
        s.path = path;
        if let Err(err) = player.quiet_others(&dir, &sink) {
            eprintln!(
                "Automatic muting unavailable ({err}). The test will wait for other playback to stop."
            );
        }
        let mut keys = audio::Terminal::open()?;
        save(&s)?;
        Test {
            player: &mut player,
            keys: &mut keys,
            random: File::open("/dev/urandom")
                .map_err(|_| Error::Audio("missing random source"))?,
        }
        .run(&mut s, save)?;
    }

    let bands = dsp::fit(&s, sink.rate)?;
    let head = dsp::analyze(&bands, sink.rate, strict)?;
    s.report(&bands, &head, strict);
    if sub == "test" {
        return Ok(());
    }
    let filters: Vec<_> = bands.iter().map(|b| json!([b.hz, b.q, b.gain])).collect();
    let staged = json!({"session":s.value(),"rate":sink.rate,"output":sink.name,"strict":strict,"input":head.input,"filters":filters});
    if let Some(saved) = saved {
        if staged != saved {
            return Err(Error::Stale);
        }
    } else {
        atomic(&path, &staged)?;
        println!("Correction staged at {}", path.display());
    }
    if sub == "generate" {
        return Ok(());
    }
    preset::apply(eq, &bands, head.input)
}
