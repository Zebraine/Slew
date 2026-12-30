//! Only the file worker builds the index. The host edits a small view over
//! immutable rows and sends opaque tokens back to the authoritative session.
use slew_editor::libraries::{CircuitRemoval, LibraryUpdatePreview, PluginRemoval, Usage};
pub use slew_file::libraries::{Authority, Origin};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
    sync::Arc,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stamp {
    pub session_id: u64,
    pub scan_token: u64,
    pub(crate) revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowToken {
    stamp: Stamp,
    key: u64,
}
impl RowToken {
    pub(crate) fn new(stamp: Stamp, identity: impl Hash) -> Self {
        let mut hash = DefaultHasher::new();
        identity.hash(&mut hash);
        Self {
            stamp,
            key: hash.finish(),
        }
    }

    /// Presentation keys survive reordering. Commands additionally require
    /// an exact stamp and a unique match, including in case of a collision.
    pub fn widget_key(self) -> String {
        format!("library-{}-{:016x}", self.stamp.session_id, self.key)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Project,
    Browse,
    Repositories,
    ChooseRepository(usize),
    Fetch,
    CancelRemote,
    Download(RowToken),
    Check,
    Preview(RowToken),
    Apply,
    Remove(RowToken),
    ConfirmRemove(RowToken),
    Detach(RowToken),
    Relink(RowToken),
    Install,
    Add(RowToken),
    Delete(RowToken),
    ConfirmDelete(RowToken),
    ClearSearch,
    ClearMatches,
    Previous,
    Next,
}
impl Op {
    pub fn row(self) -> Option<RowToken> {
        match self {
            Self::Preview(t)
            | Self::Remove(t)
            | Self::ConfirmRemove(t)
            | Self::Detach(t)
            | Self::Relink(t)
            | Self::Delete(t)
            | Self::ConfirmDelete(t)
            | Self::Download(t)
            | Self::Add(t) => Some(t),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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
pub fn origin_label(origin: Origin) -> &'static str {
    match origin {
        Origin::Project => "Project",
        Origin::UserStore => "User store",
        Origin::ConfiguredDirectory => "Configured directory",
        Origin::Bundled => "Bundled",
        Origin::SavedFallback => "Saved fallback",
        Origin::LegacyFallback => "Legacy fallback",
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
pub struct Dependency {
    pub token: RowToken,
    pub kind: Kind,
    pub id: String,
    pub name: String,
    pub version: String,
    pub status: Status,
    pub error: Option<String>,
    pub authority: Option<Authority>,
    pub path: PathBuf,
    pub circuits: Vec<String>,
    pub(crate) resolved_digest: Option<String>,
    pub(crate) index: String,
}
impl Dependency {
    pub fn origin(&self) -> Origin {
        self.authority
            .as_ref()
            .map_or(Origin::Project, |a| a.origin)
    }
    pub fn actions(&self) -> impl Iterator<Item = Op> {
        [
            (self.status == Status::UpdateAvailable).then_some(Op::Preview(self.token)),
            matches!(
                self.status,
                Status::Missing | Status::Offline | Status::Mismatch
            )
            .then_some(Op::Relink(self.token)),
            (self.kind == Kind::Circuit).then_some(Op::Detach(self.token)),
            Some(Op::Remove(self.token)),
        ]
        .into_iter()
        .flatten()
    }
}
pub struct Available {
    pub token: RowToken,
    pub authority: Authority,
    pub kind: Kind,
    pub path: PathBuf,
    pub title: String,
    pub circuits: Vec<String>,
    pub error: Option<String>,
    pub(crate) store_entry: Option<slew_file::libraries::StoreEntry>,
    pub(crate) plugin: Option<(String, String)>,
    pub store_error: Option<String>,
    pub(crate) digest: String,
    pub(crate) index: String,
}

impl Available {
    pub fn actions(&self) -> impl Iterator<Item = Op> {
        [
            self.error.is_none().then_some(Op::Add(self.token)),
            self.store_entry.is_some().then_some(Op::Delete(self.token)),
        ]
        .into_iter()
        .flatten()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RepositoryStatus {
    Installed,
    UpdateAvailable,
    Incompatible(String),
    Available,
}
impl RepositoryStatus {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Installed => "Installed",
            Self::UpdateAvailable => "Update available",
            Self::Incompatible(_) => "Incompatible",
            Self::Available => "Available",
        }
    }
    pub fn installable(&self) -> bool {
        matches!(self, Self::Available | Self::UpdateAvailable)
    }
}

pub struct RepositoryRow {
    pub token: RowToken,
    pub name: String,
    pub id: String,
    pub version: String,
    pub filename: String,
    pub size: usize,
    pub status: RepositoryStatus,
    pub(crate) index: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoreImpact {
    Unreferenced,
    Circuit,
    Blocked(String),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Removal {
    Circuit(CircuitRemoval),
    Plugin(PluginRemoval),
}
impl Removal {
    pub fn usage(&self) -> &Usage {
        match self {
            Self::Circuit(c) => &c.usage,
            Self::Plugin(p) => &p.usage,
        }
    }

    pub fn removable(&self) -> bool {
        self.usage().instances == 0 && !matches!(self, Self::Plugin(p) if !p.explicit)
    }
}

#[derive(Clone)]
pub enum Page {
    Deletion {
        token: RowToken,
        rows: Arc<[Available]>,
        impact: StoreImpact,
    },
    Removal {
        token: RowToken,
        rows: Arc<[Dependency]>,
        impact: Arc<Removal>,
    },
    Project(Arc<[Dependency]>),
    Browse(Arc<[Available]>),
    Repositories(Arc<[RepositoryRow]>),
    Preview {
        id: String,
        name: String,
        digest: String,
        diff: Arc<LibraryUpdatePreview>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Busy {
    Scanning,
    Preparing,
    Installing,
    Inspecting,
    Deleting,
    Remote,
}

#[derive(Clone, Default)]
struct Anchor {
    first: usize,
    offset: f32,
    focus: Option<Op>,
}

#[derive(Clone, Default)]
struct View {
    query: String,
    project: Anchor,
    browse: Anchor,
    repositories: Anchor,
}

pub const WINDOW: usize = 24;
#[derive(Clone)]
pub struct Manager {
    pub stamp: Stamp,
    pub page: Page,
    pub notice: Option<String>,
    pub scan_error: Option<String>,
    pub busy: Option<Busy>,
    pub repositories: Arc<[String]>,
    pub repository_error: Option<String>,
    pub(crate) remote_serial: u64,
    pub(crate) manifest: Option<Arc<slew_registry::Manifest>>,
    pub(crate) progress: Option<slew_registry::Progress>,
    reference: String,
    view: View,
    matches: Vec<usize>,
}
impl Manager {
    pub(crate) fn new(session_id: u64, saved: &[String]) -> Self {
        let mut repositories = saved.to_vec();
        if !super::settings::has_official_repository(saved) {
            repositories.push(super::settings::OFFICIAL_REPOSITORY.to_owned());
        }
        Self {
            repositories: repositories.into(),
            reference: String::new(),
            manifest: None,
            progress: None,
            repository_error: None,
            remote_serial: 0,
            stamp: Stamp {
                session_id,
                ..Default::default()
            },
            page: Page::Project(Default::default()),
            notice: None,
            scan_error: None,
            busy: None,
            view: View::default(),
            matches: vec![],
        }
    }
    pub fn reference(&self) -> &str {
        &self.reference
    }
    pub fn progress_label(&self) -> &'static str {
        use slew_registry::Progress;
        match self.progress {
            Some(Progress::Manifest { .. }) => "Fetching manifest…",
            Some(Progress::Module { .. }) => "Downloading…",
            Some(Progress::Verifying) => "Verifying…",
            Some(Progress::Publishing) => "Installing…",
            None => "",
        }
    }
    pub(crate) fn set_reference(&mut self, text: &str) {
        if self.reference != text
            && matches!(self.page, Page::Repositories(_))
            && self.busy.is_none()
        {
            self.reference = text.to_owned();
            self.manifest = None;
            self.scan_error = None;
            self.repository_error = None;
            self.notice = None;
            self.view.repositories = Anchor::default();
            self.show(Page::Repositories(Default::default()));
        }
    }
    pub fn query(&self) -> &str {
        &self.view.query
    }
    pub fn search(&mut self, query: &str) {
        if self.view.query != query {
            self.view = View {
                query: query.into(),
                ..Default::default()
            };
            self.filter();
        }
    }
    pub fn list_key(&self) -> Option<&'static str> {
        match self.page {
            Page::Project(_) => Some("projectList"),
            Page::Browse(_) => Some("browseList"),
            Page::Repositories(_) => Some("repositoryList"),
            Page::Preview { .. } | Page::Removal { .. } | Page::Deletion { .. } => None,
        }
    }
    fn anchor(&self) -> &Anchor {
        if matches!(self.page, Page::Browse(_) | Page::Deletion { .. }) {
            &self.view.browse
        } else if matches!(self.page, Page::Repositories(_)) {
            &self.view.repositories
        } else {
            &self.view.project
        }
    }
    fn anchor_mut(&mut self) -> &mut Anchor {
        if matches!(self.page, Page::Browse(_) | Page::Deletion { .. }) {
            &mut self.view.browse
        } else if matches!(self.page, Page::Repositories(_)) {
            &mut self.view.repositories
        } else {
            &mut self.view.project
        }
    }
    pub fn scroll(&self) -> f32 {
        self.anchor().offset
    }
    pub fn scrolled(&mut self, offset: f32) {
        self.anchor_mut().offset = offset;
    }
    pub fn select(&mut self, op: Op) {
        self.anchor_mut().focus = Some(op);
    }
    pub fn match_count(&self) -> usize {
        self.matches.len()
    }
    pub fn total(&self) -> usize {
        match &self.page {
            Page::Project(rows) | Page::Removal { rows, .. } => rows.len(),
            Page::Browse(rows) | Page::Deletion { rows, .. } => rows.len(),
            Page::Repositories(rows) => rows.len(),
            Page::Preview { .. } => 0,
        }
    }
    pub fn first(&self) -> usize {
        self.anchor().first
    }
    pub fn visible(&self) -> &[usize] {
        let first = self.first().min(self.matches.len());
        &self.matches[first..(first + WINDOW).min(self.matches.len())]
    }
    pub(crate) fn turn(&mut self, next: bool) {
        let i = self.first();
        let first = if next {
            i + WINDOW
        } else {
            i.saturating_sub(WINDOW)
        };
        if first < self.matches.len() {
            *self.anchor_mut() = Anchor {
                first,
                ..Default::default()
            };
        }
    }
    pub(crate) fn show(&mut self, page: Page) {
        self.page = page;
        self.filter();
    }
    /// Merge only edits, including ones typed while the worker was running.
    pub fn retain_view(&mut self, edited: &Self) {
        if self.stamp.session_id == edited.stamp.session_id {
            if self.remote_serial == edited.remote_serial {
                self.set_reference(&edited.reference);
            }
            self.view.clone_from(&edited.view);
            self.filter();
        }
    }
    fn filter(&mut self) {
        let query = self.view.query.trim().to_lowercase();
        let terms: Vec<_> = query.split_whitespace().collect();
        let accepts = |index: &str| terms.iter().all(|term| index.contains(term));
        self.matches.clear();
        match &self.page {
            Page::Project(rows) | Page::Removal { rows, .. } => self.matches.extend(
                rows.iter()
                    .enumerate()
                    .filter_map(|(i, r)| accepts(&r.index).then_some(i)),
            ),
            Page::Browse(rows) | Page::Deletion { rows, .. } => self.matches.extend(
                rows.iter()
                    .enumerate()
                    .filter_map(|(i, r)| accepts(&r.index).then_some(i)),
            ),
            Page::Repositories(rows) => self.matches.extend(
                rows.iter()
                    .enumerate()
                    .filter_map(|(i, r)| accepts(&r.index).then_some(i)),
            ),
            Page::Preview { .. } => return,
        }
        if self.busy.is_none() && self.first() >= self.matches.len() {
            self.anchor_mut().first = self.matches.len().saturating_sub(1) / WINDOW * WINDOW;
        }
    }
    pub fn removal_row(&self) -> Option<&Dependency> {
        let Page::Removal { token, rows, .. } = &self.page else {
            return None;
        };
        self.unique(*token, rows, |r| r.token)
    }

    pub fn deletion_row(&self) -> Option<&Available> {
        let Page::Deletion { token, rows, .. } = &self.page else {
            return None;
        };
        self.unique(*token, rows, |r| r.token)
    }

    pub fn enabled(&self, op: Op) -> bool {
        if let Page::Deletion { token, impact, .. } = &self.page {
            return self.busy.is_none()
                && op == Op::ConfirmDelete(*token)
                && !matches!(impact, StoreImpact::Blocked(_))
                && self.deletion_row().is_some_and(|r| r.store_entry.is_some());
        }
        if let Page::Removal { token, impact, .. } = &self.page {
            return self.busy.is_none()
                && op.row() == Some(*token)
                && match op {
                    Op::ConfirmRemove(_) => impact.removable(),
                    Op::Detach(_) => {
                        matches!(impact.as_ref(), Removal::Circuit(_)) && !impact.removable()
                    }
                    Op::Relink(_) => self.removal_row().is_some_and(|row| {
                        row.kind == Kind::Plugin
                            && !impact.removable()
                            && row.actions().any(|a| a == op)
                    }),
                    _ => false,
                };
        }
        match op {
            Op::ConfirmRemove(_) | Op::ConfirmDelete(_) => false,
            Op::Delete(token) => {
                self.busy.is_none()
                    && matches!(&self.page, Page::Browse(rows)
                if self.unique(token, rows, |r| r.token).is_some_and(|r| r.store_entry.is_some()))
            }
            Op::ClearSearch | Op::ClearMatches => true,
            Op::CancelRemote => self.busy == Some(Busy::Remote),
            Op::Fetch | Op::ChooseRepository(_) => {
                self.busy.is_none() && matches!(self.page, Page::Repositories(_))
            }
            Op::Download(token) => {
                self.busy.is_none()
                    && matches!(&self.page, Page::Repositories(rows)
                if self.unique(token, rows, |r| r.token).is_some_and(|r| r.status.installable()))
            }
            Op::Browse | Op::Project | Op::Check | Op::Repositories => {
                matches!(self.busy, None | Some(Busy::Scanning))
            }
            _ => self.busy.is_none(),
        }
    }
    /// Rebind keyboard focus by identity only. Never dispatch a re-bound
    /// command on behalf of a stale click.
    pub fn focus(&self) -> Option<Op> {
        let op = self.anchor().focus?;
        if self.busy.is_some() || self.list_key().is_none() {
            return None;
        }
        let Some(target) = op.row() else {
            return Some(op);
        };
        for &i in self.visible() {
            match &self.page {
                Page::Project(rows) if rows[i].token.key == target.key => {
                    return rows[i]
                        .actions()
                        .find(|a| std::mem::discriminant(a) == std::mem::discriminant(&op))
                        .or_else(|| rows[i].actions().next());
                }
                Page::Repositories(rows) if rows[i].token.key == target.key => {
                    return rows[i]
                        .status
                        .installable()
                        .then_some(Op::Download(rows[i].token));
                }
                Page::Browse(rows) if rows[i].token.key == target.key => {
                    return rows[i]
                        .actions()
                        .find(|a| std::mem::discriminant(a) == std::mem::discriminant(&op))
                        .or_else(|| rows[i].actions().next());
                }
                _ => {}
            }
        }
        None
    }
    pub(crate) fn unique<'a, T>(
        &self,
        token: RowToken,
        rows: &'a [T],
        id: impl Fn(&T) -> RowToken,
    ) -> Option<&'a T> {
        if token.stamp != self.stamp {
            return None;
        }
        let mut found = rows.iter().enumerate().filter(|(_, row)| id(row) == token);
        let (index, row) = found.next()?;
        (found.next().is_none() && self.visible().contains(&index)).then_some(row)
    }
}
