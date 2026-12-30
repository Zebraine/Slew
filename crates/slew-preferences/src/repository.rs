//! Pure repository reference validation shared by settings and explicit downloads.
use std::net::IpAddr;
use url::{Host, Url};

pub const MAX_URL_BYTES: usize = 2048;

pub fn segment(value: &str, max: usize) -> bool {
    (1..=max).contains(&value.len())
        && !matches!(value, "." | "..")
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// Check before URL parsing, which can silently strip controls and empty credentials.
pub fn valid_text(value: &str) -> bool {
    (1..=MAX_URL_BYTES).contains(&value.len())
        && value.trim() == value
        && !value.contains(['#', '\\'])
        && !value.chars().any(char::is_control)
}

/// Apply this to both literal IPs and the addresses actually used by the connector.
pub fn remote_ip(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v) => {
            !(v.is_private()
                || v.is_loopback()
                || v.is_link_local()
                || v.is_multicast()
                || v.is_broadcast()
                || v.octets()[0] == 0
                || matches!(v.octets(), [100, 64..=127, ..]))
        }
        IpAddr::V6(v) => {
            !(v.is_loopback()
                || v.is_unspecified()
                || v.is_multicast()
                || v.is_unique_local()
                || v.is_unicast_link_local())
        }
    }
}

pub fn https_url(value: &str) -> Option<Url> {
    let (scheme, rest) = value.split_once("://")?;
    let authority = rest.split(['/', '?']).next()?;
    if !valid_text(value)
        || !scheme.eq_ignore_ascii_case("https")
        || authority.is_empty()
        || authority.contains('@')
    {
        return None;
    }
    let url = Url::parse(value).ok()?;
    let allowed = match url.host()? {
        Host::Domain(host) => {
            let host = host.trim_end_matches('.');
            !host.is_empty() && host != "localhost" && !host.ends_with(".localhost")
        }
        Host::Ipv4(ip) => remote_ip(ip.into()),
        Host::Ipv6(ip) => remote_ip(ip.into()),
    };
    (allowed && url.as_str().len() <= MAX_URL_BYTES).then_some(url)
}

/// Normalize an HTTPS manifest URL or expand a GitHub repository shorthand.
pub fn remote_reference(value: &str) -> Option<Url> {
    if value.contains("://") {
        return https_url(value);
    }
    let (owner, rest) = value.split_once('/')?;
    let (repo, release) = match rest.split_once('@') {
        Some((repo, tag)) if segment(tag, 128) => (repo, format!("download/{tag}")),
        Some(_) => return None,
        None => (rest, "latest/download".to_owned()),
    };
    if !segment(owner, 100) || !segment(repo, 100) {
        return None;
    }
    https_url(&format!(
        "https://github.com/{owner}/{repo}/releases/{release}/slew-plugins.json"
    ))
}
