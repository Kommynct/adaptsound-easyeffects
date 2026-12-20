use crate::{
    Error, Result, command,
    preset::Effects,
    tester::{self, Keys, Player, Trial, Volume},
};
use serde_json::Value;
use std::{
    fs::File,
    io::{Read, Write},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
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
        let dump =
            command(&mut Command::new("pw-dump")).ok_or(Error::Audio("cannot query PipeWire"))?;
        let graph: Value =
            serde_json::from_str(&dump).map_err(|_| Error::Audio("invalid PipeWire graph"))?;
        let info = &graph
            .as_array()
            .and_then(|a| {
                a.iter().find(|v| {
                    v["id"].as_u64() == id.parse().ok()
                        && v["info"]["props"]["media.class"] == "Audio/Sink"
                })
            })
            .ok_or(Error::Audio("default sink not found"))?["info"];
        let name = info["props"]["node.name"]
            .as_str()
            .ok_or(Error::Audio("missing sink name"))?
            .to_owned();
        let format = &info["params"]["Format"][0];
        let rate = format["rate"]
            .as_u64()
            .filter(|r| (16001..=384000).contains(r))
            .ok_or(Error::Audio(
                "no usable negotiated sink rate, wake the output and retry",
            ))? as u32;
        if format["channels"] != 2 || name == "easyeffects_sink" {
            return Err(Error::Audio(
                "select physical stereo headphones as system default",
            ));
        }
        println!("Default stereo sink {name} • {rate} Hz");
        Ok(Self {
            id,
            serial,
            name,
            rate,
            original: None,
        })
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
}
impl Terminal {
    pub fn open() -> Result<Self> {
        let tty = File::open("/dev/tty").map_err(|_| Error::Audio("no controlling terminal"))?;
        let saved = stty(&["-g"])?;
        stty(&["-icanon", "-echo", "-isig", "min", "0", "time", "0"])?;
        Ok(Self { saved, tty })
    }
}
impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = writeln!(std::io::stdout());
        let _ = stty(&[self.saved.trim()]);
    }
}
impl Keys for Terminal {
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
    if bytes.iter().any(|b| matches!(b, b'p' | b'q' | 3 | 27)) {
        return Err(Error::Pause);
    }
    Ok(bytes.iter().find_map(|b| match b {
        b' ' => Some(true),
        b'n' | b'N' => Some(false),
        _ => None,
    }))
}

struct Stream(Child);
impl Drop for Stream {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.wait();
    }
}
// UNVERIFIED on physical hardware with audible stimuli. Tested through a
// private null sink. External termination can prevent terminal/volume restoration.
pub struct Pipe<'a> {
    rate: u32,
    sink: String,
    pcm: Vec<u8>,
    effects: &'a (dyn Effects + Sync),
}
impl<'a> Pipe<'a> {
    pub fn new(sink: &Sink, effects: &'a (dyn Effects + Sync)) -> Self {
        Self {
            rate: sink.rate,
            sink: sink.name.clone(),
            pcm: vec![0; sink.rate as usize * 8],
            effects,
        }
    }
    // Prime with silence and check both links before sending nonzero samples.
    fn prime(&self, gap_ms: u64, stop: &AtomicBool) -> Result<Stream> {
        let name = format!("adaptsound_{}", std::process::id());
        let mut stream = Stream(
            Command::new("timeout")
                .args([
                    "--kill-after=1",
                    "6",
                    "pw-cat",
                    "--playback",
                    "--raw",
                    "--format",
                    "f32",
                    "--channels",
                    "2",
                    "--channel-map",
                    "FL,FR",
                    "--rate",
                    &self.rate.to_string(),
                    "--latency",
                    "40ms",
                    "--properties",
                    &format!("{{ node.name = \"{name}\" }}"),
                    "--target",
                    "easyeffects_sink",
                    "-",
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|_| Error::Audio("cannot start pw-cat"))?,
        );
        let mut remaining = self.rate as usize * gap_ms as usize / 1000 * 8;
        let silence = [0; 8192];
        while remaining > 0 {
            if stop.load(Ordering::Relaxed) {
                return Ok(stream);
            }
            let n = remaining.min(silence.len());
            stream.send(&silence[..n])?;
            remaining -= n;
        }
        let links = command(Command::new("pw-link").arg("-l"))
            .ok_or(Error::Audio("cannot inspect links"))?;
        for ch in ["FL", "FR"] {
            for (src, dst) in [
                (&name[..], "easyeffects_sink"),
                ("ee_soe_output_level", &self.sink[..]),
            ] {
                if !links.contains(&format!("{src}:output_{ch}\n  |-> {dst}:playback_{ch}")) {
                    return Err(Error::Audio(
                        "cannot confirm stereo route through EasyEffects to default sink",
                    ));
                }
            }
        }
        if self
            .effects
            .call(&["-b", "3"])
            .is_none_or(|v| v.trim() != "2")
        {
            return Err(Error::Audio("EasyEffects bypass active or unknown"));
        }
        Ok(stream)
    }
    pub fn check(&self) -> Result<()> {
        self.prime(650, &AtomicBool::new(false))?;
        println!("Silent stereo route verified, no volume changes");
        Ok(())
    }
}
impl Stream {
    fn send(&mut self, data: &[u8]) -> Result<()> {
        self.0
            .stdin
            .as_mut()
            .unwrap()
            .write_all(data)
            .map_err(|_| Error::Audio("pw-cat pipe closed"))
    }
}

// Keep terminal input independent of pipe backpressure, process startup,
// route checks on a replay, and pw-cat draining its last samples.
impl Player for Pipe<'_> {
    fn play(&mut self, t: Trial, keys: &mut dyn Keys) -> Result<Option<bool>> {
        let stop = AtomicBool::new(false);
        let initial = if t.replay {
            None
        } else {
            tester::synth(&mut self.pcm, self.rate, t)?;
            let stream = self.prime(t.gap_ms, &stop)?;
            // Drop buffered duplicates from the previous answer only before a
            // new question opens. Replays keep the same question open.
            keys.poll()?;
            prompt("Listen")?;
            Some(stream)
        };
        thread::scope(|scope| {
            let worker = scope.spawn(|| {
                let mut stream = match initial {
                    Some(s) => s,
                    None => self.prime(t.gap_ms, &stop)?,
                };
                // A short fade on early response avoids truncating a sine peak.
                let frames = (self.rate as usize / 200).max(2);
                for (index, chunk) in self.pcm.chunks_mut(frames * 8).enumerate() {
                    if stop.load(Ordering::Relaxed) {
                        if index != 0 {
                            fade(chunk);
                            stream.send(chunk)?;
                        }
                        break;
                    }
                    stream.send(chunk)?;
                }
                drop(stream.0.stdin.take());
                if !stream.0.wait().is_ok_and(|s| s.success()) {
                    return Err(Error::Audio("pw-cat playback failed"));
                }
                Ok(())
            });
            let response = loop {
                match keys.poll() {
                    Ok(None) if !worker.is_finished() => thread::sleep(Duration::from_millis(3)),
                    other => break other,
                }
            };
            stop.store(true, Ordering::Relaxed);
            let response = response?;
            if let Some(heard) = response {
                println!("\r{:<54}", if heard { "Heard" } else { "Not heard" });
            } else if !t.replay {
                prompt("Repeating")?;
            }
            worker.join().map_err(|_| Error::Internal)??;
            Ok(response)
        })
    }
}

fn prompt(status: &str) -> Result<()> {
    print!("\r{status}  [Space] Heard  [N] Not heard  [P] Pause");
    std::io::stdout()
        .flush()
        .map_err(|_| Error::Audio("terminal unavailable"))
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
fn only_explicit_answers_count_and_pause_wins() {
    assert_eq!(answer(b"").unwrap(), None);
    assert_eq!(answer(b"\nx").unwrap(), None);
    assert_eq!(answer(b"  n").unwrap(), Some(true));
    assert_eq!(answer(b"n ").unwrap(), Some(false));
    assert_eq!(answer(b"N").unwrap(), Some(false));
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
