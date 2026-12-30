use crate::{Error, MAX_MANIFEST, Result, TransportPolicy, check_cancelled, urls};
use slew_preferences::repository::remote_ip;
use std::{fs::File, io::Read, path::Path, sync::atomic::AtomicBool, time::Duration};
use ureq::{
    Agent,
    config::Config,
    http::Uri,
    tls::TlsConfig,
    unversioned::{
        resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver},
        transport::{DefaultConnector, NextTimeout},
    },
};
use url::Url;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Manifest { received: usize },
    Module { received: usize, expected: usize },
    Verifying,
    Publishing,
}

#[derive(Clone, Debug)]
pub struct Transport {
    pub(crate) policy: TransportPolicy,
    agent: Agent,
}

impl Default for Transport {
    fn default() -> Self {
        Self::new(TransportPolicy::HttpsOnly)
    }
}

// Check the actual resolved addresses, without a second DNS lookup or a
// proxy that could route an apparently remote URL to the local machine.
#[derive(Debug)]
struct RepositoryResolver;
impl Resolver for RepositoryResolver {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> std::result::Result<ResolvedSocketAddrs, ureq::Error> {
        let addresses = DefaultResolver::default().resolve(uri, config, timeout)?;
        if uri.scheme_str() == Some("https") && addresses.iter().any(|a| !remote_ip(a.ip())) {
            return Err(ureq::Error::HostNotFound);
        }
        Ok(addresses)
    }
}

impl Transport {
    pub fn new(policy: TransportPolicy) -> Self {
        #[expect(
            deprecated,
            reason = "Use the pinned lightweight ring provider without aws-lc or a process-wide default"
        )]
        let tls = TlsConfig::builder()
            .unversioned_rustls_crypto_provider(rustls::crypto::ring::default_provider().into())
            .build();
        let config = Config::builder()
            .tls_config(tls)
            .proxy(None)
            .max_redirects(0)
            .timeout_resolve(Some(Duration::from_secs(5)))
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(30)))
            .build();
        Self {
            policy,
            agent: Agent::with_parts(config, DefaultConnector::default(), RepositoryResolver),
        }
    }

    /// A file asset must be bound to the final canonical manifest directory.
    pub(crate) fn download(
        &self,
        mut url: Url,
        directory: Option<&Path>,
        size: Option<usize>,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<(Url, Vec<u8>)> {
        let limit = if size.is_some() {
            slew_plugin::MAX_MODULE
        } else {
            MAX_MANIFEST
        };
        let mut report = |received| {
            progress(match size {
                Some(expected) => Progress::Module { received, expected },
                None => Progress::Manifest { received },
            })
        };
        check_cancelled(cancel)?;
        report(0);
        check_cancelled(cancel)?;
        if self.policy == TransportPolicy::HttpsOnly && url.scheme() != "https" {
            return Err(Error::InvalidUrl);
        }
        if url.scheme() == "file" {
            let path = urls::file_path(&url)?;
            let canonical = Url::from_file_path(&path).map_err(|_| Error::InvalidUrl)?;
            if size.is_some() {
                // Compare in URL form so a Windows verbatim disk prefix from
                // canonicalize() matches a regular file URL. Keep the trailing
                // slash so a sibling with the same prefix cannot match.
                let root = Url::from_directory_path(directory.ok_or(Error::InvalidUrl)?)
                    .map_err(|_| Error::InvalidUrl)?;
                if !canonical.as_str().starts_with(root.as_str()) {
                    return Err(Error::InvalidUrl);
                }
            }
            if canonical.as_str().len() > slew_preferences::repository::MAX_URL_BYTES {
                return Err(Error::InvalidUrl);
            }
            return Ok((
                canonical,
                bounded_read(File::open(path)?, limit, cancel, &mut report)?,
            ));
        }
        for hop in 0..=5 {
            check_cancelled(cancel)?;
            let mut response = self
                .agent
                .get(url.as_str())
                .header("Accept-Encoding", "gzip")
                .call()?;
            match response.status().as_u16() {
                301 | 302 | 303 | 307 | 308 => {
                    if hop == 5 {
                        return Err(Error::RedirectLimit);
                    }
                    let location = response
                        .headers()
                        .get("location")
                        .and_then(|h| h.to_str().ok())
                        .ok_or(Error::InvalidUrl)?;
                    url = urls::redirect(&url, location)?;
                }
                200 => {
                    let mut encodings = response.headers().get_all("content-encoding").iter();
                    let gzip = match encodings.next() {
                        None => false,
                        Some(h) if h.as_bytes().eq_ignore_ascii_case(b"identity") => false,
                        Some(h) if h.as_bytes().eq_ignore_ascii_case(b"gzip") => true,
                        _ => return Err(Error::Encoding),
                    };
                    if encodings.next().is_some() {
                        return Err(Error::Encoding);
                    }
                    // ureq auto-decoding is disabled. Bound both the compressed
                    // stream and the sum of all decoded gzip members.
                    let reader = response.body_mut().as_reader();
                    let bytes = if gzip {
                        let raw = bounded_read(reader, limit, cancel, &mut |_| {})?;
                        bounded_read(
                            flate2::read::MultiGzDecoder::new(&raw[..]),
                            limit,
                            cancel,
                            &mut report,
                        )?
                    } else {
                        bounded_read(reader, limit, cancel, &mut report)?
                    };
                    return Ok((url, bytes));
                }
                status => return Err(Error::Status(status)),
            }
        }
        Err(Error::RedirectLimit)
    }
}

pub(crate) fn bounded_read(
    mut input: impl Read,
    limit: usize,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(usize),
) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut buffer = [0; 16 * 1024];
    loop {
        check_cancelled(cancel)?;
        let request = (limit + 1 - bytes.len()).min(buffer.len());
        let count = input.read(&mut buffer[..request])?;
        if count == 0 {
            return Ok(bytes);
        }
        if bytes.len() + count > limit {
            return Err(Error::TooLarge(limit));
        }
        bytes.extend_from_slice(&buffer[..count]);
        progress(bytes.len());
    }
}
