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
const MAX_TRACKS: usize = 2 * (8 + 3 + 1); // regular, triggered, retest
const MAX_PRACTICE: usize = ((CEILING - PRACTICE) / 5) as usize;
const LEGACY_ORDER: [u32; 8] = [1000, 2000, 3000, 4000, 6000, 8000, 500, 250];
const EXTRA: [(u32, u32, u32); 3] = [(1000, 1500, 2000), (500, 750, 1000), (250, 375, 500)];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Task {
    pub ear: usize,
    pub hz: u32,
    pub retest: bool,
}

impl Session {
    fn order(&self, ear: usize) -> [u32; 8] {
        let levels = &self.ears[ear];
        // Preserve the frequency order encoded by older checkpoints.
        if matches!(self.version, 3 | 5..) {
            return crate::bayes::order(levels);
        }
        // Decide only from earlier rounds so the completed prefix stays stable.
        // On a gentle slope, bracket the intermediate point before measuring it.
        let pair = |a, b, mid, end| {
            if matches!((levels.get(&a), levels.get(&b)), (Some(x), Some(y)) if x.abs_diff(*y) <= 5)
            {
                [end, mid]
            } else {
                [mid, end]
            }
        };
        let [a, b] = pair(1000, 2000, 3000, 4000);
        let [c, d] = pair(2000, 4000, 6000, 8000);
        [1000, 2000, a, 500, b, c, 250, d]
    }
    // Base this decision only on the two completed tracks. Later catches
    // and retests must never redraw an extension on resume or undo.
    fn extend(&self, ear: usize, lo: u32, hi: u32) -> bool {
        let levels = &self.ears[ear];
        let (Some(a), Some(b)) = (levels.get(&lo), levels.get(&hi)) else {
            return false;
        };
        let gap = a.abs_diff(*b);
        if gap >= 20 {
            return true;
        }
        let limits = |hz| {
            self.bounds.get(&Task {
                ear,
                hz,
                retest: false,
            })
        };
        self.version >= 8
            && gap >= 18
            && matches!((limits(lo),limits(hi)), (Some(a), Some(b)) if (a[3]-b[0]).max(b[3]-a[0])>=200)
    }

    pub fn plan(&self) -> Vec<Task> {
        let mut plan = Vec::with_capacity(MAX_TRACKS);
        let ears = [self.first, 1 - self.first];
        let mut add = |ear, hz| {
            plan.push(Task {
                ear,
                hz,
                retest: false,
            })
        };
        if self.version == 1 {
            for ear in ears {
                for hz in LEGACY_ORDER {
                    add(ear, hz);
                }
            }
        } else {
            let [first, other] = ears.map(|ear| self.order(ear));
            for (a, b) in first.into_iter().zip(other) {
                add(ears[0], a);
                add(ears[1], b);
            }
        }
        // Measure both ears at the union of triggered interoctaves.
        for (lo, hz, hi) in EXTRA {
            if (0..2).any(|e| self.extend(e, lo, hi)) {
                for ear in ears {
                    add(ear, hz);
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
        if self.version >= 4 {
            self.vary_lead(&mut plan);
        }
        plan
    }
    // Keep one track per ear in each pair. Only completed pairs may affect
    // the order, so a checkpoint partway through a pair always replays it.
    fn vary_lead(&self, plan: &mut [Task]) {
        let mut rotation = 0;
        for i in (2..plan.len()).step_by(2) {
            let (Some(a), Some(b)) = (self.level(plan[i - 2]), self.level(plan[i - 1])) else {
                break;
            };
            // Use the previous readings as a deterministic scheduling input.
            // They may be at different frequencies and have no diagnostic role here.
            rotation += i / 2 + a.abs_diff(b) as usize / 5;
            let lead = if i >= 4 && plan[i - 2].ear == plan[i - 4].ear {
                1 - plan[i - 2].ear
            } else if rotation % 4 >= 2 {
                1 - self.first
            } else {
                self.first
            };
            if plan[i].ear != lead {
                plan.swap(i, i + 1);
            }
        }
    }
    pub(super) fn catch_before(&self, plan: &[Task], done: usize) -> Option<usize> {
        if self.version == 1 {
            return (done % 4 == 2).then_some(3);
        }
        // One silent trial per complete group of four thresholds. Derive both
        // positions from earlier readings so pausing cannot redraw the catch.
        let base = done / 4 * 4;
        if done == 0 || base + 4 > plan.len() {
            return None;
        }
        let steps = |i: usize| self.level(plan[i]).map(|db| ((db - FLOOR) / 5) as usize);
        let group = base / 4;
        let slot = if base == 0 {
            1 + steps(0)? % 3
        } else {
            (steps(base - 1)? + group) % 4
        };
        (done - base == slot).then_some(2 + (steps(done - 1)? + group) % 2)
    }
    pub(super) fn level(&self, t: Task) -> Option<i32> {
        if t.retest {
            self.repeat[t.ear]
        } else {
            self.ears[t.ear].get(&t.hz).copied()
        }
    }
    fn done(&self) -> usize {
        self.ears.iter().map(|m| m.len()).sum::<usize>() + self.repeat.iter().flatten().count()
    }
    pub fn next(&self) -> Option<Task> {
        self.plan().get(self.done()).copied()
    }
    pub fn record(&mut self, t: Task, db: i32) {
        if t.retest {
            self.repeat[t.ear] = Some(db)
        } else {
            self.ears[t.ear].insert(t.hz, db);
        }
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
    Waiting,
    Replay,
    Answer(bool),
    Undo {
        remaining: usize,
        undone: bool,
    },
    Finish,
}
pub trait Console {
    fn show(&mut self, _update: Update) -> Result<()> {
        Ok(())
    }
    fn finish(&mut self) -> Result<()> {
        Ok(())
    }
    fn poll(&mut self) -> Result<Option<bool>>;
}
pub struct Test<'a> {
    pub player: &'a mut dyn Player,
    pub keys: &'a mut dyn Console,
    pub random: File,
}

impl Test<'_> {
    fn present(&mut self, task: Task, db: i32, silent: bool) -> Result<bool> {
        if !(FLOOR..=CEILING - 5).contains(&db) {
            return Err(Error::Limit);
        }
        let mut replay = false;
        loop {
            let mut byte = [0];
            self.random
                .read_exact(&mut byte)
                .map_err(|_| Error::Audio("random gap unavailable"))?;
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
        // Only this run's answers can be undone. A checkpoint stores completed
        // thresholds, so rebuilding a track needs only its original answers.
        let mut answers =
            Vec::with_capacity(MAX_TRACKS * (crate::bayes::MAX_PROBES + 1) + 2 * MAX_PRACTICE);
        let mut completed = Vec::with_capacity(MAX_TRACKS);
        let mut from = 0;
        loop {
            let plan = s.plan();
            let done = s.done();
            let Some(&t) = plan.get(done) else {
                return Ok(());
            };
            let result = self
                .track(s, &plan, done, &mut answers, from)
                .and_then(|reading| {
                    if done + 1 == plan.len() {
                        self.keys.finish()?;
                    }
                    Ok(reading)
                });
            match result {
                Ok((reading, catch)) => {
                    if let Some(heard) = catch {
                        s.catches += 1;
                        s.false_alarms += u32::from(heard);
                    }
                    if s.version >= 8 {
                        s.noise += reading.noise;
                    }
                    s.record(t, reading.db);
                    s.bounds.insert(t, reading.bounds);
                    save(s)?;
                    completed.push((t, from, catch, reading.noise));
                    from = answers.len();
                }
                Err(Error::Undo) => {
                    if answers.len() == from
                        && let Some((prev, offset, catch, noise)) = completed.pop()
                    {
                        from = offset;
                        if s.version >= 8 {
                            s.noise -= noise;
                        }
                        s.bounds.remove(&prev);
                        if prev.retest {
                            s.repeat[prev.ear] = None;
                        } else {
                            s.ears[prev.ear].remove(&prev.hz);
                        }
                        if let Some(heard) = catch {
                            s.catches -= 1;
                            s.false_alarms -= u32::from(heard);
                        }
                        save(s)?;
                    }
                    let undone = answers.pop().is_some();
                    self.keys.show(Update::Undo {
                        remaining: answers.len(),
                        undone,
                    })?;
                }
                Err(e) => return Err(e),
            }
        }
    }

    fn track(
        &mut self,
        s: &Session,
        plan: &[Task],
        done: usize,
        answers: &mut Vec<bool>,
        mut cursor: usize,
    ) -> Result<(crate::bayes::Reading, Option<bool>)> {
        let t = plan[done];
        let mut phase = None;
        let mut ask = |db, silent, practice| {
            // Replay the deterministic model silently up to the edited answer.
            if let Some(&heard) = answers.get(cursor) {
                cursor += 1;
                return Ok(heard);
            }
            if phase != Some(practice) {
                self.keys.show(Update::Track {
                    task: t,
                    done,
                    total: plan.len(),
                    practice,
                })?;
                phase = Some(practice);
            }
            let heard = self.present(t, db, silent)?;
            answers.push(heard);
            cursor += 1;
            Ok(heard)
        };
        let ear = &s.ears[t.ear];
        let mut start = ear
            .get(&1000)
            .map_or(START, |db| (db - 5).clamp(START, -65));
        if ear.is_empty() {
            let mut db = PRACTICE;
            while !ask(db, false, true)? {
                db += 5;
            }
            start = if db == PRACTICE { START } else { db - 10 };
        }
        let catch = s.catch_before(plan, done);
        let mut caught = None;
        let mut count = 0;
        let other = (s.version >= 8 && !t.retest).then_some(&s.ears[1 - t.ear]);
        let db = crate::bayes::measure(ear, t.hz, start, s.false_alarms > 0, other, |level| {
            count += 1;
            if catch == Some(count) {
                caught = Some(ask(level, true, false)?);
            }
            ask(level, false, false)
        })?;
        Ok((db, caught))
    }
}

// One 500 ms pulse per presentation. No allocation per frame. Native-endian f32.
pub fn synth(buf: &mut [u8], rate: u32, t: Trial) -> Result<()> {
    if !(FLOOR..=CEILING - 5).contains(&t.db) || t.task.hz * 2 >= rate {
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
