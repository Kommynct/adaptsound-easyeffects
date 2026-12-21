use crate::{
    Error, Result, command,
    panel::Panel,
    preset::Effects,
    tester::{self, Console, Player, Trial, Update, Volume},
};
use serde_json::Value;
use std::{
    fs::File,
    io::{Read, Write},
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

const DEFAULT: &str = "@DEFAULT_AUDIO_SINK@";
fn wp(args: &[&str]) -> Result<String> {
    command(Command::new("wpctl").args(args)).ok_or(Error::Audio("wpctl failed"))
}

fn inspect(name: &str) -> Result<(String, String)> {
    let info = wp(&["inspect", name])?;
    let id = info
        .strip_prefix("id ")
        .and_then(|s| s.split_once(','))
        .map(|x| x.0)
        .filter(|s| s.parse::<u32>().is_ok())
        .ok_or(Error::Audio("unknown sink id"))?;
    let serial = info
        .lines()
        .find_map(|s| s.split_once("object.serial = "))
        .ok_or(Error::Audio("unknown sink serial"))?
        .1;
    Ok((id.into(), serial.into()))
}

fn playback() -> Command {
    let mut cmd = Command::new("pw-cat");
    cmd.args([
        "--playback",
        "--raw",
        "--format",
        "f32",
        "--channels",
        "2",
        "--channel-map",
        "FL,FR",
        "--target",
        "easyeffects_sink",
    ])
    .stdout(Stdio::null())
    .stderr(Stdio::null());
    cmd
}

fn negotiated_rate(info: &Value) -> Result<Option<u32>> {
    // EnumFormat lists capabilities. Only Format describes the active stream.
    let format = &info["params"]["Format"][0];
    if format.is_null() {
        return Ok(None);
    }
    if format["channels"] != 2 {
        return Err(Error::Audio(
            "select physical stereo headphones as system default",
        ));
    }
    let rate = format["rate"]
        .as_u64()
        .filter(|r| (16001..=384000).contains(r))
        .ok_or(Error::Audio("invalid negotiated sink rate"))?;
    Ok(Some(rate as u32))
}

fn sink_format(graph: &Value, id: u32) -> Result<(String, Option<u32>)> {
    // A numeric pw-dump filter can return several nodes.
    let info = &graph
        .as_array()
        .and_then(|rows| {
            rows.iter().find(|node| {
                node["id"] == id && node["info"]["props"]["media.class"] == "Audio/Sink"
            })
        })
        .ok_or(Error::Audio("default sink not found"))?["info"];
    let name = info["props"]["node.name"]
        .as_str()
        .ok_or(Error::Audio("missing sink name"))?;
    if name == "easyeffects_sink" {
        return Err(Error::Audio(
            "select physical stereo headphones as system default",
        ));
    }
    Ok((name.to_owned(), negotiated_rate(info)?))
}

fn sink_info(id: &str) -> Result<(String, Option<u32>)> {
    let dump =
        command(Command::new("pw-dump").arg(id)).ok_or(Error::Audio("cannot query PipeWire"))?;
    let graph: Value =
        serde_json::from_str(&dump).map_err(|_| Error::Audio("invalid PipeWire graph"))?;
    sink_format(
        &graph,
        id.parse().map_err(|_| Error::Audio("unknown sink id"))?,
    )
}

fn wait_rate(id: &str, name: &str) -> Result<u32> {
    let start = Instant::now();
    loop {
        let (current, rate) = sink_info(id)?;
        if current != name {
            return Err(Error::Audio("default sink changed"));
        }
        if let Some(rate) = rate {
            return Ok(rate);
        }
        if start.elapsed() >= Duration::from_secs(2) {
            return Err(Error::Audio(
                "no negotiated sink rate after silence, check the EasyEffects output",
            ));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

pub struct Sink {
    id: String,
    serial: String,
    name: String,
    pub rate: u32,
    original: Option<String>,
}
impl Sink {
    pub fn detect() -> Result<Self> {
        let (id, serial) = inspect(DEFAULT)?;
        let (name, rate) = sink_info(&id)?;
        let rate = if let Some(rate) = rate {
            rate
        } else {
            // Suspended sinks may expose no Format until a stream starts.
            // pw-cat chooses the probe rate. Never use it for synthesis or EQ.
            let zero =
                File::open("/dev/zero").map_err(|_| Error::Audio("cannot open silence source"))?;
            let mut probe = playback()
                .arg("-")
                .stdin(zero)
                .spawn()
                .map_err(|_| Error::Audio("cannot start silent pw-cat probe"))?;
            let result = wait_rate(&id, &name);
            let _ = probe.kill();
            let _ = probe.wait();
            result?
        };
        let sink = Self {
            id,
            serial,
            name,
            rate,
            original: None,
        };
        sink.check()?;
        println!("Default stereo sink {} • {rate} Hz", sink.name);
        Ok(sink)
    }
    fn check(&self) -> Result<()> {
        let (id, serial) = inspect(DEFAULT)?;
        if id != self.id || serial != self.serial {
            return Err(Error::Audio("default sink changed"));
        }
        Ok(())
    }
    fn volume(&self) -> Result<String> {
        let v = wp(&["get-volume", &self.id])?;
        v.trim()
            .strip_prefix("Volume: ")
            .filter(|x| x.parse::<f64>().is_ok_and(|n| n.is_finite() && n >= 0.))
            .map(str::to_owned)
            .ok_or(Error::Audio("sink muted or unknown volume"))
    }
}
impl Volume for Sink {
    fn full(&mut self) -> Result<()> {
        self.check()?;
        if self.original.is_none() {
            self.original = Some(self.volume()?);
        }
        wp(&["set-volume", &self.id, "100%"])?;
        if self.volume()? != "1.00" {
            return Err(Error::Audio("could not confirm 100% volume"));
        }
        Ok(())
    }
    fn restore(&mut self) -> Result<()> {
        if let Some(old) = self.original.take() {
            let err = Error::Audio("could not restore volume, check headphones before use");
            if inspect(&self.id).is_ok_and(|(_, serial)| serial == self.serial)
                && wp(&["set-volume", &self.id, &old]).is_ok()
            {
                return Ok(());
            }
            return Err(err);
        }
        Ok(())
    }
}
impl Drop for Sink {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}

fn stty(args: &[&str]) -> Result<String> {
    command(Command::new("stty").args(args).stdin(Stdio::inherit()))
        .ok_or(Error::Audio("stty failed, use an interactive terminal"))
}
pub struct Terminal {
    saved: String,
    tty: File,
    panel: Panel,
}
impl Terminal {
    pub fn open() -> Result<Self> {
        let tty = File::open("/dev/tty").map_err(|_| Error::Audio("no controlling terminal"))?;
        let saved = stty(&["-g"])?;
        stty(&["-icanon", "-echo", "-isig", "min", "0", "time", "0"])?;
        Ok(Self {
            saved,
            tty,
            panel: Panel::new(),
        })
    }
}
impl Drop for Terminal {
    fn drop(&mut self) {
        self.panel.close();
        let _ = stty(&[self.saved.trim()]);
    }
}
impl Console for Terminal {
    fn show(&mut self, update: Update) -> Result<()> {
        if matches!(update, Update::Track { .. }) {
            let size = stty(&["size"])?;
            if let Some((rows, cols)) = size.trim().split_once(' ') {
                self.panel
                    .resize(rows.parse().unwrap_or(0), cols.parse().unwrap_or(0));
            }
        }
        self.panel.show(update)
    }
    fn finish(&mut self) -> Result<()> {
        self.show(Update::Finish)?;
        let end = Instant::now() + Duration::from_secs(2);
        while Instant::now() < end {
            self.poll()?;
            thread::sleep(POLL);
        }
        Ok(())
    }
    fn poll(&mut self) -> Result<Option<bool>> {
        let mut buf = [0; 64];
        let n = self
            .tty
            .read(&mut buf)
            .map_err(|_| Error::Audio("keyboard read failed"))?;
        answer(&buf[..n])
    }
}

fn answer(bytes: &[u8]) -> Result<Option<bool>> {
    if bytes
        .iter()
        .any(|b| matches!(b, b'p' | b'P' | b'q' | 3 | 27))
    {
        return Err(Error::Pause);
    }
    let mut reply = None;
    for b in bytes {
        match b {
            b'u' | b'U' | 8 | 127 => {
                // An answer and its correction can arrive in one terminal read.
                return if reply.is_some() {
                    Ok(None)
                } else {
                    Err(Error::Undo)
                };
            }
            b' ' if reply.is_none() => reply = Some(true),
            b'n' | b'N' if reply.is_none() => reply = Some(false),
            _ => {}
        }
    }
    Ok(reply)
}

const STALLED: Error = Error::Audio("pw-cat stopped or stalled");
const POLL: Duration = Duration::from_millis(3);

// Keep the stream connected across volume and routing checks. Write silence
// between pulses. Pace small blocks so a large stdin pipe cannot buffer
// hundreds of milliseconds of audio ahead of a response.
fn feed(
    mut stdin: std::process::ChildStdin,
    rate: u32,
    requests: mpsc::Receiver<Trial>,
    done: mpsc::SyncSender<()>,
    stop: Arc<AtomicBool>,
) -> Result<()> {
    let frames = rate as usize / 200;
    let silence = vec![0; frames * 8];
    let mut pcm = vec![0; tester::pulse_frames(rate) * 8];
    let mut next = Instant::now();
    let mut send = |block: &[u8]| -> Result<()> {
        let now = Instant::now();
        if next > now {
            thread::sleep(next - now)
        }
        if now.saturating_duration_since(next) > Duration::from_millis(30) {
            next = now;
        }
        stdin.write_all(block).map_err(|_| STALLED)?;
        next += Duration::from_secs_f64((block.len() / 8) as f64 / rate as f64);
        Ok(())
    };
    loop {
        match requests.try_recv() {
            Err(TryRecvError::Disconnected) => return Ok(()),
            Err(TryRecvError::Empty) => send(&silence)?,
            Ok(t) => {
                if !t.replay {
                    tester::synth(&mut pcm, rate, t)?;
                }
                for (index, block) in pcm.chunks_mut(frames * 8).enumerate() {
                    if stop.load(Ordering::Acquire) {
                        if index != 0 {
                            fade(block);
                            send(block)?;
                        }
                        break;
                    }
                    send(block)?;
                }
                done.send(()).map_err(|_| STALLED)?;
            }
        }
    }
}

// UNVERIFIED on physical hardware with audible stimuli. Tested through a
// private null sink. External termination can prevent terminal/volume restoration.
pub struct Pipe<'a> {
    child: Child,
    worker: Option<thread::JoinHandle<Result<()>>>,
    requests: mpsc::SyncSender<Trial>,
    done: mpsc::Receiver<()>,
    stop: Arc<AtomicBool>,
    links: [String; 4],
    effects: &'a dyn Effects,
    finished: Instant,
}

impl Drop for Pipe<'_> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
impl<'a> Pipe<'a> {
    pub fn new(sink: &Sink, effects: &'a dyn Effects) -> Result<Self> {
        let name = format!("adaptsound_{}", std::process::id());
        let rate = sink.rate;
        let mut child = playback()
            .args([
                "--rate",
                &rate.to_string(),
                "--latency",
                "10ms",
                "--properties",
                &format!("{{ node.name = \"{name}\" }}"),
                "-",
            ])
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|_| Error::Audio("cannot start pw-cat"))?;
        let stdin = child.stdin.take().ok_or(STALLED)?;
        let (requests, rx) = mpsc::sync_channel(1);
        let (tx, done) = mpsc::sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let worker = thread::spawn(move || feed(stdin, rate, rx, tx, cancel));
        let links = std::array::from_fn(|i| {
            let ch = ["FL", "FR"][i % 2];
            let (src, dst) = if i < 2 {
                (name.as_str(), "easyeffects_sink")
            } else {
                ("ee_soe_output_level", sink.name.as_str())
            };
            format!("{src}:output_{ch}\n  |-> {dst}:playback_{ch}")
        });
        Ok(Self {
            child,
            worker: Some(worker),
            requests,
            done,
            stop,
            links,
            effects,
            finished: Instant::now(),
        })
    }
    fn linked(&self) -> Result<bool> {
        let links = command(Command::new("pw-link").arg("-l"))
            .ok_or(Error::Audio("cannot inspect links"))?;
        Ok(self.links.iter().all(|s| links.contains(s)))
    }
    fn check_bypass(&self) -> Result<()> {
        if !self.effects.active() {
            return Err(Error::Audio("EasyEffects bypass active or unknown"));
        }
        Ok(())
    }
    pub fn check(&self, sink: &Sink) -> Result<()> {
        let start = Instant::now();
        while !self.linked()? {
            if start.elapsed() > Duration::from_secs(2) {
                return Err(Error::Audio(
                    "cannot confirm stereo route through EasyEffects to default sink",
                ));
            }
            thread::sleep(Duration::from_millis(20));
        }
        self.check_bypass()?;
        sink.check()?;
        if wait_rate(&sink.id, &sink.name)? != sink.rate {
            return Err(Error::Audio(
                "sink rate changed during setup, restart the test",
            ));
        }
        println!("Silent stereo route verified, no volume changes");
        Ok(())
    }
}
impl Player for Pipe<'_> {
    fn play(&mut self, t: Trial, keys: &mut dyn Console) -> Result<Option<bool>> {
        if !self.linked()? {
            return Err(Error::Audio("EasyEffects output route changed"));
        }
        self.check_bypass()?;
        // Account for elapsed wpctl and route checks inside the gap.
        let due = self.finished + Duration::from_millis(t.gap_ms);
        loop {
            if let Some(answer) = keys.poll()?
                && t.replay
            {
                self.finished = Instant::now();
                keys.show(Update::Answer(answer))?;
                return Ok(Some(answer));
            }
            if Instant::now() >= due {
                break;
            }
            thread::sleep(POLL);
        }
        if !t.replay {
            keys.show(Update::Listen)?;
        }
        self.stop.store(false, Ordering::Release);
        self.requests.try_send(t).map_err(|_| STALLED)?;
        let start = Instant::now();
        let result = loop {
            match keys.poll() {
                Ok(None) => {}
                response => {
                    // A pause must also stop the writer before restoring volume.
                    self.stop.store(true, Ordering::Release);
                    if let Ok(Some(heard)) = response {
                        keys.show(Update::Answer(heard))?;
                    }
                    self.done
                        .recv_timeout(Duration::from_secs(1))
                        .map_err(|_| STALLED)?;
                    break response;
                }
            }
            match self.done.try_recv() {
                Ok(()) => break Ok(None),
                Err(TryRecvError::Empty) if start.elapsed() < Duration::from_secs(2) => {
                    thread::sleep(POLL)
                }
                _ => return Err(STALLED),
            }
        };
        self.finished = Instant::now();
        result
    }
}
fn fade(buf: &mut [u8]) {
    let frames = buf.as_chunks_mut::<8>().0;
    let last = frames.len().saturating_sub(1);
    for (i, frame) in frames.iter_mut().enumerate() {
        let gain = (last - i) as f32 / last.max(1) as f32;
        for sample in frame.as_chunks_mut::<4>().0 {
            *sample = (f32::from_ne_bytes(*sample) * gain).to_ne_bytes();
        }
    }
}

#[test]
fn suspended_sink_requires_a_real_stereo_format() {
    let mut graph = serde_json::json!([
        {"id":29,"info":{"props":{"node.name":"Dummy-Driver"}}},
        {"id":31,"info":{"props":{"node.name":"headphones","media.class":"Audio/Sink"},
            "params":{"Format":[],"EnumFormat":[{"rate":48000,"channels":2}]}}}
    ]);
    assert_eq!(
        sink_format(&graph, 31).unwrap(),
        ("headphones".into(), None)
    );
    assert!(sink_format(&graph, 29).is_err());
    graph[1]["info"]["params"]["Format"] = serde_json::json!([{"rate":44100,"channels":2}]);
    assert_eq!(sink_format(&graph, 31).unwrap().1, Some(44100));
    graph[1]["info"]["params"]["Format"][0]["channels"] = 1.into();
    assert!(sink_format(&graph, 31).is_err());
    graph[1]["info"]["params"]["Format"] = serde_json::json!([{"rate":16000,"channels":2}]);
    assert!(sink_format(&graph, 31).is_err());
}

#[test]
fn only_explicit_answers_count_and_pause_wins() {
    assert_eq!(answer(b"").unwrap(), None);
    assert_eq!(answer(b"\nx").unwrap(), None);
    assert_eq!(answer(b"  n").unwrap(), Some(true));
    assert_eq!(answer(b"n ").unwrap(), Some(false));
    assert_eq!(answer(b"N").unwrap(), Some(false));
    for key in [b'u', b'U', 8, 127] {
        assert!(matches!(answer(&[key]), Err(Error::Undo)));
        assert_eq!(answer(&[b'n', key]).unwrap(), None);
        assert!(matches!(answer(&[key, b'P']), Err(Error::Pause)));
    }
    assert!(matches!(answer(b" p"), Err(Error::Pause)));
}

#[test]
fn early_answer_fades_without_crossfeed() {
    let mut data = [0u8; 8 * 5];
    for frame in data.as_chunks_mut::<8>().0 {
        frame[4..].copy_from_slice(&0.01f32.to_ne_bytes());
    }
    fade(&mut data);
    for (i, frame) in data.as_chunks::<8>().0.iter().enumerate() {
        assert_eq!(frame[..4], [0; 4]);
        assert_eq!(
            f32::from_ne_bytes(frame[4..].try_into().unwrap()),
            0.01 * (4 - i) as f32 / 4.
        );
    }
}
