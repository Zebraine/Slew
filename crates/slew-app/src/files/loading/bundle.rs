use super::*;
use crate::dialogs::bundle::{Bundle, Op};
use slew_file::bundle::{
    self, BundleDependencyMode, ExportBundleOptions, ImportBundleOptions, MAX_BUNDLE_BYTES,
};
use std::{fs::File, io::Read};

pub(in crate::files) struct Transfer {
    pub(in crate::files) view: Bundle,
    // Publication always uses the exact bytes presented at preflight.
    bytes: Vec<u8>,
}

fn describe(error: impl std::fmt::Display) -> String {
    let detail = error.to_string();
    for (prefix, key) in [
        ("SHA-256 mismatch for ", "SHA-256 mismatch for {}."),
        (
            "Dependency SHA-256 conflict at ",
            "A different dependency already exists at {}.",
        ),
        (
            "File already exists at ",
            "A file already exists at {}. Choose a different destination.",
        ),
        (
            "Global circuit source would be shadowed by ",
            "A local file would hide the global library at {}.",
        ),
        (
            "Colliding bundle targets at ",
            "Two bundle files would use the same path at {}.",
        ),
        (
            "Expected regular file at ",
            "Expected a regular file at {}.",
        ),
    ] {
        if let Some(value) = detail.strip_prefix(prefix) {
            return slew_editor::i18n::format(key, &[&value]);
        }
    }
    if let Some(name) = detail
        .strip_prefix("Circuit library '")
        .and_then(|s| s.split_once("' is offline or differs").map(|(n, _)| n))
    {
        return tf!(
            "Source for {} is offline or has changed. Update or relink it, or exclude source libraries.",
            name
        );
    }
    if let Some(reason) = detail.strip_prefix("Cannot bundle ") {
        return tf!("Missing or incompatible Wasm module. {}", reason);
    }
    tr(&detail).to_owned()
}

impl Transfer {
    pub(super) fn inspect(
        path: &Path,
        loader: &PluginLoader,
        cancel: &Cancellation,
    ) -> Result<Box<Self>, String> {
        let read = || {
            if !path.metadata()?.is_file() {
                return Err(std::io::Error::other(tr("Choose a .lrsb file.").to_owned()));
            }
            let mut bytes = vec![];
            File::open(path)?
                .take(MAX_BUNDLE_BYTES as u64 + 1)
                .read_to_end(&mut bytes)?;
            Ok(bytes)
        };
        let bytes = read().map_err(|e| format!("{}\n{e}", path.display()))?;
        if bytes.len() > MAX_BUNDLE_BYTES {
            return Err(tr("Bundle exceeds 64 MiB.").into());
        }
        cancel.check()?;
        let summary = bundle::inspect_bundle(&bytes, |project, m| {
            cancel.check()?;
            loader
                .load(&m.bytes)?
                .check_dependency(&m.plugin, &m.version, m.tools(project))
        })
        .map_err(|e| tf!("Could not inspect the portable bundle. {}", describe(e)))?;
        Ok(Box::new(Self {
            view: Bundle::Import {
                summary: summary.into(),
                destination: None,
                global: false,
            },
            bytes,
        }))
    }
    pub(in crate::files) fn select(&mut self, path: PathBuf) {
        match &mut self.view {
            Bundle::Export { destination, .. } | Bundle::Import { destination, .. } => {
                *destination = Some(path)
            }
            Bundle::Imported(_) => {}
        }
    }
}

impl Files {
    pub(in crate::files) fn begin_export(&mut self) {
        self.dialog = Some(Dialog::Bundle(Box::new(Transfer {
            view: Bundle::Export {
                destination: None,
                include_library_sources: false,
            },
            bytes: vec![],
        })));
    }
    fn bundle_name(&self, extension: &str) -> String {
        self.storage
            .path
            .as_deref()
            .and_then(Path::file_name)
            .map(Path::new)
            .unwrap_or(Path::new("Untitled"))
            .with_extension(extension)
            .to_string_lossy()
            .into_owned()
    }
    pub(in crate::files) fn transfer(
        &mut self,
        mut transfer: Box<Transfer>,
        op: Op,
        w: &mut Workspace,
        sim: &mut impl Host,
    ) {
        match (&mut transfer.view, op) {
            (
                Bundle::Export {
                    include_library_sources,
                    ..
                },
                Op::IncludeSources,
            ) => *include_library_sources = !*include_library_sources,
            (Bundle::Import { global, .. }, Op::Global(value)) => *global = value,
            (Bundle::Export { destination, .. }, Op::Destination) => {
                let dir = destination
                    .as_deref()
                    .and_then(Path::parent)
                    .unwrap_or(&self.directory);
                let picker =
                    Picker::new(Mode::ExportBundle, dir.to_owned(), self.bundle_name("lrsb"));
                self.dialog = Some(Dialog::BundlePicker(picker, transfer));
                return;
            }
            (Bundle::Import { destination, .. }, Op::Destination) => {
                let picker = Picker::new(
                    Mode::BundleDirectory,
                    destination
                        .clone()
                        .unwrap_or_else(|| self.directory.clone()),
                    "",
                );
                self.dialog = Some(Dialog::BundlePicker(picker, transfer));
                return;
            }
            (
                Bundle::Export {
                    destination: Some(path),
                    include_library_sources,
                },
                Op::Export,
            ) => {
                let path = path.clone();
                if !Mode::ExportBundle.accepts(&path) {
                    return self.error(tr("Choose a .lrsb file.").into());
                }
                let options = ExportBundleOptions {
                    project_name: self.bundle_name("lrs"),
                    include_library_sources: *include_library_sources,
                };
                let project = match self.storage.bundle_project(w.project()) {
                    Ok(project) => project,
                    Err(e) => return self.error(tr(&e).into()),
                };
                let base = self
                    .storage
                    .library_base
                    .clone()
                    .unwrap_or_else(|| plugins::base(self.storage.path.as_deref()));
                self.schedule(w, sim, Resume::None, move |mut sources, cancel| {
                    sources.paths.project_dir = Some(base);
                    let (bytes, _) = bundle::export_bundle(
                        &project,
                        options,
                        &sources.paths,
                        |source, candidates, tools| {
                            cancel.check()?;
                            slew_plugin::store::resolve_bundled_wasm(source, candidates, tools)
                        },
                    )
                    .map_err(|e| tf!("Could not export the portable bundle. {}", describe(e)))?;
                    Ok(Prepared::Exported(path, bytes))
                });
                return;
            }
            (
                Bundle::Import {
                    destination: Some(dir),
                    global,
                    ..
                },
                Op::Import,
            ) => {
                let mode = if *global {
                    let Some(user_library_dir) = w.library_paths().user_dir else {
                        return self
                            .error(tr("User configuration directory is unavailable.").into());
                    };
                    BundleDependencyMode::Global { user_library_dir }
                } else {
                    BundleDependencyMode::Local
                };
                let options = ImportBundleOptions {
                    destination_dir: dir.clone(),
                    mode,
                    ..Default::default()
                };
                match bundle::import_bundle(&transfer.bytes, options, |project, m| {
                    self.loader.load(&m.bytes)?.check_dependency(
                        &m.plugin,
                        &m.version,
                        m.tools(project),
                    )
                }) {
                    Ok(imported) => {
                        if *global {
                            self.store_epoch += 1;
                        }
                        transfer.view = Bundle::Imported(imported.into());
                        transfer.bytes = vec![];
                    }
                    Err(e) => {
                        return self
                            .error(tf!("Could not import the portable bundle. {}", describe(e)));
                    }
                }
            }
            (Bundle::Imported(result), Op::Open) => {
                self.navigate(NextDocument::Recent(result.project_path.clone()), w, sim);
                return;
            }
            _ => {}
        }
        self.dialog = Some(Dialog::Bundle(transfer));
    }
    pub(super) fn publish_export(&mut self, path: PathBuf, bytes: &[u8]) {
        match bundle::write_bundle_file(&path, bytes, false) {
            Ok(()) => {
                self.dialog = Some(Dialog::Message {
                    title: "Portable bundle exported".into(),
                    body: path.display().to_string(),
                })
            }
            Err(e) => self.error(tf!("Could not export the portable bundle. {}", describe(e))),
        }
    }
}
