//! Standalone memory images specified from runtime import/export observations.
use slew_core::MemoryContents;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HexError {
    TooLarge,
    Dimensions,
    Header,
    Word { line: usize },
    Count { line: usize },
    Capacity { line: usize },
}

/// Write a standalone image without expanding sparse memories into individual words.
pub fn serialize_hex(contents: &MemoryContents) -> Result<String, HexError> {
    use std::fmt::Write;
    let mut text = String::from("v2.0 raw\n");
    let (mut start, mut word) = (0, 0);
    for (end, next) in contents.boundaries() {
        let count = end - start;
        if count > 0 {
            if count > 1 {
                write!(text, "{count}*").unwrap();
            }
            writeln!(text, "{word:x}").unwrap();
            if text.len() > crate::MAX_BYTES {
                return Err(HexError::TooLarge);
            }
        }
        (start, word) = (end, next);
    }
    Ok(text)
}

/// Read a `v2.0 raw` image. Missing addresses are zero; high data bits are truncated.
/// Parsing is independent of the destination, so failure cannot partially replace it.
pub fn parse_hex(text: &str, address_bits: u8, data_bits: u8) -> Result<MemoryContents, HexError> {
    if text.len() > crate::MAX_BYTES {
        return Err(HexError::TooLarge);
    }
    if !(2..=24).contains(&address_bits) || !(1..=32).contains(&data_bits) {
        return Err(HexError::Dimensions);
    }
    let mask = u32::MAX >> (32 - data_bits);
    let mut contents = MemoryContents::default();
    visit_hex(text, 1u32 << address_bits, |start, end, value, _| {
        contents.fill(start, end, value as u32 & mask);
        Ok(())
    })?;
    Ok(contents)
}

/// Visit explicit half-open runs, including zero words, without expanding the image.
/// A caller applying runs must discard its candidate on error.
pub fn visit_hex(
    text: &str,
    capacity: u32,
    mut visit: impl FnMut(u32, u32, i64, usize) -> Result<(), HexError>,
) -> Result<u32, HexError> {
    if text.len() > crate::MAX_BYTES {
        return Err(HexError::TooLarge);
    }
    let mut lines = text.lines();
    if lines.next() != Some("v2.0 raw") {
        return Err(HexError::Header);
    }
    let mut address = 0u32;
    for (index, line) in lines.enumerate() {
        let number = index + 2;
        let line = line.split('#').next().unwrap_or_default();
        for token in line.split_ascii_whitespace() {
            let (count, word) = if let Some((count, word)) = token.split_once('*') {
                if count.is_empty() || !count.bytes().all(|c| c.is_ascii_digit()) {
                    return Err(HexError::Count { line: number });
                }
                let count = count
                    .parse::<u32>()
                    .map_err(|_| HexError::Capacity { line: number })?;
                (count, word)
            } else {
                (1, token)
            };
            let digits = word.strip_prefix(['+', '-']).unwrap_or(word);
            if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err(HexError::Word { line: number });
            }
            let value =
                i64::from_str_radix(word, 16).map_err(|_| HexError::Word { line: number })?;
            let end = address
                .checked_add(count)
                .filter(|end| *end <= capacity)
                .ok_or(HexError::Capacity { line: number })?;
            visit(address, end, value, number)?;
            address = end;
        }
    }
    Ok(address)
}

#[cfg(test)]
mod tests;
