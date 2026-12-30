use crate::{Error, MAX_MANIFEST, Result, TransportPolicy, parse_reference, urls};
use serde::{
    Deserialize, Deserializer,
    de::{self, MapAccess, Visitor},
};
use slew_file::libraries::valid_wasm_filename;
use slew_plugin_api::ABI_VERSION;
use std::{
    collections::{BTreeMap, HashSet},
    fmt,
    marker::PhantomData,
};
use url::Url;

#[derive(Debug)]
pub struct Manifest {
    pub(crate) source: Url,
    entries: Vec<Entry>,
}

impl Manifest {
    pub fn source(&self) -> &str {
        self.source.as_str()
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }
}

/// Validated entries are only borrowed from a Manifest for installation.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub kind: String,
    pub id: String,
    pub version: String,
    pub name: String,
    pub abi: u32,
    pub filename: String,
    /// Absolute URL resolved against the final manifest location.
    pub url: String,
    pub sha256: String,
    pub size: usize,
    #[serde(default, deserialize_with = "minimum")]
    pub min_slew_version: Option<String>,
    #[serde(default, deserialize_with = "locales")]
    pub locales: BTreeMap<String, String>,
}

impl Entry {
    pub fn localized_name(&self, locale: &str) -> &str {
        self.locales.get(locale).unwrap_or(&self.name)
    }

    pub fn compatibility(&self) -> Result<()> {
        if self.abi != ABI_VERSION {
            return Err(Error::RequiresAbi(self.abi));
        }
        if let Some(required) = &self.min_slew_version
            && release(required)? > release(env!("CARGO_PKG_VERSION"))?
        {
            return Err(Error::RequiresSlew(required.clone()));
        }
        Ok(())
    }
}

fn release(value: &str) -> Result<[u32; 3]> {
    let invalid = || Error::Invalid("Invalid release version");
    if value.len() > 32 {
        return Err(invalid());
    }
    let mut parts = value.split('.');
    let mut version = [0; 3];
    for number in &mut version {
        let part = parts.next().ok_or_else(invalid)?;
        if !part.bytes().all(|b| b.is_ascii_digit()) {
            return Err(invalid());
        }
        *number = part.parse().map_err(|_| invalid())?;
    }
    if parts.next().is_some() {
        return Err(invalid());
    }
    Ok(version)
}

fn minimum<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Option<String>, D::Error> {
    let text = String::deserialize(d)?;
    release(&text).map_err(de::Error::custom)?;
    Ok(Some(text))
}

fn display(value: &str) -> bool {
    value.len() <= 1024 && !value.trim().is_empty() && !value.chars().any(char::is_control)
}

fn locales<'de, D: Deserializer<'de>>(
    d: D,
) -> std::result::Result<BTreeMap<String, String>, D::Error> {
    struct Names;
    impl<'de> Visitor<'de> for Names {
        type Value = BTreeMap<String, String>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("up to 16 distinct localized names")
        }
        fn visit_map<M: MapAccess<'de>>(
            self,
            mut map: M,
        ) -> std::result::Result<Self::Value, M::Error> {
            let mut names = BTreeMap::new();
            while let Some((tag, name)) = map.next_entry::<String, String>()? {
                if names.len() == 16
                    || !(1..=32).contains(&tag.len())
                    || !tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    || !display(&name)
                    || names.insert(tag, name).is_some()
                {
                    return Err(de::Error::custom("Invalid or duplicate locale"));
                }
            }
            Ok(names)
        }
    }
    d.deserialize_map(Names)
}

// Feed maps directly into deny_unknown_fields structs, whose generated
// visitors reject repeated keys (including escaped spellings). Do not permit
// positional arrays, or collapse duplicate keys through serde_json::Value.
#[derive(Debug)]
pub(crate) struct Object<T>(pub T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct RequireMap<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for RequireMap<T> {
            type Value = Object<T>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<M: MapAccess<'de>>(
                self,
                map: M,
            ) -> std::result::Result<Self::Value, M::Error> {
                T::deserialize(de::value::MapAccessDeserializer::new(map)).map(Object)
            }
        }
        d.deserialize_map(RequireMap(PhantomData))
    }
}

pub(crate) fn decode<T: de::DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    if bytes.len() > MAX_MANIFEST {
        return Err(Error::TooLarge(MAX_MANIFEST));
    }
    Ok(serde_json::from_slice::<Object<T>>(bytes)?.0)
}

pub(crate) fn validate_module(id: &str, version: &str, digest: &str, size: usize) -> Result<()> {
    if ![id, version].iter().all(|v| {
        (1..=128).contains(&v.len())
            && v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    }) {
        return Err(Error::Invalid("Invalid module identity"));
    }
    if digest.len() != 64
        || !digest
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    {
        return Err(Error::Invalid("Invalid module SHA-256"));
    }
    if !(1..=slew_plugin::MAX_MODULE).contains(&size) {
        return Err(Error::Invalid("Invalid module size"));
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    schema: u32,
    entries: Vec<Object<Entry>>,
}

pub fn parse_manifest(bytes: &[u8], final_url: &str, policy: TransportPolicy) -> Result<Manifest> {
    let source = parse_reference(final_url, policy)?;
    let document: Document = decode(bytes)?;
    if document.schema != 1 || !(1..=256).contains(&document.entries.len()) {
        return Err(Error::Invalid("Expected schema 1 and 1–256 entries"));
    }
    let mut entries = Vec::new();
    let mut identities = HashSet::new();
    let mut filenames = HashSet::new();
    for Object(mut entry) in document.entries {
        if entry.kind != "wasm" {
            return Err(Error::UnsupportedKind(entry.kind));
        }
        validate_module(&entry.id, &entry.version, &entry.sha256, entry.size)?;
        if !display(&entry.name) || !valid_wasm_filename(&entry.filename) {
            return Err(Error::Invalid("Invalid module name or filename"));
        }
        if !identities.insert((entry.id.clone(), entry.version.clone()))
            || !filenames.insert(entry.filename.to_ascii_lowercase())
        {
            return Err(Error::Invalid("Duplicate module identity or filename"));
        }
        entry.url = urls::asset(&source, &entry.url)?.into();
        entries.push(entry);
    }
    Ok(Manifest { source, entries })
}
