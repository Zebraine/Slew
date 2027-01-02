//! Native project paths and portable dependency hints.
use crate::Document;
use std::path::{Component, Path, PathBuf};

pub fn is_project_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("lrs"))
}

pub(crate) fn relative(path: &Path, base: &Path) -> Option<PathBuf> {
    let path: Vec<_> = path.components().collect();
    let base: Vec<_> = base.components().collect();
    if path.first() != base.first()
        || path
            .iter()
            .chain(&base)
            .any(|p| matches!(p, Component::ParentDir))
    {
        return None;
    }
    let shared = path.iter().zip(&base).take_while(|(a, b)| a == b).count();
    let mut result = PathBuf::new();
    for _ in shared..base.len() {
        result.push("..");
    }
    for part in &path[shared..] {
        result.push(part.as_os_str());
    }
    Some(result)
}

/// Preserve dependencies when importing a library or saving into another directory.
pub fn rebase_plugin_sources(project: &mut Document, from: &Path, to: &Path) {
    rebase(project, from, to, false);
}

/// Keep relative dependencies portable when publishing an in-memory project.
/// A path containing '..' is relative to the old directory, even across symlinks.
pub fn rebase_portable_plugin_sources(project: &mut Document, from: &Path, to: &Path) {
    rebase(project, from, to, true);
}

// Only consume leading parents against a known directory. Collapsing a
// later "link/.." lexically could change the referenced module.
fn portable_path(from: &Path, to: &Path, hint: &Path) -> Option<PathBuf> {
    let (Ok(mut origin), Ok(destination)) = (from.canonicalize(), to.canonicalize()) else {
        return Some(relative(from, to)?.join(hint));
    };
    let mut tail = hint;
    while let Ok(rest) = tail.strip_prefix("..") {
        if !origin.pop() {
            return Some(relative(from, to)?.join(hint));
        }
        tail = rest;
    }
    Some(relative(&origin, &destination)?.join(tail))
}

fn rebase(project: &mut Document, from: &Path, to: &Path, portable: bool) {
    for source in &mut project.plugin_sources {
        if portable
            && !source.path.is_empty()
            && Path::new(&source.path).is_relative()
            && source.fallback.is_empty()
            && let Some(path) = portable_path(from, to, Path::new(&source.path))
        {
            source.path = path.to_string_lossy().into_owned();
            #[cfg(windows)]
            {
                source.path = source.path.replace('\\', "/");
            }
            continue;
        }
        if !source.path.is_empty() {
            let full = from.join(&source.path);
            source.path = relative(&full, to)
                .unwrap_or_else(|| full.clone())
                .to_string_lossy()
                .into_owned();
            if source.fallback.is_empty() {
                source.fallback = full.to_string_lossy().into_owned();
            }
        }
        if !source.fallback.is_empty() {
            source.fallback = from.join(&source.fallback).to_string_lossy().into_owned();
        }
    }
}
