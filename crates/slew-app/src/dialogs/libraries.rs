//! Library manager presentation. Only the file worker resolves paths and reads modules.
use slew_editor::libraries::LibraryUpdatePreview;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Project,
    Browse,
    Check,
    Preview(usize),
    Apply,
    Detach(usize),
    Relink(usize),
    Install,
    Add(usize),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Circuit,
    Plugin,
}
impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Circuit => "Circuit",
            Self::Plugin => "Plugin",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Synced,
    UpdateAvailable,
    Offline,
    Missing,
    Mismatch,
}
impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Synced => "Synced",
            Self::UpdateAvailable => "Update available",
            Self::Offline => "Source offline",
            Self::Missing => "Missing",
            Self::Mismatch => "Mismatch",
        }
    }
}
#[derive(Clone)]
pub struct Dependency {
    pub kind: Kind,
    pub id: String,
    pub name: String,
    pub version: String,
    pub status: Status,
    pub error: Option<String>,
}
#[derive(Clone)]
pub struct Available {
    pub kind: Kind,
    pub path: PathBuf,
    pub title: String,
    pub circuits: Vec<String>,
    pub error: Option<String>,
    pub(crate) digest: String,
}

#[derive(Clone)]
pub enum Page {
    Project(Vec<Dependency>),
    Browse(Vec<Available>),
    Preview {
        id: String,
        name: String,
        digest: String,
        diff: LibraryUpdatePreview,
    },
}
#[derive(Clone)]
pub struct Manager {
    pub page: Page,
    pub notice: Option<String>,
    pub(crate) revision: u64,
}
