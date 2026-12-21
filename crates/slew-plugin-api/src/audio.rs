//! Optional audio v1. Exports `slew_audio_version() -> u32`,
//! `slew_audio_config(length) -> u32` (JSON StableConfig, 0 accepts) and
//! `slew_audio_call(length) -> u64` (length << 32 | Wasm32 offset).
//! Output is pure in config, previous sequence and explicit state. Commands
//! start at 1, never wrap and may have gaps when guest history is bounded.
//! The host starts at zero on Reset, restore and config replacement.
//!
//! LSA1 frames are little endian, alignment 1. Requests append opaque state
//! to a 12-byte header. Responses have a 24-byte header followed by either
//! no data, 1–64 commands of 16 bytes each, or up to 2048 UTF-8 error bytes.
use crate::MAX_STATE;
use zerocopy::byteorder::little_endian::{U16, U32, U64};
use zerocopy::{FromBytes, Immutable, IntoBytes, KnownLayout, Unaligned};

#[cfg(test)]
mod tests;

pub const VERSION: u32 = 1;
pub const MAX_COMMANDS: usize = 64;
pub const MAX_RESPONSE: usize = 24 + MAX_COMMANDS * 16;
pub const MAX_ERROR_RESPONSE: usize = 24 + 2048;
const MAGIC: [u8; 4] = *b"LSA1";
const INVALID: &str = "Invalid plugin audio frame.";
type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Waveform {
    Square = 0,
    Triangle = 1,
    Sine = 2,
    Noise = 3,
}
impl TryFrom<u8> for Waveform {
    type Error = String;

    fn try_from(value: u8) -> Result<Self> {
        match value {
            0 => Ok(Self::Square),
            1 => Ok(Self::Triangle),
            2 => Ok(Self::Sine),
            3 => Ok(Self::Noise),
            _ => Err(INVALID.into()),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandKind {
    Stop,
    Play {
        freq_hz: u16,
        duration_ms: u16,
        waveform: Waveform,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Command {
    pub seq: u64,
    pub kind: CommandKind,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Output {
    None,
    Unchanged(u64),
    Events {
        latest_seq: u64,
        commands: Vec<Command>,
    },
}

#[derive(FromBytes, IntoBytes, KnownLayout, Immutable, Unaligned)]
#[repr(C)]
struct RequestHeader {
    magic: [u8; 4],
    previous_seq: U64,
}
#[derive(FromBytes, IntoBytes, KnownLayout, Immutable, Unaligned)]
#[repr(C)]
struct Header {
    magic: [u8; 4],
    kind: U32,
    latest_seq: U64,
    count: U32,
    reserved: U32,
}
#[derive(FromBytes, IntoBytes, KnownLayout, Immutable, Unaligned)]
#[repr(C)]
struct WireCommand {
    seq: U64,
    kind: u8,
    waveform: u8,
    freq_hz: U16,
    duration_ms: U16,
    reserved: [u8; 2],
}

pub fn request_len(state: &[u8]) -> Result<usize> {
    if state.len() > MAX_STATE {
        return Err(INVALID.into());
    }
    Ok(size_of::<RequestHeader>() + state.len())
}

/// Encode directly into the checked request range, including the opaque state.
pub fn write_request_into(out: &mut [u8], previous_seq: u64, state: &[u8]) -> Result<()> {
    if out.len() != request_len(state)? {
        return Err(INVALID.into());
    }
    let (header, payload) = out.split_at_mut(size_of::<RequestHeader>());
    header.copy_from_slice(
        RequestHeader {
            magic: MAGIC,
            previous_seq: previous_seq.into(),
        }
        .as_bytes(),
    );
    payload.copy_from_slice(state);
    Ok(())
}

pub fn write_request(out: &mut Vec<u8>, previous_seq: u64, state: &[u8]) -> Result<()> {
    out.resize(request_len(state)?, 0);
    write_request_into(out, previous_seq, state)
}
pub fn read_request(bytes: &[u8]) -> Result<(u64, &[u8])> {
    let (h, state) = RequestHeader::ref_from_prefix(bytes).map_err(|_| INVALID)?;
    if h.magic != MAGIC || state.len() > MAX_STATE {
        return Err(INVALID.into());
    }
    Ok((h.previous_seq.get(), state))
}

fn header(kind: u32, latest_seq: u64, count: u32) -> Header {
    Header {
        magic: MAGIC,
        kind: kind.into(),
        latest_seq: latest_seq.into(),
        count: count.into(),
        reserved: 0.into(),
    }
}

fn validate(commands: &[Command], previous: u64, latest: u64) -> Result<()> {
    if !(1..=MAX_COMMANDS).contains(&commands.len())
        || commands[0].seq <= previous
        || commands.last().unwrap().seq != latest
        || commands.windows(2).any(|w| w[0].seq >= w[1].seq)
    {
        return Err(INVALID.into());
    }
    for command in commands {
        if let CommandKind::Play {
            freq_hz,
            duration_ms,
            ..
        } = command.kind
            && ((freq_hz != 0 && !(20..=20_000).contains(&freq_hz))
                || !(1..=10_000).contains(&duration_ms))
        {
            return Err(INVALID.into());
        }
    }
    Ok(())
}

pub fn write_output(out: &mut Vec<u8>, value: &Output) -> Result<()> {
    let h = match value {
        Output::None => header(0, 0, 0),
        Output::Unchanged(seq) => header(1, *seq, 0),
        Output::Events {
            latest_seq,
            commands,
        } => {
            validate(commands, 0, *latest_seq)?;
            header(2, *latest_seq, commands.len() as u32)
        }
    };
    out.clear();
    out.extend_from_slice(h.as_bytes());
    if let Output::Events { commands, .. } = value {
        for command in commands {
            let (kind, waveform, freq_hz, duration_ms) = match command.kind {
                CommandKind::Stop => (0, 0, 0, 0),
                CommandKind::Play {
                    freq_hz,
                    duration_ms,
                    waveform,
                } => (1, waveform as u8, freq_hz, duration_ms),
            };
            out.extend_from_slice(
                WireCommand {
                    seq: command.seq.into(),
                    kind,
                    waveform,
                    freq_hz: freq_hz.into(),
                    duration_ms: duration_ms.into(),
                    reserved: [0; 2],
                }
                .as_bytes(),
            );
        }
    }
    Ok(())
}
pub fn write_error(out: &mut Vec<u8>, message: &str) {
    out.clear();
    out.extend_from_slice(header(3, 0, 0).as_bytes());
    out.extend_from_slice(&message.as_bytes()[..message.floor_char_boundary(2048)]);
}

pub fn read_output(bytes: &[u8], previous_seq: u64) -> Result<Output> {
    let (h, data) = Header::ref_from_prefix(bytes).map_err(|_| INVALID)?;
    let latest_seq = h.latest_seq.get();
    let count = h.count.get() as usize;
    if h.magic != MAGIC || h.reserved.get() != 0 || (h.kind.get() != 2 && count != 0) {
        return Err(INVALID.into());
    }
    match h.kind.get() {
        0 if latest_seq == 0 && data.is_empty() => Ok(Output::None),
        1 if latest_seq == previous_seq && data.is_empty() => Ok(Output::Unchanged(latest_seq)),
        2 if bytes.len() <= MAX_RESPONSE && (1..=MAX_COMMANDS).contains(&count) => {
            let records =
                <[WireCommand]>::ref_from_bytes_with_elems(data, count).map_err(|_| INVALID)?;
            let mut commands = Vec::with_capacity(count);
            for record in records {
                if record.reserved != [0; 2] {
                    return Err(INVALID.into());
                }
                let freq_hz = record.freq_hz.get();
                let duration_ms = record.duration_ms.get();
                let kind = match record.kind {
                    0 if freq_hz == 0 && duration_ms == 0 && record.waveform == 0 => {
                        CommandKind::Stop
                    }
                    1 => CommandKind::Play {
                        freq_hz,
                        duration_ms,
                        waveform: Waveform::try_from(record.waveform)?,
                    },
                    _ => return Err(INVALID.into()),
                };
                commands.push(Command {
                    seq: record.seq.get(),
                    kind,
                });
            }
            validate(&commands, previous_seq, latest_seq)?;
            Ok(Output::Events {
                latest_seq,
                commands,
            })
        }
        3 if latest_seq == 0 && bytes.len() <= MAX_ERROR_RESPONSE => {
            Err(std::str::from_utf8(data).map_err(|_| INVALID)?.to_owned())
        }
        _ => Err(INVALID.into()),
    }
}
