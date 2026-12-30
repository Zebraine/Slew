//! Build bounded, presentation-independent text on the file worker. Do not
//! retain upstream documents, Wasm modules or tool graphics in the manager.
use super::*;
use crate::dialogs::libraries::{Available, Dependency, Origin, origin_label};
use slew_editor::i18n::{Language, current_language};

const MAX_INDEX: usize = 32 * 1024;
const MAX_EXPORTS: usize = 128;
#[derive(Default)]
struct Index(String);

impl Index {
    fn push(&mut self, text: &str) {
        if text.is_empty() || self.0.len() >= MAX_INDEX {
            return;
        }
        self.0.push('\n');
        let remaining = MAX_INDEX - self.0.len();
        let value = text[..text.floor_char_boundary(remaining)].to_lowercase();
        self.0
            .push_str(&value[..value.floor_char_boundary(remaining)]);
    }
    fn label(&mut self, label: &str) {
        for lang in Language::ALL {
            self.push(lang.translate(label));
        }
    }
    fn path(&mut self, path: &Path) {
        self.push(&path.to_string_lossy());
        if let Ok(full) = path.canonicalize()
            && full != path
        {
            self.push(&full.to_string_lossy());
        }
    }
    fn new(kind: Kind, origin: Origin, status: &str) -> Self {
        let mut index = Self::default();
        index.label(kind.label());
        index.push(match kind {
            Kind::Circuit => "lrs",
            Kind::Plugin => "wasm",
        });
        index.label(origin_label(origin));
        index.label(status);
        index
    }
    fn plugin(&mut self, plugin: &slew_plugin::Plugin) -> String {
        let lib = plugin.library();
        let m = &lib.manifest;
        self.push(&m.id);
        self.push(&m.version);
        let mut name = |text: &str| {
            self.push(text);
            for lang in Language::ALL {
                let translated = lib.presentation.text(lang.code(), text);
                if translated != text {
                    self.push(translated);
                }
            }
        };
        name(&m.name);
        for tool in &m.tools {
            name(&tool.name);
            name(&tool.id);
        }
        lib.presentation
            .text(current_language().code(), &m.name)
            .to_owned()
    }
    fn export(&mut self, names: &mut Vec<String>, name: &str, id: &str) {
        if names.len() < MAX_EXPORTS && self.0.len() < MAX_INDEX {
            names.push(name.into());
        } else if names.last().is_none_or(|n| n != "…") {
            names.push("…".into());
        }
        self.push(name);
        self.push(id);
    }
}

pub(super) fn circuit(
    stamp: Stamp,
    source: &CircuitLibrarySource,
    project: &Project,
    paths: &LibrarySearchPaths,
) -> Dependency {
    let hit = resolve_circuit_library(source, paths).ok();
    let (status, error) = match &hit {
        None => (Status::Offline, None),
        Some(hit) => match preview_library_update(project, &source.id, &hit.project, &hit.sha256) {
            Ok(diff) if diff.status == LibraryStatus::Synced => (Status::Synced, None),
            Ok(_) => (Status::UpdateAvailable, None),
            Err(message) => (Status::Mismatch, Some(tr(&message).to_owned())),
        },
    };
    let authority = hit.as_ref().map(|h| h.authority.clone());
    let path = hit.as_ref().map_or_else(
        || {
            PathBuf::from(if source.path.is_empty() {
                &source.fallback
            } else {
                &source.path
            })
        },
        |h| h.path.clone(),
    );
    let mut index = Index::new(
        Kind::Circuit,
        authority.as_ref().map_or(Origin::Project, |a| a.origin),
        status.label(),
    );
    for text in [
        &source.name,
        &source.id,
        &source.content_sha256,
        &source.path,
        &source.fallback,
    ] {
        index.push(text);
    }
    if let Some(ref hit) = hit {
        index.push(&hit.sha256);
        index.path(&hit.path);
    }
    if let Some(e) = &error {
        index.push(e);
    }
    let mut circuits = Vec::new();
    for c in &project.circuits {
        if let Some(o) = &c.library_origin
            && o.library_id == source.id
            && !o.transitive
        {
            index.export(&mut circuits, &c.name, &o.source_circuit_agent_id);
        }
    }
    Dependency {
        token: RowToken::new(stamp, (Kind::Circuit, &source.id)),
        kind: Kind::Circuit,
        id: source.id.clone(),
        name: source.name.clone(),
        version: source.content_sha256.chars().take(12).collect(),
        status,
        error,
        authority,
        path,
        circuits,
        resolved_digest: hit.map(|h| h.sha256),
        index: index.0,
    }
}

pub(super) fn plugin(stamp: Stamp, row: &plugins::Row) -> Dependency {
    let source = &row.source;
    let status = if row.loaded.is_some() {
        Status::Synced
    } else if row.mismatch {
        Status::Mismatch
    } else {
        Status::Missing
    };
    let origin = row.authority.as_ref().map_or(Origin::Project, |a| a.origin);
    let mut index = Index::new(Kind::Plugin, origin, status.label());
    for text in [
        &source.plugin,
        &source.version,
        &source.path,
        &source.fallback,
    ] {
        index.push(text);
    }
    if let Some(digest) = &row.digest {
        index.push(digest);
    }
    if let Some(path) = &row.found {
        index.path(path);
    }
    let name = if let Some(plugin) = &row.loaded {
        index.plugin(plugin)
    } else {
        for c in &row.components {
            index.push(&c.tool.id);
            index.push(&c.tool.name);
        }
        source.plugin.clone()
    };
    if let Some(e) = &row.error {
        index.push(e);
    }
    Dependency {
        token: RowToken::new(stamp, (Kind::Plugin, &source.plugin, &source.version)),
        kind: Kind::Plugin,
        id: source.plugin.clone(),
        name,
        version: source.version.clone(),
        status,
        error: row.error.clone(),
        authority: row.authority.clone(),
        path: row
            .found
            .clone()
            .unwrap_or_else(|| PathBuf::from(&source.path)),
        circuits: vec![],
        resolved_digest: row.digest.clone(),
        index: index.0,
    }
}

pub(super) fn discover(
    stamp: Stamp,
    file: libraries::DiscoveredLibrary,
    loader: &PluginLoader,
    store: Option<&libraries::ManagedStore>,
) -> Available {
    let libraries::DiscoveredLibrary {
        authority, path, ..
    } = file;
    let native = Mode::NativeLibrary.accepts(&path);
    let kind = if native { Kind::Circuit } else { Kind::Plugin };
    let mut index = Index::new(kind, authority.origin, "");
    index.path(&path);
    let mut circuits = vec![];
    let mut digest = String::new();
    let mut identity = None;
    let mut title = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let result = if native {
        inspect_circuit_library(&path)
            .map_err(|e| e.to_string())
            .and_then(|lib| {
                title = lib.source.name;
                digest = lib.source.content_sha256;
                index.push(&title);
                index.push(&lib.source.id);
                identity = Some(Identity::Circuit(lib.source.id.clone()));
                index.push(&digest);
                title = format!("{} · {} {}", title, lib.source.id, &digest[..12]);
                if lib.circuits.is_empty() {
                    return Err("No public circuits.".into());
                }
                index.label("Available");
                for c in lib.circuits {
                    index.export(&mut circuits, &c.name, &c.agent_id);
                }
                Ok(())
            })
    } else {
        storage::read_file(&path, "Choose a regular .wasm file.").and_then(|bytes| {
            digest = libraries::sha256(&bytes);
            index.push(&digest);
            let plugin = loader.load(&bytes)?;
            index.label("Available");
            let name = index.plugin(&plugin);
            let m = plugin.manifest();
            identity = Some(Identity::Plugin(m.id.clone(), m.version.clone()));
            title = format!("{} · {} {}", name, m.id, m.version);
            Ok(())
        })
    };
    let error = result.err().map(|e| {
        index.label("Invalid library");
        index.label(&e);
        tr(&e).to_owned()
    });
    let relative = path.strip_prefix(&authority.root).unwrap_or(&path);
    // Match the host-validated digest against a direct child of the independent
    // config root. No permissions are inferred from the display path or tier.
    let mut store_error = None;
    let mut store_entry = None;
    if authority.origin == Origin::UserStore
        && error.is_none()
        && let Some(store) = store
    {
        match store.inspect(relative, |bytes| libraries::sha256(bytes) == digest) {
            Ok(entry) if entry.path() == path && entry.digest() == digest => {
                store_entry = Some(entry)
            }
            Err(libraries::StoreError::HardLinks) => {
                store_error = Some(tr(&libraries::StoreError::HardLinks.to_string()).to_owned())
            }
            _ => {}
        }
    }
    let metadata = if digest.is_empty() {
        path.symlink_metadata()
            .ok()
            .map(|m| (m.len(), m.modified().ok()))
    } else {
        None
    };
    let token = RowToken::new(stamp, (&authority, relative.as_os_str(), &digest, metadata));
    Available {
        token,
        authority,
        kind,
        path,
        title,
        circuits,
        error,
        digest,
        store_entry,
        identity,
        store_error,
        index: index.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn multilingual_index_stops_on_a_character_boundary() {
        let mut index = Index::default();
        index.push(&"İ界".repeat(MAX_INDEX));
        assert!(index.0.len() <= MAX_INDEX && index.0.len() > MAX_INDEX - 5);
        let before = index.0.clone();
        index.push("after");
        assert!(index.0.len() <= MAX_INDEX && index.0.starts_with(&before));
    }
}
