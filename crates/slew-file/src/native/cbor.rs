//! LRS\0, a big-endian u16 version, then a definite-length packed CBOR map.
//! Preflight does not allocate a DTO or trust a declared container length.
mod de;
mod ser;
#[cfg(test)]
mod tests;

use super::{Error, MAGIC, MAX_BYTES, Native, Project, Result, VERSION_V1, VERSION_V3, limits};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

// Keep the success path of the Serde callbacks small.
type CodecError = Box<Error>;
type CodecResult<T> = std::result::Result<T, CodecError>;

#[cold]
fn invalid(reason: &str) -> CodecError {
    Box::new(Error(reason.into()))
}

const HEADER_LEN: usize = 6;

pub fn parse_native(bytes: &[u8]) -> Result<Project> {
    document(bytes)?.decode()
}

pub(super) fn document(bytes: &[u8]) -> Result<Native> {
    if bytes.len() > MAX_BYTES {
        return Err(Error("Native project exceeds 8 MiB".into()));
    }
    if !bytes.starts_with(MAGIC) {
        if bytes.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'{') {
            return Err(Error("Legacy JSON native project. Use slew-cli convert --migrate-legacy OLD.lrs --output NEW.lrs.".into()));
        }
        return Err(Error("Invalid .lrs magic".into()));
    }
    let version = bytes
        .get(4..HEADER_LEN)
        .ok_or_else(|| Error("Truncated .lrs header".into()))?;
    let version = u16::from_be_bytes([version[0], version[1]]);
    if !matches!(version, VERSION_V1..=VERSION_V3) {
        return Err(Error(format!(
            "Unsupported native project version {version}"
        )));
    }
    let payload = &bytes[HEADER_LEN..];
    check(payload)?;
    let dto: Native = decode(payload).map_err(|e| Error(format!("Invalid .lrs CBOR: {e}")))?;
    dto.check_schema(version)?;
    Ok(dto)
}

pub fn serialize_native(project: &Project) -> Result<Vec<u8>> {
    serialize_native_with(project, &mut Default::default())
}

/// Single-pass native save with a cause-neutral failure location.
pub fn serialize_native_with(
    project: &Project,
    context: &mut slew_core::ValidationContext,
) -> Result<Vec<u8>> {
    let dto = Native::encode_with(project, context)?;
    context.at(None, None, "native");
    let mut output = limits::Output::native(Vec::from(*MAGIC));
    output.bytes.extend_from_slice(&dto.version.to_be_bytes());
    encode(&mut output, &dto).map_err(|e| {
        if let Some(actual) = output.overflow {
            context.limit("native.bytes", actual, MAX_BYTES);
        }
        Error(format!("Cannot encode .lrs: {e}"))
    })?;
    check_with(&output.bytes[HEADER_LEN..], context)?;
    Ok(output.bytes)
}

pub(super) fn encode(output: &mut limits::Output, value: &impl Serialize) -> Result<()> {
    value.serialize(ser::Encoder(output)).map_err(|e| *e)
}

pub(crate) fn encode_bundle(header: &[u8], value: &impl Serialize) -> Result<Vec<u8>> {
    let mut output = limits::Output {
        bytes: header.to_vec(),
        bundle: true,
        overflow: None,
    };
    encode(&mut output, value)?;
    Ok(output.bytes)
}

// Only for preflighted payloads and the study's own in-memory buffers.
pub(crate) fn decode<'de, T: Deserialize<'de>>(payload: &'de [u8]) -> Result<T> {
    let mut input = Input { bytes: payload };
    let value = T::deserialize(&mut input).map_err(|e| *e)?;
    input.end()?;
    Ok(value)
}

fn check(payload: &[u8]) -> Result<()> {
    check_with(payload, &mut Default::default())
}
fn check_with(payload: &[u8], context: &mut slew_core::ValidationContext) -> Result<()> {
    if !payload.first().is_some_and(|b| b >> 5 == 5) {
        return Err(Error("Expected a native CBOR map".into()));
    }
    let mut scan = Scan {
        input: Input { bytes: payload },
        nodes: limits::MAX_NODES,
        context,
    };
    scan.value(0)?;
    scan.input.end()
}

// Share the definite-length head and string readers between both passes.
pub(crate) struct Input<'a> {
    pub(crate) bytes: &'a [u8],
}
impl<'a> Input<'a> {
    pub(crate) fn end(self) -> Result<()> {
        if !self.bytes.is_empty() {
            return Err(Error("Trailing data in CBOR payload".into()));
        }
        Ok(())
    }
    fn take<const N: usize>(&mut self) -> Result<[u8; N]> {
        let (bytes, tail) = self
            .bytes
            .split_first_chunk()
            .ok_or_else(|| Error("Truncated CBOR item".into()))?;
        self.bytes = tail;
        Ok(*bytes)
    }

    #[inline]
    pub(crate) fn head(&mut self) -> Result<(u8, u64)> {
        let [first] = self.take()?;
        if first >> 5 == 7 && !matches!(first, 0xf4..=0xf6) {
            return Err(Error("Unsupported CBOR simple value".into()));
        }
        let arg = match first & 31 {
            n @ 0..=23 => u64::from(n),
            24 => u8::from_be_bytes(self.take()?).into(),
            25 => u16::from_be_bytes(self.take()?).into(),
            26 => u32::from_be_bytes(self.take()?).into(),
            27 => u64::from_be_bytes(self.take()?),
            _ => return Err(Error("Invalid or indefinite CBOR length".into())),
        };
        Ok((first >> 5, arg))
    }
    fn string(&mut self, n: u64) -> Result<&'a [u8]> {
        if n > limits::MAX_STRING as u64 {
            return Err(Error("CBOR string length limit exceeded".into()));
        }
        self.slice(n)
    }
    pub(crate) fn slice(&mut self, n: u64) -> Result<&'a [u8]> {
        let n = usize::try_from(n).map_err(|_| Error("CBOR length overflow".into()))?;
        let (bytes, tail) = self
            .bytes
            .split_at_checked(n)
            .ok_or_else(|| Error("Truncated CBOR item".into()))?;
        self.bytes = tail;
        Ok(bytes)
    }
}

struct Scan<'a> {
    input: Input<'a>,
    nodes: usize,
    context: &'a mut slew_core::ValidationContext,
}

impl Scan<'_> {
    fn value(&mut self, depth: usize) -> Result<()> {
        if depth >= 128 || self.nodes == 0 {
            if depth >= 128 {
                self.context.limit("native.depth", depth + 1, 128);
            } else {
                self.context
                    .limit("native.nodes", limits::MAX_NODES + 1, limits::MAX_NODES);
            }
            return Err(Error("CBOR depth or node limit exceeded".into()));
        }
        self.nodes -= 1;
        let (major, n) = self.input.head()?;
        match major {
            0 | 1 => (),
            3 => {
                if n > limits::MAX_STRING as u64 {
                    self.context
                        .limit("native.string", n as usize, limits::MAX_STRING);
                }
                self.input.string(n)?;
            }
            4 | 5 if n > limits::MAX_ENTRIES as u64 || n > self.nodes as u64 => {
                if n > limits::MAX_ENTRIES as u64 {
                    self.context
                        .limit("native.entries", n as usize, limits::MAX_ENTRIES);
                } else {
                    self.context.limit(
                        "native.nodes",
                        limits::MAX_NODES - self.nodes + n as usize,
                        limits::MAX_NODES,
                    );
                }
                return Err(Error("CBOR container length or node limit exceeded".into()));
            }
            4 => {
                for _ in 0..n {
                    self.value(depth + 1)?;
                }
            }
            5 => {
                // Schema slots are small integers. Plugin dictionaries and Pin maps
                // use text keys borrowed directly from the file.
                let mut slots = 0u64;
                let mut names = HashSet::new();
                for _ in 0..n {
                    let (kind, key) = self.input.head()?;
                    let unique = match kind {
                        0 if key < 64 => {
                            let mask = 1u64 << key;
                            let new = slots & mask == 0;
                            slots |= mask;
                            new
                        }
                        3 => names.insert(self.input.string(key)?),
                        _ => return Err(Error("Unknown CBOR field number or key type".into())),
                    };
                    if !unique {
                        return Err(Error("Duplicate CBOR map key".into()));
                    }
                    self.value(depth + 1)?;
                }
            }
            7 if matches!(n, 20..=22) => (),
            _ => return Err(Error("Unsupported CBOR type in native document".into())),
        }
        Ok(())
    }
}
