//! Shell-only repository operations. No transport is exposed to Protocol 2 tools.
use clap::ArgMatches;
use serde_json::{Value, json};
use slew_cli::{Error, Operation, Request, Result, Service};
use slew_file::libraries::{InstallError, StoreError};
use slew_preferences::{model::Libraries, repository::remote_reference};
use slew_registry::{
    self as registry, Error as RegistryError, Manifest, OFFICIAL_REPOSITORY, Transport,
    TransportPolicy,
};
use std::{
    fmt::Write,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

pub struct Report {
    pub data: Value,
    pub text: String,
}

fn registry_error(error: RegistryError) -> Error {
    use RegistryError::*;
    let code = match error {
        LockedModule { name, source } => {
            let mut cause = registry_error(*source);
            cause.message = format!("Locked module {name}: {}", cause.message);
            cause.details["module"] = json!(name);
            return cause;
        }
        Install(InstallError::Conflict(_) | InstallError::Store(StoreError::Busy)) => "conflict",
        Io(ref e) if e.kind() == std::io::ErrorKind::NotFound => "not_found",
        Io(_)
        | Http(_)
        | Status(_)
        | Encoding
        | RedirectLimit
        | Publication(_)
        | Install(InstallError::Io(_) | InstallError::Store(StoreError::Io(_))) => "io",
        Digest | Size { .. } | Plugin(_) | RequiresAbi(_) | RequiresSlew(_) => "plugin_unavailable",
        TooLarge(_) => "too_large",
        _ => "invalid_arguments",
    };
    Error::new(code, error)
}

fn transport(policy: TransportPolicy) -> Transport {
    match policy {
        TransportPolicy::HttpsOnly => Transport::default(),
        TransportPolicy::LocalAndLoopback => Transport::new(policy),
    }
}

pub fn run(service: &mut Service, name: &str, args: &ArgMatches) -> Result<Report> {
    if name == "repo" {
        return repositories(service, args);
    }
    let policy = if args.get_flag("allow-local") {
        TransportPolicy::LocalAndLoopback
    } else {
        TransportPolicy::HttpsOnly
    };
    if name == "sync" {
        return sync(service, args, policy);
    }
    let reference = args.get_one::<String>("REF").unwrap();
    // Respect the startup root for explicit file manifests. The registry
    // confines their assets to the canonical manifest directory.
    let url = registry::parse_reference(reference, policy).map_err(registry_error)?;
    if let Ok(path) = url.to_file_path() {
        service.resolve_path(&path)?;
    }
    let store = if name == "pull" {
        Some(match args.get_one::<PathBuf>("store") {
            Some(path) => service.creation_path(path)?,
            None => service.user_store()?,
        })
    } else {
        None
    };
    let transport = transport(policy);
    let cancel = AtomicBool::default();
    let manifest =
        registry::fetch_manifest(reference, &transport, &cancel, |_| {}).map_err(registry_error)?;
    match store {
        Some(store) => pull(args, &manifest, &store, &transport, &cancel),
        None => remote(
            &manifest,
            args.get_one::<String>("query").map(String::as_str),
        ),
    }
}

fn repositories(service: &mut Service, args: &ArgMatches) -> Result<Report> {
    let config = args
        .get_one::<PathBuf>("library-config")
        .ok_or_else(|| Error::invalid("Repository commands require --library-config FILE."))?;
    let (command, args) = args.subcommand().unwrap();
    let mut current = service.call(Request::SettingsGet {
        config: config.clone(),
    })?;
    let mut refs: Vec<String> =
        serde_json::from_value(current["settings"]["libraries"]["repositories"].take())
            .map_err(Error::invalid)?;
    let mut changed = false;
    if command != "list" {
        let reference = args.get_one::<String>("REF").unwrap();
        let url = remote_reference(reference).ok_or_else(|| {
            Error::invalid("Expected owner/repo, owner/repo@tag or an HTTPS manifest URL.")
        })?;
        let index = refs
            .iter()
            .position(|r| remote_reference(r).as_ref() == Some(&url));
        match (command, index) {
            ("add", Some(_)) => {}
            ("add", None) => {
                if refs.len() == Libraries::MAX_REPOSITORIES {
                    return Err(Error::invalid("At most 16 repositories can be configured."));
                }
                refs.push(reference.clone());
                changed = true;
            }
            ("remove", Some(i)) => {
                refs.remove(i);
                changed = true;
            }
            ("remove", None) => {
                return Err(Error::new("not_found", "Repository is not configured."));
            }
            _ => unreachable!(),
        }
    }
    if changed {
        // Reuse the settings migration, sidecar checks and guarded atomic writer.
        service.call(Request::SettingsPatch {
            config: config.clone(),
            expected_sha256: Some(current["source_sha256"].as_str().unwrap().to_owned()),
            ops: vec![Operation {
                key: "libraries.repositories".into(),
                value: json!(refs),
            }],
            dry_run: false,
        })?;
    }
    let mut text = String::new();
    let mut rows = Vec::new();
    for reference in &refs {
        let url = remote_reference(reference).expect("validated repository reference");
        writeln!(text, "{reference}\t{url}").unwrap();
        rows.push(json!({"reference":reference, "url":url.as_str()}));
    }
    if rows.is_empty() {
        text.push_str("No repositories configured.\n");
    }
    Ok(Report {
        data: json!({"repositories":rows,"changed":changed}),
        text,
    })
}

fn remote(manifest: &Manifest, query: Option<&str>) -> Result<Report> {
    let query = query.map(str::to_lowercase);
    let mut text = format!("Source: {}\n", manifest.source());
    let mut entries = Vec::new();
    for e in manifest.entries() {
        if let Some(q) = &query
            && ![&e.id, &e.name, &e.filename, &e.version]
                .into_iter()
                .chain(e.locales.values())
                .any(|value| value.to_lowercase().contains(q))
        {
            continue;
        }
        let (reason, status) = match e.compatibility() {
            Ok(()) => (Value::Null, "compatible".into()),
            Err(err @ RegistryError::RequiresAbi(abi)) => {
                (json!({"kind":"requires_abi","abi":abi}), err.to_string())
            }
            Err(RegistryError::RequiresSlew(version)) => (
                json!({"kind":"requires_slew","version":version}),
                format!("Requires Slew {version} or later"),
            ),
            Err(err) => return Err(registry_error(err)),
        };
        writeln!(
            text,
            "{} {}@{}  {}  ABI {}  {}\n  {}  {} bytes  SHA-256 {}",
            e.kind, e.id, e.version, e.name, e.abi, status, e.filename, e.size, e.sha256
        )
        .unwrap();
        entries.push(json!({
            "kind":e.kind,"id":e.id,"version":e.version,"name":e.name,"abi":e.abi,
            "filename":e.filename,"sha256":e.sha256,"size":e.size,
            "compatible":reason.is_null(),"reason":reason,
        }));
    }
    Ok(Report {
        data: json!({"source":manifest.source(),"entries":entries}),
        text,
    })
}

fn pull(
    args: &ArgMatches,
    manifest: &Manifest,
    store: &Path,
    transport: &Transport,
    cancel: &AtomicBool,
) -> Result<Report> {
    let mut text = format!("Source: {}\n", manifest.source());
    let mut installed = Vec::new();
    for (index, e) in manifest.entries().iter().enumerate() {
        if args.get_flag("all") {
            if e.kind != "wasm" || e.compatibility().is_err() {
                continue;
            }
        } else if args.get_one::<String>("id") != Some(&e.id)
            || args.get_one::<String>("version") != Some(&e.version)
        {
            continue;
        }
        let file = registry::install_entry(manifest, index, store, transport, cancel, |_| {})
            .map_err(|err| {
                let mut error = registry_error(err);
                error.details = json!({"id":e.id,"version":e.version,"installed":installed});
                error
            })?;
        let action = if file.changed { "Installed" } else { "Reused" };
        writeln!(
            text,
            "{action} {}@{}  {}  SHA-256 {}",
            e.id,
            e.version,
            file.path.display(),
            file.sha256
        )
        .unwrap();
        installed.push(json!({
            "id":e.id,"version":e.version,"path":file.path,"sha256":file.sha256,"changed":file.changed
        }));
    }
    if installed.is_empty() {
        return Err(Error::new(
            "not_found",
            if args.get_flag("all") {
                "Repository contains no compatible Wasm entries."
            } else {
                "Repository does not list the requested module and version."
            },
        ));
    }
    Ok(Report {
        data: json!({"source":manifest.source(),"installed":installed}),
        text,
    })
}

fn sync(service: &Service, args: &ArgMatches, policy: TransportPolicy) -> Result<Report> {
    let path = service.resolve_path(args.get_one::<PathBuf>("lockfile").unwrap())?;
    let lock = registry::read_lockfile(&path, policy).map_err(registry_error)?;
    let root = match args.get_one::<PathBuf>("root") {
        Some(root) => service.creation_path(root)?,
        // A bare filename has an empty parent. File assets need a directory
        // that can be canonicalized to enforce confinement.
        None => path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .to_owned(),
    };
    let report = if args.get_flag("verify-only") {
        registry::verify_lockfile_offline(&root, &lock).map_err(registry_error)?;
        registry::SyncReport {
            reused: lock.entries().len(),
            downloaded: 0,
        }
    } else {
        registry::sync_lockfile(&root, &lock, &transport(policy), &AtomicBool::default())
            .map_err(registry_error)?
    };
    let mut text = format!(
        "{OFFICIAL_REPOSITORY}@{}  reused: {}  downloaded: {}\n",
        lock.tag(),
        report.reused,
        report.downloaded
    );
    let mut entries = Vec::new();
    for e in lock.entries() {
        writeln!(
            text,
            "{}@{}  {}  SHA-256 {}",
            e.id, e.version, e.target_path, e.sha256
        )
        .unwrap();
        entries.push(json!({
            "name":e.name,"id":e.id,"version":e.version,"abi":e.abi,
            "target_path":e.target_path,"url":e.url,"sha256":e.sha256,"size":e.size
        }));
    }
    Ok(Report {
        data: json!({
            "repository":OFFICIAL_REPOSITORY,"tag":lock.tag(),
            "reused":report.reused,"downloaded":report.downloaded,"entries":entries
        }),
        text,
    })
}
