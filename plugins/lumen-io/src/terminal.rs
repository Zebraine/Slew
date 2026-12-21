//! 80x25 terminal with deferred wrap. CSI state is bounded independently of input length.
mod font;
use crate::INVALID;
use slew_plugin_api::raster;
use zerocopy::{
    FromBytes, FromZeros, Immutable, IntoBytes, KnownLayout, Unaligned,
    byteorder::little_endian::{U16, U64},
};

const COLS: usize = 80;
const ROWS: usize = 25;
const BOLD: u16 = 1 << 8;
const REVERSE: u16 = 1 << 9;
const DEFAULT: u16 = 7;

#[derive(Clone, Copy, FromBytes, IntoBytes, Immutable, Unaligned, PartialEq)]
#[repr(C)]
pub(super) struct Cell {
    ascii: u8,
    style: U16,
}

#[derive(FromBytes, IntoBytes, Immutable, Unaligned, KnownLayout)]
#[repr(C)]
pub(super) struct Terminal {
    revision: U64,
    tx_count: U64,
    col: u8,
    row: u8,
    visible: u8,
    wrap: u8,
    style: U16,
    parser: Parser,
    cells: [Cell; ROWS * COLS],
}

#[derive(FromBytes, IntoBytes, Immutable, Unaligned, Default)]
#[repr(C)]
struct Parser {
    phase: u8,
    private: u8,
    separators: u8,
    first: u8,
    number: u8,
    sgr: U16,
}

fn sgr(style: u16, code: u8) -> u16 {
    match code {
        0 => DEFAULT,
        1 => style | BOLD,
        22 => style & !BOLD,
        7 => style | REVERSE,
        27 => style & !REVERSE,
        30..=37 => (style & !15) | u16::from(code - 30),
        90..=97 => (style & !15) | u16::from(code - 90 + 8),
        39 => (style & !15) | DEFAULT,
        40..=47 => (style & !240) | (u16::from(code - 40) << 4),
        100..=107 => (style & !240) | (u16::from(code - 100 + 8) << 4),
        49 => style & !240,
        _ => style,
    }
}

impl Default for Terminal {
    fn default() -> Self {
        let mut s = Self::new_zeroed();
        s.visible = 1;
        s.style.set(DEFAULT);
        s.erase(0..ROWS * COLS);
        s
    }
}

impl Terminal {
    pub fn validate(&self) -> Result<(), String> {
        if self.col as usize >= COLS
            || self.row as usize >= ROWS
            || self.visible > 1
            || self.wrap > 1
            || self.parser.phase > 2
            || self.parser.private > 1
            || self.parser.sgr.get() > 1023
            || self.style.get() > 1023
            || self
                .cells
                .iter()
                .any(|c| !(32..=126).contains(&c.ascii) || c.style.get() > 1023)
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
                .ok_or("Terminal revision exhausted.")?,
        );
        Ok(())
    }
    pub fn reset(&mut self) -> Result<(), String> {
        *self = Self {
            revision: self.revision,
            ..Default::default()
        };
        self.dirty()
    }
    pub fn clear(&mut self) -> Result<(), String> {
        self.parser = Parser::default();
        self.col = 0;
        self.row = 0;
        self.wrap = 0;
        self.erase(0..ROWS * COLS);
        self.dirty()
    }
    fn index(&self) -> usize {
        self.row as usize * COLS + self.col as usize
    }
    fn cursor(&self) -> Option<usize> {
        (self.visible != 0).then(|| self.index())
    }
    fn erase(&mut self, range: std::ops::Range<usize>) {
        self.cells[range].fill(Cell {
            ascii: b' ',
            style: self.style,
        });
    }
    fn newline(&mut self) -> bool {
        self.col = 0;
        if self.row as usize + 1 < ROWS {
            self.row += 1;
            false
        } else {
            self.cells.copy_within(COLS.., 0);
            self.erase((ROWS - 1) * COLS..ROWS * COLS);
            true
        }
    }

    // Compute SGR into a candidate as parameters arrive. Only 'm' commits it.
    fn csi(&mut self, b: u8) -> bool {
        let p = &mut self.parser;
        match b {
            b'?' if p.number == 0 && p.separators == 0 => p.private = 1,
            b'0'..=b'9' => p.number = p.number.saturating_mul(10).saturating_add(b - b'0'),
            b';' => {
                p.sgr.set(sgr(p.sgr.get(), p.number));
                p.first = p.number;
                p.number = 0;
                p.separators = p.separators.saturating_add(1);
            }
            _ => {
                let p = std::mem::take(p);
                match (p.private, b, p.separators, p.number) {
                    (1, b'h' | b'l', 0, 25) => self.visible = u8::from(b == b'h'),
                    (0, b'm', _, n) => self.style.set(sgr(p.sgr.get(), n)),
                    (0, b'H', 0..=1, n) => {
                        let (row, col) = if p.separators == 0 {
                            (n, 1)
                        } else {
                            (p.first, n)
                        };
                        self.row = row.clamp(1, ROWS as u8) - 1;
                        self.col = col.clamp(1, COLS as u8) - 1;
                        self.wrap = 0;
                    }
                    (0, b'J', 0, 2) => {
                        self.erase(0..ROWS * COLS);
                        return true;
                    }
                    (0, b'K', 0, 0) => {
                        self.erase(self.index()..(self.row as usize + 1) * COLS);
                        return true;
                    }
                    _ => {}
                }
            }
        }
        false
    }

    fn feed(&mut self, b: u8) -> bool {
        if b == 0x1b {
            self.parser = Parser {
                phase: 1,
                ..Default::default()
            };
            return false;
        }
        match self.parser.phase {
            1 => {
                self.parser.phase = if b == b'[' { 2 } else { 0 };
                self.parser.sgr = self.style;
                return false;
            }
            2 => return self.csi(b),
            _ => {}
        }
        match b {
            b'\r' => self.col = 0,
            b'\n' => {
                self.wrap = 0;
                return self.newline();
            }
            8 => self.col = self.col.saturating_sub(1),
            b'\t' => self.col = ((self.col / 8 + 1) * 8).min(COLS as u8 - 1),
            b' '..=b'~' => {
                let scrolled = self.wrap != 0 && self.newline();
                let index = self.index();
                let cell = Cell {
                    ascii: b,
                    style: self.style,
                };
                let changed = self.cells[index] != cell;
                self.cells[index] = cell;
                self.wrap = u8::from(self.col as usize + 1 == COLS);
                if self.wrap == 0 {
                    self.col += 1;
                }
                return changed || scrolled;
            }
            _ => return false,
        }
        self.wrap = 0;
        false
    }

    pub fn write(&mut self, address: u32, data: u32) -> Result<bool, String> {
        let before = self.revision;
        match address {
            0 => {
                self.tx_count.set(self.tx_count.get().wrapping_add(1));
                let cursor = self.cursor();
                if self.feed(data as u8) || cursor != self.cursor() {
                    self.dirty()?;
                }
            }
            4 => {
                if data & 2 != 0 {
                    self.style.set(DEFAULT);
                }
                if data & 1 != 0 {
                    self.clear()?;
                }
            }
            _ => {}
        }
        Ok(self.revision != before)
    }

    pub fn image(&self, previous: Option<u64>) -> raster::Output {
        let revision = self.revision.get();
        if previous == Some(revision) {
            return raster::Output::Unchanged(revision);
        }
        const WIDTH: usize = COLS * 6;
        const HEIGHT: usize = ROWS * 10;
        let mut pixels = vec![0; WIDTH * HEIGHT * 4];
        for (index, cell) in self.cells.iter().enumerate() {
            let style = cell.style.get();
            let mut fg = (style & 15) as usize;
            let mut bg = ((style >> 4) & 15) as usize;
            if style & BOLD != 0 {
                fg |= 8;
            }
            if style & REVERSE != 0 {
                std::mem::swap(&mut fg, &mut bg);
            }
            let (ink, paper) = (PALETTE[fg], PALETTE[bg]);
            let glyph = &font::GLYPHS[usize::from(cell.ascii - 32)];
            let cursor = self.cursor() == Some(index);
            let start = (index / COLS * 10 * WIDTH + index % COLS * 6) * 4;
            for line in 0..10 {
                let bits = match line {
                    1..=7 => glyph[line - 1],
                    8 if cursor => 31,
                    _ => 0,
                };
                let dot = |mask: u8| if bits & mask != 0 { ink } else { paper };
                let row = [dot(16), dot(8), dot(4), dot(2), dot(1), paper];
                let offset = start + line * WIDTH * 4;
                pixels[offset..offset + 24].copy_from_slice(row.as_bytes());
            }
        }
        raster::Output::Image(raster::Image {
            revision,
            width: WIDTH as u32,
            height: HEIGHT as u32,
            bounds: [[50, 24], [530, 274]],
            pixels,
        })
    }
}

const PALETTE: [[u8; 4]; 16] = [
    [0, 0, 0, 255],
    [170, 0, 0, 255],
    [0, 170, 0, 255],
    [170, 170, 0, 255],
    [0, 0, 170, 255],
    [170, 0, 170, 255],
    [0, 170, 170, 255],
    [170, 170, 170, 255],
    [85, 85, 85, 255],
    [255, 85, 85, 255],
    [85, 255, 85, 255],
    [255, 255, 85, 255],
    [85, 85, 255, 255],
    [255, 85, 255, 255],
    [85, 255, 255, 255],
    [255, 255, 255, 255],
];
