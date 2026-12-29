//! Portable transfer controls. The inspected bytes remain with the file transaction.
use slew_file::bundle::{BundleSummary, ImportedBundle};
use std::{path::PathBuf, sync::Arc};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Destination,
    IncludeSources,
    Global(bool),
    Export,
    Import,
    Open,
}

#[derive(Clone)]
pub enum Bundle {
    Export {
        destination: Option<PathBuf>,
        include_library_sources: bool,
    },
    Import {
        summary: Arc<BundleSummary>,
        destination: Option<PathBuf>,
        global: bool,
    },
    Imported(Arc<ImportedBundle>),
}

pub fn status(file: &slew_file::bundle::ImportedFile) -> &'static str {
    use slew_file::bundle::ImportStatus::*;
    match file.status {
        Written => "Written",
        Reused => "Reused",
        Overwritten => "Overwritten",
    }
}
