// xterm cursor addressing and alternate screen, checked against terminfo.
// No line feeds in the live view. A replay produces no terminal output.
use crate::{Error, Result, dsp::class, tester::Update};
use std::{
    env,
    fmt::Write as _,
    io::{self, IsTerminal, Write},
};

pub struct Panel {
    alternate: bool,
    color: bool,
    size: (usize, usize),
    clear: bool,
    tone: usize,
    compact: String,
    reply: &'static str,
    buf: String,
}

impl Panel {
    pub fn new() -> Self {
        let alternate = io::stdout().is_terminal()
            && env::var("TERM").is_ok_and(|t| !t.is_empty() && t != "dumb");
        let mut buf = String::with_capacity(1024);
        if alternate {
            buf.push_str("\x1b[?1049h\x1b[?25l");
        }
        Self {
            alternate,
            color: env::var_os("NO_COLOR").is_none(),
            size: (0, 0),
            clear: true,
            tone: 0,
            compact: String::new(),
            reply: "-",
            buf,
        }
    }

    pub fn resize(&mut self, rows: usize, cols: usize) {
        let size = (rows, if cols == 0 { 80 } else { cols });
        self.clear |= self.size != size;
        self.size = size;
    }

    pub fn show(&mut self, event: Update) -> Result<()> {
        self.render(event);
        let mut out = io::stdout().lock();
        out.write_all(self.buf.as_bytes())
            .and_then(|_| out.flush())
            .map_err(|_| Error::Audio("terminal unavailable"))?;
        self.buf.clear();
        Ok(())
    }

    pub fn close(&self) {
        let mut out = io::stdout().lock();
        let _ = out.write_all(if self.alternate {
            b"\x1b[0m\x1b[?25h\x1b[?1049l"
        } else {
            b"\n"
        });
        let _ = out.flush();
    }

    fn render(&mut self, event: Update) {
        let (rows, cols) = self.size;
        let w = cols.saturating_sub(2).min(56);
        let full = self.alternate && rows >= 11 && w >= 30;
        let top = 1 + rows.saturating_sub(11) / 2;
        let left = 1 + cols.saturating_sub(w) / 2;
        let (accent, bold, dim, reset) = if self.color {
            ("\x1b[1;91m", "\x1b[1m", "\x1b[2m", "\x1b[0m")
        } else {
            ("", "", "", "")
        };
        let buf = &mut self.buf;
        if self.alternate && self.clear {
            buf.push_str("\x1b[H\x1b[2J");
            self.clear = false;
        }
        let mut at = |row: usize, x: usize, text: std::fmt::Arguments<'_>| {
            let _ = write!(buf, "\x1b[{};{}H{text}{reset}", top + row, left + x);
        };

        match event {
            Update::Track {
                task,
                done,
                total,
                practice,
            } => {
                let ear = ["LEFT EAR", "RIGHT EAR"][task.ear];
                let phase = if practice {
                    "PRACTICE"
                } else if task.retest {
                    "RETEST"
                } else {
                    "TEST"
                };
                let kind = class(task.hz);
                let min = ((total - done) * 8).div_ceil(60);
                let step = done + 1;
                if full {
                    at(
                        0,
                        0,
                        format_args!("{accent}▂▄▆█▆▄▂{reset}  {bold}adaptsound"),
                    );
                    at(0, w - 8, format_args!("{accent}{phase:>8}"));
                    at(1, 0, format_args!("{dim}{}", "─".repeat(w)));
                    at(3, 0, format_args!("{accent}{ear:<9}"));
                    at(3, w / 2 - 4, format_args!("{bold}{:>4} Hz", task.hz));
                    at(3, w - 9, format_args!("{kind:>9}"));
                    let len = w - 23;
                    let fill = (len * step).div_ceil(total);
                    at(
                        5,
                        0,
                        format_args!(
                            "{step:02} / {total:02}  {accent}{}{reset}{dim}{}",
                            "━".repeat(fill),
                            "─".repeat(len - fill)
                        ),
                    );
                    at(5, w - 11, format_args!("{dim}~{min} min left"));
                    let hint = match (practice, w >= 40) {
                        (true, true) => "Press Space when clear. N plays louder.",
                        (true, false) => "Space if clear. N for louder.",
                        (false, true) => "Count even faint tones. Wait to replay.",
                        (false, false) => "Count even faint tones.",
                    };
                    at(7, 0, format_args!("{hint:<w$}"));
                    if w >= 48 {
                        at(9, 0, format_args!("{accent}[Space]{reset} Heard"));
                        at(
                            9,
                            13 + (w - 43) / 3,
                            format_args!("{accent}[N]{reset} Not heard"),
                        );
                        at(
                            9,
                            w - 17 - (w - 43) / 3,
                            format_args!("{accent}[U]{reset} Undo"),
                        );
                        at(9, w - 9, format_args!("{accent}[P]{reset} Pause"));
                    } else {
                        at(9, 0, format_args!("{accent}Space{reset} Yes"));
                        at(9, 9 + (w - 26) / 3, format_args!("{accent}N{reset} No"));
                        at(
                            9,
                            w - 13 - (w - 26) / 3,
                            format_args!("{accent}U{reset} Undo"),
                        );
                        at(9, w - 7, format_args!("{accent}P{reset} Pause"));
                    }
                } else {
                    self.compact = if cols >= 94 {
                        format!(
                            "{:<9} {:>4}Hz {phase:<8} {kind:<9} {step:02}/{total:02} ~{min}m  Space Yes  N No  U Undo  P Pause",
                            ear, task.hz
                        )
                    } else {
                        format!(
                            "{} {:>4}Hz {} {step:02}/{total:02} ~{min}m {phase:<8} Space Yes  N No  U Undo  P Pause",
                            &ear[..1],
                            task.hz,
                            &kind[..1]
                        )
                    };
                }
            }
            Update::Undo { remaining, undone } => {
                self.tone = remaining;
                self.reply = if undone { "Undone" } else { "No undo" };
                if full {
                    at(10, w - 20, format_args!("{bold}{:>20}", self.reply));
                }
            }
            Update::Finish => {
                let hint = "Finishing in 2s";
                let controls = "[U] Undo    [P] Pause";
                if full {
                    at(7, 0, format_args!("{bold}{hint:<w$}"));
                    at(9, 0, format_args!("{accent}{controls:<w$}"));
                } else {
                    self.compact = format!("{controls}  {hint}");
                }
            }
            Update::Waiting => {
                if full {
                    let status = if w >= 37 {
                        "Waiting for quiet"
                    } else {
                        "Audio busy"
                    };
                    at(10, 0, format_args!("{accent}{status}"));
                }
            }
            Update::Listen | Update::Replay => {
                if matches!(event, Update::Listen) {
                    self.tone += 1;
                }
                if full {
                    at(
                        10,
                        0,
                        format_args!("{dim}Tone {:03}{:pad$}", self.tone, "", pad = w - 28),
                    );
                }
            }
            Update::Answer(heard) => {
                let reply = if heard { "Heard" } else { "Not heard" };
                self.reply = reply;
                if full {
                    at(
                        10,
                        w - 20,
                        format_args!("{dim}Last {:03}   {reset}{bold}{reply:<9}", self.tone),
                    );
                }
            }
        }
        if !full {
            let available = cols.saturating_sub(1);
            let line = if matches!(event, Update::Waiting) {
                "Waiting for quiet   P Pause".to_string()
            } else {
                format!("{:03} {:<9} {}", self.tone, self.reply, self.compact)
            };
            let _ = write!(buf, "\r{line:<available$.available$}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tester::Task;

    fn track(practice: bool) -> Update {
        Update::Track {
            task: Task {
                ear: 0,
                hz: 1000,
                retest: false,
            },
            done: 0,
            total: 18,
            practice,
        }
    }

    #[test]
    fn answer_and_counter_only_touch_the_status_row() {
        let mut p = Panel::new();
        p.alternate = true;
        p.color = false;
        for cols in [32, 42, 80, 120] {
            p.resize(11, cols);
            p.render(track(true));
            assert!(
                p.buf.contains("PRACTICE") && p.buf.contains("Space") && p.buf.contains("Undo")
            );
            assert!(!p.buf.contains('\n'));
            p.buf.clear();
            for answer in [true, false] {
                p.render(Update::Listen);
                assert!(p.buf.starts_with("\x1b[11;") && p.buf.contains("Tone "));
                assert!(!p.buf.contains('\n'));
                p.buf.clear();
                p.render(Update::Answer(answer));
                assert!(p.buf.starts_with("\x1b[11;"));
                assert_eq!(p.buf.matches('\x1b').count(), 1);
                assert!(!p.buf.contains('\n'));
                p.buf.clear();
            }
            let tone = p.tone;
            p.render(Update::Waiting);
            assert!(p.buf.contains("Waiting for quiet") || p.buf.contains("Audio busy"));
            p.buf.clear();
            p.render(Update::Replay);
            assert!(p.buf.contains(&format!("Tone {tone:03}")));
            p.buf.clear();
            p.render(Update::Finish);
            assert!(p.buf.contains("Finishing") && p.buf.contains("Undo"));
            p.buf.clear();
            p.render(Update::Undo {
                remaining: 1,
                undone: true,
            });
            assert!(p.buf.contains("Undone"));
            p.buf.clear();
            p.render(Update::Listen);
            assert!(p.buf.contains("Tone 002"));
            p.buf.clear();
            p.render(track(false));
            assert!(!p.buf.contains("\x1b[2J"));
            assert!(p.buf.contains("TEST"));
            p.buf.clear();
        }
    }

    #[test]
    fn fallback_overwrites_one_line_without_wrapping() {
        let mut p = Panel::new();
        p.buf.clear();
        p.alternate = false;
        for cols in [24, 40, 80] {
            p.resize(10, cols);
            for event in [
                track(true),
                Update::Listen,
                Update::Waiting,
                Update::Replay,
                Update::Answer(false),
                track(false),
                Update::Listen,
            ] {
                p.render(event);
                assert!(p.buf.starts_with('\r'));
                assert_eq!(p.buf.len(), cols);
                assert!(!p.buf.contains(['\n', '\x1b']));
                p.buf.clear();
            }
        }
    }
}
