use crate::{INVALID, model::*, reading, write};
use slew_plugin_api::{
    Shape, Signal,
    audio::{Command, CommandKind, Output, Waveform},
};
use zerocopy::{
    FromBytes, FromZeros, Immutable, IntoBytes, KnownLayout, Unaligned,
    byteorder::little_endian::{U16, U32, U64},
};

const WAVES: [&str; 4] = ["SQUARE", "TRIANGLE", "SINE", "NOISE"];

#[derive(Clone, Copy, FromBytes, IntoBytes, Immutable, Unaligned)]
#[repr(C)]
struct Tone {
    hz: U16,
    ms: U16,
    wave: u8,
}

impl Tone {
    fn valid(self) -> bool {
        (self.hz.get() == 0 || (20..=20000).contains(&self.hz.get()))
            && (1..=10000).contains(&self.ms.get())
            && self.wave < 4
    }
}

const HISTORY: usize = 32;

#[derive(Clone, Copy, FromBytes, IntoBytes, Immutable, Unaligned)]
#[repr(C)]
pub(super) struct Record {
    seq: U64,
    kind: u8,
    tone: Tone,
}

impl Record {
    fn command(&self) -> Result<Command, String> {
        let kind = match self.kind {
            0 if self.tone.as_bytes() == [0; 5] => CommandKind::Stop,
            1 if self.tone.valid() => CommandKind::Play {
                freq_hz: self.tone.hz.get(),
                duration_ms: self.tone.ms.get(),
                waveform: Waveform::try_from(self.tone.wave)?,
            },
            _ => return Err(INVALID.into()),
        };
        Ok(Command {
            seq: self.seq.get(),
            kind,
        })
    }
}

#[derive(FromBytes, IntoBytes, Immutable, Unaligned, KnownLayout)]
#[repr(C)]
pub(super) struct Buzzer {
    hz: U16,
    ms: U16,
    remaining: U32,
    played: U64,
    // The most recently started tone stays visible after completion or STOP.
    last: Tone,
    waiting: u8,
    queue: [Tone; 255],
    event_seq: U64,
    history: [Record; HISTORY],
}
impl Default for Buzzer {
    fn default() -> Self {
        Self {
            ms: 1.into(),
            ..Self::new_zeroed()
        }
    }
}
impl Buzzer {
    pub fn reset(&mut self) {
        // Pin reset clears MMIO state but stays in the same host sequence space.
        *self = Self {
            event_seq: self.event_seq,
            history: self.history,
            ..Self::default()
        };
    }

    fn record(&mut self, tone: Option<Tone>) -> Result<(), String> {
        let seq = self
            .event_seq
            .get()
            .checked_add(1)
            .ok_or("Audio sequence exhausted.")?;
        self.event_seq.set(seq);
        self.history[seq as usize % HISTORY] = Record {
            seq: seq.into(),
            kind: u8::from(tone.is_some()),
            tone: tone.unwrap_or_else(Tone::new_zeroed),
        };
        Ok(())
    }

    pub fn audio(&self, previous: u64) -> Result<Output, String> {
        let latest_seq = self.event_seq.get();
        if latest_seq == 0 {
            return Ok(Output::None);
        }
        if previous == latest_seq {
            return Ok(Output::Unchanged(previous));
        }
        if previous > latest_seq {
            return Err(INVALID.into());
        }
        let start = previous.max(latest_seq.saturating_sub(HISTORY as u64)) + 1;
        let commands = (start..=latest_seq)
            .map(|seq| {
                let record = &self.history[seq as usize % HISTORY];
                if record.seq.get() != seq {
                    return Err(INVALID.into());
                }
                record.command()
            })
            .collect::<Result<_, String>>()?;
        Ok(Output::Events {
            latest_seq,
            commands,
        })
    }

    pub fn validate(&self) -> Result<(), String> {
        let programmed = Tone {
            hz: self.hz,
            ms: self.ms,
            wave: 0,
        };
        if !programmed.valid()
            || (self.played.get() == 0 && self.remaining.get() != 0)
            || (self.waiting > 0 && self.remaining.get() == 0)
            || (self.played.get() > 0 && !self.last.valid())
            || self.remaining.get() > u32::from(self.last.ms.get()) * 1000
            || !self.queue[..self.waiting as usize]
                .iter()
                .all(|tone| tone.valid())
        {
            return Err(INVALID.into());
        }
        Ok(())
    }
    fn start(&mut self, tone: Tone) {
        self.last = tone;
        self.played.set(self.played.get().saturating_add(1));
        self.remaining.set(u32::from(tone.ms.get()) * 1000);
    }

    fn advance(&mut self) -> bool {
        if self.remaining.get() == 0 {
            return false;
        }
        self.remaining.set(self.remaining.get() - 1);
        if self.remaining.get() != 0 {
            return false;
        }
        if self.waiting > 0 {
            self.start(self.queue[0]);
            self.queue.copy_within(1..self.waiting as usize, 0);
            self.waiting -= 1;
            self.queue[self.waiting as usize] = Tone::new_zeroed();
        }
        true
    }

    pub fn tick(&mut self, i: &[Signal]) -> Result<bool, String> {
        // Time passes for the previous interval. A new PLAY starts with its full duration.
        let register = write(i);
        // STOP cancels even a queued tone due to start on this exact edge.
        let mut changed = if matches!(register,Some((2,cmd)) if cmd&2!=0) {
            self.record(None)?;
            self.remaining.set(0);
            self.waiting = 0;
            self.queue.fill(Tone::new_zeroed());
            true
        } else {
            self.advance()
        };
        match register {
            Some((0, hz)) => self.hz.set(if hz == 0 {
                0
            } else {
                hz.clamp(20, 20_000) as u16
            }),
            Some((1, ms)) => self.ms.set(ms.clamp(1, 10_000) as u16),
            Some((2, cmd)) if cmd & 1 != 0 => {
                let tone = Tone {
                    hz: self.hz,
                    ms: self.ms,
                    wave: ((cmd >> 2) & 3) as u8,
                };
                if self.remaining.get() == 0 {
                    self.record(Some(tone))?;
                    self.start(tone);
                    changed = true;
                } else if self.waiting < 255 {
                    self.record(Some(tone))?;
                    self.queue[self.waiting as usize] = tone;
                    self.waiting += 1;
                    changed = true;
                }
            }
            _ => {}
        }
        Ok(changed)
    }

    pub fn outputs(&self, i: &[Signal], no_graphics: bool) -> (u32, Vec<Shape>) {
        let playing = self.remaining.get() != 0;
        let value = if reading(i, 3) {
            (u32::from(self.waiting) << 8) | u32::from(playing)
        } else {
            0
        };
        if no_graphics {
            return (value, vec![]);
        }
        let mut g = vec![
            text(
                50,
                30,
                11,
                MINT,
                if playing {
                    WAVES[self.last.wave as usize]
                } else {
                    "IDLE"
                },
            ),
            text(50, 89, 10, MUTED, "Queue"),
            text(98, 89, 10, WHITE, format!("{}/255", self.waiting)),
            text(50, 110, 10, MUTED, "Played"),
            text(50, 125, 10, WHITE, self.played.get().to_string()),
        ];
        if self.played.get() != 0 {
            if !playing {
                g.push(text(50, 49, 10, MUTED, "Last"));
                g.push(text(89, 49, 10, WHITE, WAVES[self.last.wave as usize]));
            }
            g.push(text(
                50,
                if playing { 50 } else { 65 },
                11,
                WHITE,
                format!("{} Hz · {} ms", self.last.hz.get(), self.last.ms.get()),
            ));
        }
        (value, g)
    }
}
