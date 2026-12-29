use crate::{
    Error, Result, command,
    panel::Panel,
    route::{Guard, Sink},
    tester::{self, Console, Player, Trial, Update},
};

use std::{
    fs::{self, File},
    io::{Read, Seek, Write},
    os::unix::{fs::OpenOptionsExt, process::CommandExt},
    path::Path,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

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
    invalid: Arc<AtomicBool>,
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
        // A graph fault must silence playback even if terminal output blocks.
        if invalid.load(Ordering::Acquire) {
            return Err(STALLED);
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
                // A fade edits its block. Rebuild even a replay so an
                // interrupted pulse cannot leave a dip in the next one.
                tester::synth(&mut pcm, rate, t)?;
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
// private null sink. External termination can prevent terminal restoration.
pub struct Pipe {
    child: Child,
    quiet: Option<Child>,
    worker: Option<thread::JoinHandle<Result<()>>>,
    requests: mpsc::SyncSender<Trial>,
    done: mpsc::Receiver<()>,
    stop: Arc<AtomicBool>,
    guard: Option<Guard>,
    finished: Instant,
}

impl Drop for Pipe {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(helper) = &mut self.quiet {
            // Removing our stream tells the helper to restore its mutes.
            let end = Instant::now() + Duration::from_secs(2);
            while matches!(helper.try_wait(), Ok(None)) && Instant::now() < end {
                thread::sleep(POLL);
            }
            if !matches!(helper.try_wait(), Ok(Some(status)) if status.success()) {
                let _ = helper.kill();
                let _ = helper.wait();
                eprintln!(
                    "Could not verify playback restoration. Check other apps for muted audio."
                );
            }
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
impl Pipe {
    pub fn new(sink: &Sink) -> Result<Self> {
        let name = format!("adaptsound_{}", std::process::id());
        let rate = sink.rate;
        let mut child = sink
            .playback(&name)
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|_| Error::Audio("cannot start pw-cat"))?;
        let stdin = child.stdin.take().ok_or(STALLED)?;
        let (requests, rx) = mpsc::sync_channel(1);
        let (tx, done) = mpsc::sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let invalid = Arc::new(AtomicBool::new(false));
        let fault = invalid.clone();
        let worker = thread::spawn(move || feed(stdin, rate, rx, tx, cancel, fault));
        let mut player = Self {
            child,
            quiet: None,
            worker: Some(worker),
            requests,
            done,
            stop,
            guard: None,
            finished: Instant::now(),
        };
        player.guard = Some(Guard::new(sink, name, player.child.id(), invalid)?);
        player.finished = Instant::now();
        Ok(player)
    }

    pub fn quiet_others(&mut self, dir: &Path, sink: &Sink) -> std::io::Result<()> {
        // wpexec requires a regular file. Pass an unlinked private file
        // via stdin so there is no script to install or leave behind.
        let path = dir.join(format!(".quiet-{}.lua", std::process::id()));
        let mut script = File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        fs::remove_file(path)?;
        script.write_all(include_bytes!("quiet.lua"))?;
        script.rewind()?;
        let cfg = serde_json::json!({
            "server": sink.identity["server"].to_string(),
            "serial": self.route().stream_serial().to_string()
        });
        let mut cmd = Command::new("wpexec");
        cmd.arg("/dev/stdin")
            .arg(cfg.to_string())
            .stdin(script)
            .stdout(Stdio::null())
            .process_group(0); // survive a terminal hangup long enough to restore playback
        if !crate::DEBUG.load(Ordering::Relaxed) {
            cmd.stderr(Stdio::null());
        }
        self.quiet = Some(cmd.spawn()?);
        Ok(())
    }

    pub fn route(&self) -> &Guard {
        self.guard.as_ref().unwrap()
    }
}
impl Player for Pipe {
    fn play(&mut self, t: Trial, keys: &mut dyn Console) -> Result<Option<bool>> {
        let due = self.finished + Duration::from_millis(t.gap_ms);
        let mut waiting = false;
        let quiet = loop {
            let since = self.route().quiet_since()?;
            if !waiting && since.is_none_or(|q| q > self.finished) {
                waiting = true;
                keys.show(Update::Waiting)?;
            }
            // Keep pause and undo responsive, but discard answers during
            // interference and the settling gap before the next pulse.
            if let Some(answer) = keys.poll()?
                && t.replay
                && !waiting
            {
                self.route().confirm()?;
                if self.route().quiet_since()? == since {
                    self.finished = Instant::now();
                    keys.show(Update::Answer(answer))?;
                    return Ok(Some(answer));
                }
                continue;
            }
            if let Some(q) = since
                && Instant::now() >= due
                && (!waiting || q.elapsed() >= Duration::from_millis(300))
            {
                break q;
            }
            thread::sleep(POLL);
        };
        if !t.replay {
            keys.show(Update::Listen)?;
        } else if waiting {
            keys.show(Update::Replay)?;
        }
        self.stop.store(false, Ordering::Release);
        self.requests.try_send(t).map_err(|_| STALLED)?;
        let start = Instant::now();
        let result = loop {
            let interrupted = self.route().quiet_since()? != Some(quiet);
            let response = keys.poll();
            if interrupted || !matches!(response, Ok(None)) {
                self.stop.store(true, Ordering::Release);
                self.done
                    .recv_timeout(Duration::from_secs(1))
                    .map_err(|_| STALLED)?;
                break response?;
            }
            match self.done.try_recv() {
                Ok(()) => break None,
                Err(TryRecvError::Empty) if start.elapsed() < Duration::from_secs(2) => {
                    thread::sleep(POLL)
                }
                _ => return Err(STALLED),
            }
        };
        let finished = Instant::now();
        self.route().confirm()?;
        if self.route().quiet_since()? != Some(quiet) {
            // Keep the last clean timestamp. This also closes the late
            // answer window until a full, identical replay starts.
            return Ok(None);
        }
        self.finished = finished;
        if let Some(heard) = result {
            keys.show(Update::Answer(heard))?;
        }
        Ok(result)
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
