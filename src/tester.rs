use crate::{Error, Result, Session};
use std::{fs::File, io::Read};

// Design limits in digital peak dBFS. UNVERIFIED: acoustic output at the ear.
pub const START: i32 = -90;
// Practice aims for recognition, then measurement drops to a quieter level.
pub const PRACTICE: i32 = -75;
pub fn pulse_frames(rate: u32) -> usize {
    rate as usize / 2
}

pub const CEILING: i32 = -35; // exclusive
pub const FLOOR: i32 = -120;
pub const EAR: [&str; 2] = ["left", "right"];
const ORDER: [u32; 8] = [1000, 2000, 3000, 4000, 6000, 8000, 500, 250];
const EXTRA: [(u32, u32, u32); 3] = [(1000, 1500, 2000), (500, 750, 1000), (250, 375, 500)];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Task {
    pub ear: usize,
    pub hz: u32,
    pub retest: bool,
}

impl Session {
    pub fn plan(&self) -> Vec<Task> {
        let mut plan = Vec::new();
        let ears = [self.first, 1 - self.first];
        for ear in ears {
            for hz in ORDER {
                plan.push(Task {
                    ear,
                    hz,
                    retest: false,
                });
            }
        }
        // Measure both ears at the union of triggered interoctaves.
        for (lo, hz, hi) in EXTRA {
            if self
                .ears
                .iter()
                .any(|m| matches!((m.get(&lo),m.get(&hi)),(Some(a),Some(b)) if a.abs_diff(*b)>=20))
            {
                for ear in ears {
                    plan.push(Task {
                        ear,
                        hz,
                        retest: false,
                    });
                }
            }
        }
        for ear in ears {
            plan.push(Task {
                ear,
                hz: 1000,
                retest: true,
            });
        }
        plan
    }
    pub fn next(&self) -> Option<Task> {
        self.plan().into_iter().find(|t| {
            if t.retest {
                self.repeat[t.ear].is_none()
            } else {
                !self.ears[t.ear].contains_key(&t.hz)
            }
        })
    }
    pub fn record(&mut self, t: Task, db: i32) {
        if t.retest {
            self.repeat[t.ear] = Some(db)
        } else {
            self.ears[t.ear].insert(t.hz, db);
        }
    }
    pub(super) fn start(&self, t: Task) -> i32 {
        let ear = &self.ears[t.ear];
        // Inclusive bounds select the original 1 kHz reading on a retest.
        let lower = ear.range(..=t.hz).next_back();
        let upper = ear.range(t.hz..).next();
        let estimate = match (lower, upper) {
            (Some((&lo, &a)), Some((&hi, &b))) if lo != hi => {
                let x = (t.hz as f64 / lo as f64).ln() / (hi as f64 / lo as f64).ln();
                let db = a as f64 + x * (b - a) as f64;
                (db / 5.).round() as i32 * 5
            }
            (Some((_, &db)), _) | (_, Some((_, &db))) => db,
            (None, None) => return START,
        };
        // Only seed the first trial. All ascending responses must be measured anew.
        (estimate - 5).clamp(START, -65)
    }
}

#[derive(Clone, Copy)]
pub struct Trial {
    pub task: Task,
    pub db: i32,
    pub silent: bool,
    pub gap_ms: u64,
    pub replay: bool,
}

pub trait Player {
    // None means replay the identical stimulus, never a negative answer.
    fn play(&mut self, t: Trial, keys: &mut dyn Console) -> Result<Option<bool>>;
}
#[derive(Clone, Copy)]
pub enum Update {
    Track {
        task: Task,
        done: usize,
        total: usize,
        practice: bool,
    },
    Listen,
    Answer(bool),
}
pub trait Console {
    fn show(&mut self, _update: Update) -> Result<()> {
        Ok(())
    }
    fn poll(&mut self) -> Result<Option<bool>>;
}
pub trait Volume {
    fn full(&mut self) -> Result<()>;
    fn restore(&mut self) -> Result<()>;
}

pub struct Test<'a> {
    pub player: &'a mut dyn Player,
    pub keys: &'a mut dyn Console,
    pub volume: &'a mut dyn Volume,
    pub random: File,
}

impl Test<'_> {
    fn present(&mut self, task: Task, db: i32, silent: bool) -> Result<bool> {
        if !(FLOOR..CEILING).contains(&db) {
            return Err(Error::Limit);
        }
        let mut replay = false;
        loop {
            let mut byte = [0];
            self.random
                .read_exact(&mut byte)
                .map_err(|_| Error::Audio("random gap unavailable"))?;
            self.volume.full()?;
            let t = Trial {
                task,
                db,
                silent,
                replay,
                gap_ms: if replay { 275 } else { 125 } + u64::from(byte[0]) * 51 / 256,
            };
            if let Some(heard) = self.player.play(t, self.keys)? {
                return Ok(heard);
            }
            replay = true;
        }
    }
    pub fn run(
        &mut self,
        s: &mut Session,
        mut save: impl FnMut(&Session) -> Result<()>,
    ) -> Result<()> {
        let result = self.measure(s, &mut save);
        self.volume.restore()?;
        result
    }
    fn measure(
        &mut self,
        s: &mut Session,
        save: &mut impl FnMut(&Session) -> Result<()>,
    ) -> Result<()> {
        while let Some(t) = s.next() {
            let total = s.plan().len();
            let done =
                s.ears.iter().map(|m| m.len()).sum::<usize>() + s.repeat.iter().flatten().count();
            let track = |practice| Update::Track {
                task: t,
                done,
                total,
                practice,
            };
            let mut start = s.start(t);
            if s.ears[t.ear].is_empty() {
                self.keys.show(track(true))?;
                let mut db = PRACTICE;
                while !self.present(t, db, false)? {
                    db += 5;
                }
                start = if db == PRACTICE { START } else { db - 10 };
            }
            self.keys.show(track(false))?;
            let mut count = 0;
            let db = threshold(start, |level| {
                count += 1;
                if count == 3 && done % 4 == 2 {
                    let heard = self.present(t, level, true)?;
                    s.catches += 1;
                    s.false_alarms += u32::from(heard);
                }
                self.present(t, level, false)
            })?;
            s.record(t, db);
            save(s)?;
        }
        Ok(())
    }
}

// Only a trial reached via a +5 step counts. Two hits in the last
// three ascending visits at the same level suffice (including two of two).
pub fn threshold(mut db: i32, mut trial: impl FnMut(i32) -> Result<bool>) -> Result<i32> {
    let mut history = [0u8; ((CEILING - FLOOR) / 5) as usize];
    let mut ascending = false;
    for _ in 0..40 {
        if !(FLOOR..CEILING).contains(&db) {
            return Err(Error::Limit);
        }
        let heard = trial(db)?;
        if ascending {
            let h = &mut history[((db - FLOOR) / 5) as usize];
            *h = (*h << 1 | u8::from(heard)) & 7;
            if h.count_ones() >= 2 {
                return Ok(db);
            }
        }
        db += if heard { -10 } else { 5 };
        ascending = !heard;
    }
    Err(Error::Inconsistent)
}

// One 500 ms pulse per presentation. No allocation per frame. Native-endian f32.
pub fn synth(buf: &mut [u8], rate: u32, t: Trial) -> Result<()> {
    if !(FLOOR..CEILING).contains(&t.db) || t.task.hz * 2 >= rate {
        return Err(Error::Limit);
    }
    buf.fill(0);
    if t.silent {
        return Ok(());
    }
    let amplitude = 10f64.powf(t.db as f64 / 20.);
    let step = std::f64::consts::TAU * t.task.hz as f64 / rate as f64;
    let n = pulse_frames(rate);
    let ramp = rate as usize / 50;
    for (j, frame) in buf.as_chunks_mut::<8>().0.iter_mut().take(n).enumerate() {
        let dist = j.min(n - 1 - j);
        let env = if dist >= ramp {
            1.
        } else {
            0.5 - 0.5 * (std::f64::consts::PI * dist as f64 / ramp as f64).cos()
        };
        let sample = (amplitude * env * (step * j as f64).sin()) as f32;
        let k = t.task.ear * 4;
        frame[k..k + 4].copy_from_slice(&sample.to_ne_bytes());
    }
    Ok(())
}
