use crate::{Error, Result};
use percent_encoding::percent_decode_str;
use slew_preferences::repository::{MAX_URL_BYTES, https_url, remote_reference, valid_text};
use std::path::PathBuf;
use url::Url;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TransportPolicy {
    #[default]
    HttpsOnly,
    /// Only explicit local sources may grant access to file or loopback assets.
    LocalAndLoopback,
}

pub fn parse_reference(value: &str, policy: TransportPolicy) -> Result<Url> {
    if let Some(url) = remote_reference(value) {
        return Ok(url);
    }
    if policy == TransportPolicy::LocalAndLoopback && valid_text(value) {
        if let Some(url) = loopback(value) {
            return Ok(url);
        }
        if let Some(url) = local_file(value) {
            return Ok(url);
        }
    }
    Err(Error::InvalidUrl)
}

fn loopback(value: &str) -> Option<Url> {
    let authority = value.strip_prefix("http://")?.split(['/', '?']).next()?;
    // A URL parser would normalize 127.1, 0x7f000001 and decimal aliases.
    if authority != "127.0.0.1"
        && !authority
            .strip_prefix("127.0.0.1:")
            .is_some_and(|port| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let url = Url::parse(value).ok()?;
    (url.as_str().len() <= MAX_URL_BYTES).then_some(url)
}

fn local_file(value: &str) -> Option<Url> {
    let path = value.strip_prefix("file:///")?;
    if path.starts_with('/') || path.contains('?') || !safe_path(path) {
        return None;
    }
    let url = Url::parse(value).ok()?;
    (url.as_str().len() <= MAX_URL_BYTES && url.to_file_path().ok()?.is_absolute()).then_some(url)
}

pub(super) fn file_path(url: &Url) -> Result<PathBuf> {
    let path = url
        .to_file_path()
        .map_err(|_| Error::InvalidUrl)?
        .canonicalize()?;
    if !path.is_file() {
        return Err(Error::InvalidUrl);
    }
    Ok(path)
}

// Check original segments before URL normalization erases traversal evidence.
fn safe_path(value: &str) -> bool {
    let path = value.split('?').next().unwrap_or_default();
    path.split('/').all(|part| {
        let decoded = percent_decode_str(part).collect::<Vec<_>>();
        !matches!(&*decoded, b"." | b"..") && !decoded.iter().any(|b| matches!(b, b'/' | b'\\' | 0))
    })
}

pub(super) fn asset(base: &Url, value: &str) -> Result<Url> {
    if value.starts_with('/') || value.starts_with('?') {
        return Err(Error::InvalidUrl);
    }
    resolve(base, value)
}

pub(super) fn redirect(base: &Url, value: &str) -> Result<Url> {
    if base.scheme() == "file" {
        return Err(Error::InvalidUrl);
    }
    resolve(base, value)
}

fn resolve(base: &Url, value: &str) -> Result<Url> {
    if !valid_text(value) || value.starts_with("//") || !safe_path(value) {
        return Err(Error::InvalidUrl);
    }
    let joined;
    let target = if value
        .split(['/', '?'])
        .next()
        .is_some_and(|p| p.contains(':'))
    {
        value
    } else {
        joined = base.join(value).map_err(|_| Error::InvalidUrl)?;
        joined.as_str()
    };
    // Use the current source, never an ambient opt-in, at every hop. Once
    // upgraded to HTTPS a chain can no longer access either local transport.
    match base.scheme() {
        "file" => {
            let url = local_file(target).ok_or(Error::InvalidUrl)?;
            let dir = base.to_file_path().map_err(|_| Error::InvalidUrl)?;
            if !url
                .to_file_path()
                .map_err(|_| Error::InvalidUrl)?
                .starts_with(dir.parent().ok_or(Error::InvalidUrl)?)
            {
                return Err(Error::InvalidUrl);
            }
            Ok(url)
        }
        "http" => loopback(target)
            .or_else(|| https_url(target))
            .ok_or(Error::InvalidUrl),
        "https" => https_url(target).ok_or(Error::InvalidUrl),
        _ => Err(Error::InvalidUrl),
    }
}
