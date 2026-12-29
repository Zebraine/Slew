//! Digests and continuation tokens for bounded inputs held in memory.

pub(crate) fn cursor(fingerprint: &str, offset: usize) -> String {
    let check = sha256(format!("{fingerprint}:{offset}").as_bytes());
    format!("{offset:x}.{check}")
}

pub(crate) fn cursor_offset(fingerprint: &str, token: &str) -> Option<usize> {
    token
        .split_once('.')
        .filter(|(offset, check)| offset.len() <= 16 && check.len() == 64)
        .and_then(|(offset, _)| usize::from_str_radix(offset, 16).ok())
        .filter(|&i| i > 0 && cursor(fingerprint, i) == token)
}

pub(crate) use slew_file::libraries::sha256;
