use crate::{
    Error, Result, Service, io,
    policy::{self, AuthoringPolicy},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    time::Duration,
};

pub(super) struct Options<'a> {
    pub script: PathBuf,
    pub output: Option<PathBuf>,
    pub policy: AuthoringPolicy,
    pub policy_fields: Vec<String>,
    pub timeout: Duration,
    pub python: Option<&'a OsStr>,
    pub args: &'a [OsString],
}

struct PolicyFlag {
    section: String,
    field: String,
    schema: Value,
}

// Derive spelling and argument types from the same fields used by schema.
fn flags() -> BTreeMap<String, PolicyFlag> {
    let mut flags = BTreeMap::new();
    let schemas = policy::schemas();
    for (section, object) in schemas["AuthoringPolicy"]["properties"]
        .as_object()
        .unwrap()
    {
        for (field, spec) in object["properties"].as_object().unwrap() {
            let name = if field == "preset" {
                "--routing-preset".into()
            } else {
                format!("--{}", field.replace('_', "-"))
            };
            flags.insert(
                name,
                PolicyFlag {
                    section: section.clone(),
                    field: field.clone(),
                    schema: spec.clone(),
                },
            );
        }
    }
    flags
}

pub(crate) fn usage() -> String {
    let mut text = String::from(
        "script run SCRIPT.py [--output FILE.lrs] [--policy-json JSON | --policy-file FILE.json]",
    );
    for (name, flag) in flags() {
        let arg = if let Some(options) = flag.schema["enum"].as_array() {
            format!(
                " {}",
                options
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("|")
            )
        } else if flag.schema["type"] == "boolean" {
            String::new()
        } else {
            " N".into()
        };
        text.push_str(&format!(" [{name}{arg}]"));
    }
    text + " [--timeout SECONDS] [--python PATH] [-- SCRIPT_ARGS...] — Run trusted Python 3.10+ code with the bundled SDK. Timeout is 1–3600 seconds (default 300)."
}

impl<'a> Options<'a> {
    pub fn parse(service: &Service, words: &'a [OsString]) -> Result<Self> {
        let [cmd, file, rest @ ..] = words else {
            return Err(Error::invalid(usage()));
        };
        if cmd != "run" || file.is_empty() || file.to_string_lossy().starts_with("--") {
            return Err(Error::invalid(usage()));
        }
        let script =
            std::path::absolute(service.resolve_path(Path::new(file))?).map_err(io::file_error)?;
        if script.to_str().is_none()
            || !script
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("py"))
        {
            return Err(Error::invalid(
                "Expected a UTF-8 Python script path ending in .py.",
            ));
        }
        let mut flags = flags();
        let mut options = BTreeMap::new();
        let mut overrides = Vec::new();
        let mut iter = rest.iter();
        while let Some(word) = iter.next() {
            if word == "--" {
                break;
            }
            let key = word
                .to_str()
                .ok_or_else(|| Error::invalid("Expected a script option."))?;
            let mut value = || {
                iter.next()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.is_empty() && !s.starts_with("--"))
                    .ok_or_else(|| Error::invalid(format!("Missing UTF-8 value for {key}.")))
            };
            if let Some(flag) = flags.remove(key) {
                let setting = match flag.schema["type"].as_str() {
                    Some("boolean") => Value::Bool(true),
                    Some("string") => Value::from(value()?),
                    _ => Value::from(value()?.parse::<u32>().map_err(|_| {
                        Error::invalid(format!("Expected an unsigned integer for {key}."))
                    })?),
                };
                overrides.push((flag, setting));
            } else if !matches!(
                key,
                "--output" | "--policy-json" | "--policy-file" | "--timeout" | "--python"
            ) || options.insert(key, value()?).is_some()
            {
                return Err(Error::invalid(format!(
                    "Unknown or duplicate option {key}."
                )));
            }
        }
        let base = match (options.get("--policy-file"), options.get("--policy-json")) {
            (Some(_), Some(_)) => {
                return Err(Error::invalid("Choose --policy-file or --policy-json."));
            }
            (Some(file), None) => {
                let bytes = io::read(&service.resolve_path(Path::new(file))?)?;
                io::parse_json(&bytes).map_err(Error::invalid)?
            }
            (None, Some(text)) => io::json_option(text)?,
            _ => json!({}),
        };
        // Retain explicit defaults so a script preset can distinguish, for
        // example, --tunnel-policy never from an omitted tunnel policy.
        let mut policy = json!(AuthoringPolicy::from_json(base.clone())?);
        let mut policy_fields = Vec::new();
        for (section, fields) in base.as_object().unwrap() {
            for field in fields.as_object().unwrap().keys() {
                policy_fields.push(format!("{section}.{field}"));
            }
        }
        for (flag, value) in overrides {
            policy_fields.push(format!("{}.{}", flag.section, flag.field));
            policy[flag.section][flag.field] = value;
        }
        let policy = AuthoringPolicy::from_json(policy)?;
        let output = options
            .get("--output")
            .map(|p| service.new_output(Path::new(p), "lrs"))
            .transpose()?;
        let seconds = options
            .get("--timeout")
            .copied()
            .unwrap_or("300")
            .parse::<u64>()
            .ok()
            .filter(|n| (1..=3600).contains(n))
            .ok_or_else(|| Error::invalid("--timeout requires 1 to 3600 seconds."))?;
        if !script.metadata().map_err(io::file_error)?.is_file() {
            return Err(Error::invalid("Expected a regular script file."));
        }
        Ok(Self {
            script,
            output,
            policy,
            policy_fields,
            timeout: Duration::from_secs(seconds),
            python: options.get("--python").copied().map(OsStr::new),
            args: iter.as_slice(),
        })
    }
}
