use super::*;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum BundleDependencyMode {
    #[default]
    Local,
    Global {
        user_library_dir: PathBuf,
    },
}

impl Serialize for BundleDependencyMode {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(match self {
            Self::Local => "local",
            Self::Global { .. } => "global",
        })
    }
}

#[derive(Debug, Default, Clone)]
pub struct ImportBundleOptions {
    pub destination_dir: PathBuf,
    pub mode: BundleDependencyMode,
    pub force: bool,
    pub project_name_override: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ImportedBundle {
    pub project_path: PathBuf,
    pub project_sha256: String,
    pub mode: BundleDependencyMode,
    pub wasm_modules: Vec<ImportedFile>,
    pub circuit_libraries: Vec<ImportedFile>,
}

#[derive(Debug, Serialize)]
pub struct ImportedFile {
    pub path: PathBuf,
    pub sha256: String,
    pub status: ImportStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportStatus {
    Written,
    Reused,
    Overwritten,
}

/// Write a framed export to a sibling and publish without clobbering by default.
pub fn write_bundle_file(path: &Path, bytes: &[u8], force: bool) -> Result<()> {
    codec::preflight(bytes)?;
    let name = path
        .file_name()
        .ok_or_else(|| Error("Missing bundle filename".into()))?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut plan = publish::Plan::default();
    plan.add(publish::root(parent)?.join(name), bytes, false, force)?;
    plan.publish()
}

#[derive(Debug)]
pub enum ImportError {
    Store(crate::libraries::StoreError),
    Bundle(Error),
}

impl From<Error> for ImportError {
    fn from(error: Error) -> Self {
        Self::Bundle(error)
    }
}
impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Store(e) => e.fmt(f),
            Self::Bundle(e) => e.fmt(f),
        }
    }
}
impl std::error::Error for ImportError {}

/// All content validation completes before any destination lookup. Stage the
/// project last, after every required module and optional locked source.
pub fn import_bundle(
    bytes: &[u8],
    options: ImportBundleOptions,
    validate_wasm: impl FnMut(&Project, &BundledWasm) -> std::result::Result<(), String>,
) -> std::result::Result<ImportedBundle, ImportError> {
    let (bundle, mut project) = Bundle::open(bytes, validate_wasm)?;
    let name = options
        .project_name_override
        .as_ref()
        .unwrap_or(&bundle.project_name);
    validate::filename(name, "lrs")?;
    let destination = publish::root(&options.destination_dir)?;
    let project_path = destination.join(name);
    let store = match &options.mode {
        BundleDependencyMode::Local => None,
        BundleDependencyMode::Global { user_library_dir } => Some(publish::root(user_library_dir)?),
    };

    let mut plan = publish::Plan::default();
    let mut dependency = |hint: &str, filename: &str, digest: &str, content| {
        let path = match &store {
            Some(dir) => dir.join(filename),
            None => destination.join(hint),
        };
        let status = plan.add(path.clone(), content, true, options.force)?;
        Ok(ImportedFile {
            path,
            sha256: digest.to_owned(),
            status,
        })
    };
    let wasm_modules = bundle
        .wasm_modules
        .iter()
        .map(|m| dependency(&m.local_hint(), &m.filename, &m.sha256, &m.bytes))
        .collect::<Result<_>>()?;
    let circuit_libraries = bundle
        .circuit_libraries
        .iter()
        .map(|m| {
            dependency(
                &format!("libraries/{}", m.filename),
                &m.filename,
                &m.sha256,
                &m.bytes,
            )
        })
        .collect::<Result<_>>()?;

    let project_bytes = if let Some(dir) = &store {
        // The store scans by identity. An empty Wasm hint prevents a project
        // neighbour from shadowing a module deliberately installed globally.
        for source in &mut project.plugin_sources {
            source.path.clear();
        }
        for source in &mut project.circuit_libraries {
            if let Some(member) = bundle.circuit_libraries.iter().find(|m| m.id == source.id) {
                let local = destination.join(&member.filename);
                if dir != &destination
                    && (name.eq_ignore_ascii_case(&member.filename)
                        || std::fs::symlink_metadata(&local).is_ok())
                {
                    return Err(Error(format!(
                        "Global circuit source would be shadowed by {}",
                        local.display()
                    ))
                    .into());
                }
                source.path.clone_from(&member.filename);
            }
        }
        let encoded = serialize_native(&project)?;
        parse_native(&encoded)?;
        encoded
    } else {
        bundle.project_bytes
    };
    plan.add(project_path.clone(), &project_bytes, false, options.force)?;
    if let Some(dir) = store {
        plan.publish_global(&dir)?;
    } else {
        plan.publish()?;
    }
    Ok(ImportedBundle {
        project_path,
        project_sha256: sha256(&project_bytes),
        mode: options.mode,
        wasm_modules,
        circuit_libraries,
    })
}
