use super::*;
use std::collections::BTreeSet;

fn reserved(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|n| {
            matches!(
                n,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    })
}

pub(super) fn filename(name: &str, ext: &str) -> Result<()> {
    if name.starts_with('.')
        || name.contains("..")
        || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        || name.chars().any(char::is_control)
        || name.chars().count() > 128
        || reserved(name)
        || !name
            .rsplit_once('.')
            .is_some_and(|(stem, e)| !stem.trim().is_empty() && e.eq_ignore_ascii_case(ext))
    {
        return Err(Error(format!(
            "Unsafe or invalid bundle .{ext} filename: {name:?}"
        )));
    }
    Ok(())
}

// Native identities are ASCII alphanumerics plus '.', '_' and '-'. Preserve
// familiar reverse-domain names while ruling out dot and device directories.
pub(super) fn plugin_directory(id: &str) -> String {
    let mut dir = id.to_owned();
    if id.starts_with('.') || id.ends_with('.') || id.contains("..") {
        dir = id.replace('.', "_");
    }
    if reserved(&dir) {
        dir.insert(0, '_');
    }
    dir
}

fn check_labels(project: &Project) -> Result<()> {
    for source in &project.circuit_libraries {
        if [&source.id, &source.name].iter().any(|s| {
            s.starts_with(['/', '\\']) || matches!(s.as_bytes(), [_, b':', b'/' | b'\\', ..])
        }) {
            return Err(Error("Absolute path in circuit library metadata".into()));
        }
    }
    Ok(())
}

// Source files are hash-locked. Rewriting their own hints would change the
// snapshot revision, so require a portable source or omit it explicitly.
fn check_source(bytes: &[u8]) -> Result<()> {
    let source = parse_native(bytes)?;
    check_labels(&source)?;
    let portable = |hint: &str| {
        hint.is_empty()
            || (!hint.contains(':')
                && !hint.chars().any(char::is_control)
                && hint
                    .split(['/', '\\'])
                    .all(|part| !matches!(part, "" | "..")))
    };
    if source
        .plugin_sources
        .iter()
        .any(|s| !s.fallback.is_empty() || !portable(&s.path))
        || source
            .circuit_libraries
            .iter()
            .any(|s| !s.fallback.is_empty() || !portable(&s.path))
    {
        return Err(Error("Circuit source has non-portable dependency paths. Relink it or export with include_library_sources = false.".into()));
    }
    Ok(())
}

impl Bundle {
    pub(super) fn validate(&self) -> Result<Project> {
        if self.format != FORMAT || self.version != VERSION {
            return Err(Error("Unsupported bundle format or version".into()));
        }
        filename(&self.project_name, "lrs")?;
        let project = parse_native(&self.project_bytes)?;
        check_labels(&project)?;
        // Check both layouts. A single flat global store must also be safe on
        // case-insensitive systems. Unreferenced files cannot ride along.
        let mut targets = BTreeSet::new();
        let mut plugins = BTreeSet::new();
        for module in &self.wasm_modules {
            filename(&module.filename, "wasm")?;
            if !plugins.insert((&module.plugin, &module.version))
                || !targets.insert(module.filename.to_lowercase())
            {
                return Err(Error("Duplicate bundle module or target filename".into()));
            }
            if sha256(&module.bytes) != module.sha256 {
                return Err(Error(format!("SHA-256 mismatch for {}", module.filename)));
            }
            let source = project
                .plugin_sources
                .iter()
                .find(|s| s.plugin == module.plugin && s.version == module.version)
                .ok_or_else(|| Error("Unreferenced bundle module".into()))?;
            if !source.fallback.is_empty() || source.path != module.local_hint() {
                return Err(Error("Non-portable or mismatched plugin hint".into()));
            }
        }
        if plugins.len() != project.plugin_sources.len()
            || tools(&project).any(|c| !plugins.contains(&(&c.plugin, &c.version)))
        {
            return Err(Error("Missing bundled Wasm dependency".into()));
        }
        let mut ids = BTreeSet::new();
        for member in &self.circuit_libraries {
            filename(&member.filename, "lrs")?;
            if !ids.insert(&member.id) || !targets.insert(member.filename.to_lowercase()) {
                return Err(Error("Duplicate circuit library or target filename".into()));
            }
            let source = project
                .circuit_libraries
                .iter()
                .find(|s| s.id == member.id)
                .ok_or_else(|| Error("Unreferenced bundled circuit library".into()))?;
            if member.sha256 != source.content_sha256 || sha256(&member.bytes) != member.sha256 {
                return Err(Error(format!("SHA-256 mismatch for {}", member.filename)));
            }
            if source.name != member.name || source.path != format!("libraries/{}", member.filename)
            {
                return Err(Error("Mismatched circuit library name or path".into()));
            }
            check_source(&member.bytes)?;
        }
        for source in &project.circuit_libraries {
            if !source.fallback.is_empty()
                || (!source.path.is_empty()
                    && !source
                        .path
                        .strip_prefix("libraries/")
                        .is_some_and(|s| filename(s, "lrs").is_ok()))
            {
                return Err(Error("Non-portable circuit library hint".into()));
            }
        }
        Ok(project)
    }
}
