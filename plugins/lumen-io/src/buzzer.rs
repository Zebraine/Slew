use crate::{INVALID, model::*, reading, write};
use logisim_plugin_api::{Shape, Signal};
use zerocopy::{
    FromBytes, FromZeros, Immutable, IntoBytes,
    byteorder::little_endian::{U16, U32, U64},
};

const WAVES: [&str; 4] = ["SQUARE", "TRIANGLE", "SINE", "NOISE"];

#[derive(Clone, Copy, FromBytes, IntoBytes, Immutable)]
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

#[derive(FromBytes, IntoBytes, Immutable)]
#[repr(C)]
pub struct Buzzer {
    hz: U16,
    ms: U16,
    remaining: U32,
    played: U64,
    // The most recently started tone stays visible after completion or STOP.
    last: Tone,
    waiting: u8,
    queue: [Tone; 255],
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

    pub fn tick(&mut self, i: &[Signal]) -> bool {
        // Time passes for the previous interval. A new PLAY starts with its full duration.
        let register = write(i);
        // STOP cancels even a queued tone due to start on this exact edge.
        let mut changed = if matches!(register,Some((2,cmd)) if cmd&2!=0) {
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
                    self.start(tone);
                    changed = true;
                } else if self.waiting < 255 {
                    self.queue[self.waiting as usize] = tone;
                    self.waiting += 1;
                    changed = true;
                }
            }
            _ => {}
        }
        changed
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
