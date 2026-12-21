use crate::{INVALID, known};
use slew_plugin_api::{Properties, Signal, raster};
use zerocopy::{
    FromBytes, FromZeros, Immutable, IntoBytes, KnownLayout, Unaligned,
    byteorder::little_endian::{U16, U32, U64},
};

const WIDTH: usize = 160;
const HEIGHT: usize = 120;
const SIZE: usize = WIDTH * HEIGHT;
// Event transports the entire state as decimal JSON bytes in both directions.
// This cap keeps a white screen plus a full table inside one 10M fuel call.
const SPARSE: usize = 128;

#[derive(Clone, Copy, FromBytes, IntoBytes, Immutable, Unaligned)]
#[repr(C)]
pub(super) struct Entry {
    index: U16,
    word: U32,
}

#[derive(FromBytes, IntoBytes, Immutable, Unaligned, KnownLayout)]
#[repr(C)]
pub(super) struct Pixel {
    revision: U64,
    enabled: u8,
    color: u8,
    xy: U32,
    wh: U32,
    presents: U16,
    pixels: [u8; SIZE],
    used: U16,
    extra: [Entry; SPARSE],
}

impl Default for Pixel {
    fn default() -> Self {
        Self {
            enabled: 1,
            ..Self::new_zeroed()
        }
    }
}

impl Pixel {
    pub fn validate(&self) -> Result<(), String> {
        let used = self.used.get() as usize;
        if self.enabled > 1
            || used > SPARSE
            || self.extra[..used]
                .first()
                .is_some_and(|e| (e.index.get() as usize) < SIZE / 4)
            || !self.extra[..used].is_sorted_by(|a, b| a.index.get() < b.index.get())
        {
            return Err(INVALID.into());
        }
        Ok(())
    }

    fn dirty(&mut self) -> Result<(), String> {
        self.revision.set(
            self.revision
                .get()
                .checked_add(1)
                .ok_or("Pixel revision exhausted.")?,
        );
        Ok(())
    }

    pub fn reset(&mut self) -> Result<(), String> {
        self.enabled = 1;
        self.color = 0;
        self.xy.set(0);
        self.wh.set(0);
        self.presents.set(0);
        self.pixels.fill(0);
        self.dirty()
    }

    fn lookup(&self, index: u16) -> Result<usize, usize> {
        self.extra[..self.used.get() as usize].binary_search_by_key(&index, |e| e.index.get())
    }

    fn word(&self, index: u16) -> u32 {
        let offset = index as usize * 4;
        if offset < SIZE {
            u32::from_le_bytes(self.pixels[offset..offset + 4].try_into().unwrap())
        } else {
            self.lookup(index).map_or(0, |i| self.extra[i].word.get())
        }
    }

    // Keep only non-zero off-screen words. Once full, retain existing entries until freed.
    fn store_extra(&mut self, index: u16, word: u32) -> bool {
        let used = self.used.get() as usize;
        match self.lookup(index) {
            Ok(i) if word == 0 => {
                self.extra.copy_within(i + 1..used, i);
                self.extra[used - 1] = Entry::new_zeroed();
                self.used.set((used - 1) as u16);
            }
            Ok(i) => self.extra[i].word.set(word),
            Err(i) if used < SPARSE && word != 0 => {
                self.extra.copy_within(i..used, i + 1);
                self.extra[i] = Entry {
                    index: index.into(),
                    word: word.into(),
                };
                self.used.set((used + 1) as u16);
            }
            _ => return false,
        }
        true
    }

    pub fn read(&self, i: &[Signal]) -> u32 {
        if known(i[4]) != Some(0) {
            return 0;
        }
        let Some(addr) = known(i[6]) else { return 0 };
        if known(i[2]) == Some(1) {
            match (addr >> 2) & 63 {
                0 => WIDTH as u32,
                1 => HEIGHT as u32,
                6 => (u32::from(self.presents.get()) << 16) | 1,
                _ => 0,
            }
        } else if known(i[3]) == Some(1) {
            self.word((addr >> 2) as u16)
        } else {
            0
        }
    }

    fn control(&mut self, cmd: u32) -> bool {
        let enabled = ((cmd >> 3) & 1) as u8;
        let mut changed = self.enabled != enabled;
        self.enabled = enabled;
        if cmd & 2 != 0 {
            self.pixels.fill(self.color);
            changed = true;
        }
        if cmd & 4 != 0 {
            let pair = |v: U32| ((v.get() & 0xffff) as usize, (v.get() >> 16) as usize);
            let (x, y) = pair(self.xy);
            let (w, h) = pair(self.wh);
            let end = (x + w).min(WIDTH);
            if x < end {
                for row in y..(y + h).min(HEIGHT) {
                    self.pixels[row * WIDTH + x..row * WIDTH + end].fill(self.color);
                    changed = true;
                }
            }
        }
        if cmd & 1 != 0 {
            self.presents.set(self.presents.get().wrapping_add(1));
            changed = true;
        }
        changed
    }

    pub fn write(&mut self, i: &[Signal]) -> Result<bool, String> {
        let (Some(addr), Some(data)) = (known(i[6]), known(i[7])) else {
            return Ok(false);
        };
        if known(i[2]) == Some(1) {
            match (addr >> 2) & 63 {
                2 => {
                    if self.control(data) {
                        self.dirty()?;
                        return Ok(true);
                    }
                }
                3 => self.color = data as u8,
                4 => self.xy.set(data),
                5 => self.wh.set(data),
                _ => {}
            }
        } else if known(i[3]) == Some(1)
            && let Some(lanes) = known(i[5])
        {
            let index = (addr >> 2) as u16;
            let old = self.word(index);
            let mut word = old;
            for lane in 0..4 {
                if lanes & (1 << lane) != 0 {
                    let mask = 0xff << (lane * 8);
                    word = (word & !mask) | (data & mask);
                }
            }
            if lanes != 0 {
                let offset = index as usize * 4;
                if offset >= SIZE {
                    return Ok(word != old && self.store_extra(index, word));
                }
                self.pixels[offset..offset + 4].copy_from_slice(&word.to_le_bytes());
                self.dirty()?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn image(&self, p: &Properties, previous: Option<u64>) -> raster::Output {
        let revision = self.revision.get();
        if previous == Some(revision) {
            return raster::Output::Unchanged(revision);
        }
        let pixels = self
            .pixels
            .iter()
            .flat_map(|&c| {
                let c = if self.enabled == 1 { c as u32 } else { 0 };
                [
                    ((c >> 5) * 255 / 7) as u8,
                    (((c >> 2) & 7) * 255 / 7) as u8,
                    ((c & 3) * 85) as u8,
                    255,
                ]
            })
            .collect();
        raster::Output::Image(raster::Image {
            revision,
            width: WIDTH as u32,
            height: HEIGHT as u32,
            bounds: if p["scale"] == "2x" {
                [[60, 24], [380, 264]]
            } else {
                [[140, 84], [300, 204]]
            },
            pixels,
        })
    }
}
