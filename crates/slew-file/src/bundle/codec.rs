//! The wire schema has fixed depth. Check the exact shape, field slots and
//! member budgets against borrowed slices before Serde allocates any vectors.
use super::*;
use crate::native::cbor::{self, Input};
use serde::{Deserializer, Serializer};

const HEADER: &[u8; 7] = b"LRSB\0\0\x01";

pub(super) fn encode(bundle: &Bundle) -> Result<Vec<u8>> {
    cbor::encode_bundle(HEADER, bundle)
}

pub(super) fn decode(bytes: &[u8]) -> Result<Bundle> {
    cbor::decode(preflight(bytes)?)
}

pub(super) fn preflight(bytes: &[u8]) -> Result<&[u8]> {
    if bytes.len() > MAX_BUNDLE_BYTES {
        return Err(Error("Portable bundle exceeds 64 MiB".into()));
    }
    let payload = bytes
        .strip_prefix(HEADER)
        .ok_or_else(|| Error("Invalid .lrsb header or unsupported version".into()))?;
    let mut input = Input { bytes: payload };
    fields(&mut input, 6, |input, key| match key {
        0 | 2 => string(input, 3, 512),
        1 => count(input, 0, u16::MAX.into()).map(drop),
        3 => string(input, 2, MAX_BYTES),
        4 => members(input, MAX_BUNDLED_WASM, MAX_WASM_BYTES),
        _ => members(input, MAX_BUNDLED_CIRCUIT_LIBRARIES, MAX_BYTES),
    })?;
    input.end()?;
    Ok(payload)
}

fn count(input: &mut Input<'_>, major: u8, limit: usize) -> Result<usize> {
    let (kind, len) = input.head()?;
    if kind != major || len > limit as u64 {
        return Err(Error(
            "Invalid bundle CBOR type or length limit exceeded".into(),
        ));
    }
    Ok(len as usize)
}

fn string(input: &mut Input<'_>, major: u8, limit: usize) -> Result<()> {
    let size = count(input, major, limit)?;
    input.slice(size as u64).map(drop)
}

fn fields(
    input: &mut Input<'_>,
    slots: usize,
    mut value: impl FnMut(&mut Input<'_>, usize) -> Result<()>,
) -> Result<()> {
    if count(input, 5, slots)? != slots {
        return Err(Error("Missing bundle fields".into()));
    }
    let mut used = 0u8;
    for _ in 0..slots {
        let key = count(input, 0, slots - 1)?;
        if used & (1 << key) != 0 {
            return Err(Error("Duplicate bundle field".into()));
        }
        used |= 1 << key;
        value(input, key)?;
    }
    Ok(())
}

fn members(input: &mut Input<'_>, limit: usize, bytes: usize) -> Result<()> {
    for _ in 0..count(input, 4, limit)? {
        fields(input, 5, |input, key| {
            if key == 4 {
                string(input, 2, bytes)
            } else {
                string(input, 3, 512)
            }
        })?;
    }
    Ok(())
}

// Encode opaque files as definite-length CBOR byte strings, never integer arrays.
pub(super) fn serialize<S: Serializer>(bytes: &[u8], s: S) -> std::result::Result<S::Ok, S::Error> {
    s.serialize_bytes(bytes)
}

pub(super) fn deserialize<'de, D: Deserializer<'de>>(
    d: D,
) -> std::result::Result<Vec<u8>, D::Error> {
    <&[u8]>::deserialize(d).map(<[u8]>::to_vec)
}
