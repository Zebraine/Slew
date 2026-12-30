//! Only the file worker builds the index. The host edits a small view over
//! immutable rows and sends opaque tokens back to the authoritative session.
use slew_editor::libraries::LibraryUpdatePreview;
pub use slew_file::libraries::{Authority, Origin};
use std::collections::BTreeMap;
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
    ToggleRepository(usize),
    RefreshRepository(usize),
    Fetch,
    CancelRemote,
    Download(RowToken),
    Check,
    Preview(RowToken),
    Apply,
    Remove(RowToken),
    Undo(RowToken),
    Stage(RowToken),
    UndoInstall(usize),
    Discard,
    Confirm,
    DiscardClose,
    Commit,
    Detach(RowToken),
    Relink(RowToken),
    Install,
    Add(RowToken),
    Delete(RowToken),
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
            | Self::Undo(t)
            | Self::Detach(t)
            | Self::Relink(t)
            | Self::Delete(t)
            | Self::Stage(t)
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
            Some(Op::Relink(self.token)),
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
    pub(crate) identity: Option<Identity>,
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

#[derive(Clone, Default)]
pub struct Repository {
    pub reference: String,
    pub expanded: bool,
    pub rows: Arc<[RepositoryRow]>,
    pub busy: bool,
    pub error: Option<String>,
    pub(crate) manifest: Option<Arc<slew_registry::Manifest>>,
}

impl Repository {
    pub(crate) fn new(reference: String) -> Self {
        Self {
            reference,
            ..Self::default()
        }
    }

    pub fn widget_key(index: usize) -> String {
        format!("repositoryCard{index}")
    }
}

pub struct RepositoryRow {
    pub(crate) remote: Remote,
    pub token: RowToken,
    pub name: String,
    pub id: String,
    pub version: String,
    pub filename: String,
    pub size: usize,
    pub status: RepositoryStatus,
    pub(crate) installed: Option<PathBuf>,
    pub(crate) index: String,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Identity {
    Circuit(String),
    Plugin(String, String),
}
impl Dependency {
    pub(crate) fn identity(&self) -> Identity {
        match self.kind {
            Kind::Plugin => Identity::Plugin(self.id.clone(), self.version.clone()),
            Kind::Circuit => Identity::Circuit(self.id.clone()),
        }
    }
}
impl RepositoryRow {
    pub(crate) fn identity(&self) -> Identity {
        Identity::Plugin(self.id.clone(), self.version.clone())
    }
}

#[derive(Clone)]
pub(crate) enum Change {
    Remove,
    Detach,
    Relink(PathBuf),
    Update(String),
    Bind {
        path: PathBuf,
        digest: String,
        switch: bool,
    },
}

#[derive(Clone)]
pub(crate) struct Remote {
    pub repository: usize,
    pub manifest: Arc<slew_registry::Manifest>,
    pub index: usize,
}
impl Remote {
    pub fn entry(&self) -> &slew_registry::Entry {
        &self.manifest.entries()[self.index]
    }
}

#[derive(Clone, Default)]
pub(crate) struct PendingChanges {
    pub project: BTreeMap<Identity, Change>,
    pub deletions: BTreeMap<PathBuf, (slew_file::libraries::StoreEntry, Identity)>,
    pub installs: Vec<PathBuf>,
    pub downloads: BTreeMap<Identity, Remote>,
}
pub(crate) type Downloads = BTreeMap<Identity, Arc<[u8]>>;

#[derive(Clone)]
pub enum Guard {
    Discard,
    Store {
        files: Vec<(PathBuf, bool)>,
        snapshots: bool,
        digests: BTreeMap<PathBuf, String>,
    },
}

#[derive(Clone)]
pub struct Pending {
    pub label: &'static str,
    pub path: Option<PathBuf>,
    pub download: bool,
}
impl Pending {
    fn new(label: &'static str) -> Self {
        Self {
            label,
            path: None,
            download: false,
        }
    }
    fn change(change: &Change) -> Self {
        let mut pending = Self::new(match change {
            Change::Remove => "Pending removal",
            Change::Detach => "Pending detach",
            Change::Relink(_) => "Pending relink",
            Change::Update(_) => "Pending update",
            Change::Bind { switch: true, .. } => "Pending switch",
            Change::Bind { .. } => "Pending add",
        });
        if let Change::Relink(path) | Change::Bind { path, .. } = change {
            pending.path = Some(path.clone());
        }
        pending
    }
}

#[derive(Clone)]
pub enum Page {
    Project(Arc<[Dependency]>),
    Browse(Arc<[Available]>),
    Repositories,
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
    Validating,
    Applying,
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
    pub guard: Option<Guard>,
    pub error: Option<String>,
    pub(crate) pending: PendingChanges,
    pub(crate) verified: Downloads,
    pub(crate) generation: u64,
    pub notice: Option<String>,
    pub scan_error: Option<String>,
    pub busy: Option<Busy>,
    pub repositories: Vec<Repository>,
    pub(crate) remote_serial: u64,
    pub(crate) progress: Option<slew_registry::Progress>,
    reference: String,
    view: View,
    matches: Vec<usize>,
}
impl Manager {
    pub(crate) fn new(session_id: u64, saved: &[String]) -> Self {
        Self {
            repositories: saved.iter().cloned().map(Repository::new).collect(),
            reference: String::new(),
            progress: None,
            remote_serial: 0,
            stamp: Stamp {
                session_id,
                ..Default::default()
            },
            page: Page::Project(Default::default()),
            guard: None,
            error: None,
            pending: PendingChanges::default(),
            verified: Downloads::default(),
            generation: 0,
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
        if self.reference != text && matches!(self.page, Page::Repositories) && self.busy.is_none()
        {
            self.reference = text.to_owned();
            self.notice = None;
        }
    }
    /// Only expanded cards participate in the shared search and page window.
    pub(crate) fn repository_rows(&self) -> impl Iterator<Item = &RepositoryRow> {
        self.repositories
            .iter()
            .filter(|r| r.expanded)
            .flat_map(|r| r.rows.iter())
    }

    pub(crate) fn repository_row(&self, token: RowToken) -> Option<&RepositoryRow> {
        if !matches!(self.page, Page::Repositories) || token.stamp != self.stamp {
            return None;
        }
        let mut found = self
            .repository_rows()
            .enumerate()
            .filter(|(_, row)| row.token == token);
        let (index, row) = found.next()?;
        (found.next().is_none() && self.visible().contains(&index)).then_some(row)
    }

    fn repository_range(&self, i: usize) -> std::ops::Range<usize> {
        let start = self.repositories[..i]
            .iter()
            .filter(|r| r.expanded)
            .map(|r| r.rows.len())
            .sum::<usize>();
        let repo = &self.repositories[i];
        start..start + if repo.expanded { repo.rows.len() } else { 0 }
    }

    pub fn visible_plugins(&self, i: usize) -> impl Iterator<Item = &RepositoryRow> {
        let range = self.repository_range(i);
        let start = range.start;
        self.visible()
            .iter()
            .copied()
            .filter(move |index| range.contains(index))
            .map(move |index| &self.repositories[i].rows[index - start])
    }

    pub(crate) fn cancel_remote(&mut self) {
        self.remote_serial += 1;
        self.busy = None;
        self.progress = None;
        for repo in &mut self.repositories {
            repo.busy = false;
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
        if self.guard.is_some() {
            return None;
        }
        match self.page {
            Page::Project(_) => Some("projectList"),
            Page::Browse(_) => Some("browseList"),
            Page::Repositories => Some("repositoryList"),
            Page::Preview { .. } => None,
        }
    }
    fn anchor(&self) -> &Anchor {
        if matches!(self.page, Page::Browse(_)) {
            &self.view.browse
        } else if matches!(self.page, Page::Repositories) {
            &self.view.repositories
        } else {
            &self.view.project
        }
    }
    fn anchor_mut(&mut self) -> &mut Anchor {
        if matches!(self.page, Page::Browse(_)) {
            &mut self.view.browse
        } else if matches!(self.page, Page::Repositories) {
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
            Page::Project(rows) => rows.len(),
            Page::Browse(rows) => rows.len(),
            Page::Repositories => self
                .repositories
                .iter()
                .filter(|r| r.expanded)
                .map(|r| r.rows.len())
                .sum(),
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
            Page::Project(rows) => self.matches.extend(
                rows.iter()
                    .enumerate()
                    .filter_map(|(i, r)| accepts(&r.index).then_some(i)),
            ),
            Page::Browse(rows) => self.matches.extend(
                rows.iter()
                    .enumerate()
                    .filter_map(|(i, r)| accepts(&r.index).then_some(i)),
            ),
            Page::Repositories => {
                let mut offset = 0;
                for repo in self.repositories.iter().filter(|r| r.expanded) {
                    self.matches.extend(
                        repo.rows
                            .iter()
                            .enumerate()
                            .filter_map(|(i, row)| accepts(&row.index).then_some(offset + i)),
                    );
                    offset += repo.rows.len();
                }
                // Expanding a later source should reveal its results even
                // when earlier cards already fill the current page.
                if let Some(Op::ToggleRepository(i)) = self.view.repositories.focus {
                    let range = self.repository_range(i);
                    if !self.visible().iter().any(|n| range.contains(n))
                        && let Some(first) = self.matches.iter().position(|n| range.contains(n))
                    {
                        self.view.repositories.first = first / WINDOW * WINDOW;
                    }
                }
            }
            Page::Preview { .. } => return,
        }
        if self.busy != Some(Busy::Scanning) && self.first() >= self.matches.len() {
            self.anchor_mut().first = self.matches.len().saturating_sub(1) / WINDOW * WINDOW;
        }
    }
    pub fn pending_count(&self) -> usize {
        let p = &self.pending;
        p.project.len() + p.installs.len() + p.downloads.len() + p.deletions.len()
    }
    pub fn installs(&self) -> &[PathBuf] {
        &self.pending.installs
    }
    pub fn pending_row(&self, token: RowToken) -> Option<Pending> {
        let p = &self.pending;
        match &self.page {
            Page::Project(rows) => {
                let row = self.unique(token, rows, |r| r.token)?;
                p.project.get(&row.identity()).map(Pending::change)
            }
            Page::Browse(rows) => {
                let row = self.unique(token, rows, |r| r.token)?;
                if p.deletions.contains_key(&row.path) {
                    return Some(Pending::new("Pending delete"));
                }
                let change = p.project.get(row.identity.as_ref()?)?;
                matches!(change,Change::Bind {path,..} if path == &row.path)
                    .then(|| Pending::change(change))
            }
            Page::Repositories => {
                let row = self.repository_row(token)?;
                let id = row.identity();
                let downloading = p.downloads.get(&id).is_some_and(|remote| {
                    remote.repository == row.remote.repository
                        && remote.entry().sha256 == row.remote.entry().sha256
                        && remote.entry().filename == row.filename
                });
                if let Some(change @ Change::Bind { path, digest, .. }) = p.project.get(&id)
                    && (row.installed.as_ref() == Some(path)
                        || downloading && p.downloads[&id].entry().sha256 == *digest)
                {
                    let mut pending = Pending::change(change);
                    pending.download = downloading;
                    return Some(pending);
                }
                downloading.then(|| Pending::new("Pending download"))
            }
            Page::Preview { .. } => None,
        }
    }

    pub fn enabled(&self, op: Op) -> bool {
        if let Some(guard) = &self.guard {
            return self.busy.is_none()
                && matches!(
                    (guard, op),
                    (Guard::Store { .. }, Op::Commit) | (Guard::Discard, Op::DiscardClose)
                );
        }
        match op {
            Op::DiscardClose | Op::Commit => false,
            Op::Undo(token) => self.busy.is_none() && self.pending_row(token).is_some(),
            Op::UndoInstall(i) => self.busy.is_none() && i < self.pending.installs.len(),
            Op::Confirm | Op::Discard => {
                self.busy.is_none() && self.pending_count() > 0 && self.list_key().is_some()
            }
            Op::Stage(token) => {
                self.busy.is_none()
                    && self
                        .repository_row(token)
                        .is_some_and(|r| !matches!(r.status, RepositoryStatus::Incompatible(_)))
            }
            Op::Delete(token) => {
                self.busy.is_none()
                    && matches!(&self.page, Page::Browse(rows)
                if self.unique(token, rows, |r| r.token).is_some_and(|r| r.store_entry.is_some()))
            }
            Op::ClearSearch | Op::ClearMatches => true,
            Op::CancelRemote => self.busy == Some(Busy::Remote),
            Op::Fetch => self.busy.is_none() && matches!(self.page, Page::Repositories),
            Op::ToggleRepository(i) => {
                matches!(self.page, Page::Repositories)
                    && self.repositories.get(i).is_some_and(|r| {
                        self.busy.is_none()
                            || (self.busy == Some(Busy::Remote)
                                && (r.expanded || r.busy || r.manifest.is_some()))
                    })
            }
            Op::RefreshRepository(i) => {
                self.busy.is_none()
                    && matches!(self.page, Page::Repositories)
                    && self.repositories.get(i).is_some_and(|r| r.expanded)
            }
            Op::Download(token) => {
                self.busy.is_none()
                    && self
                        .repository_row(token)
                        .is_some_and(|r| r.status.installable())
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
                    if self.pending_row(rows[i].token).is_some() {
                        return Some(Op::Undo(rows[i].token));
                    }
                    return rows[i]
                        .actions()
                        .find(|a| std::mem::discriminant(a) == std::mem::discriminant(&op))
                        .or_else(|| rows[i].actions().next());
                }
                Page::Repositories => {
                    let row = self.repository_rows().nth(i)?;
                    if row.token.key != target.key {
                        continue;
                    }
                    return if self.pending_row(row.token).is_some() {
                        Some(Op::Undo(row.token))
                    } else if row.status.installable() && matches!(op, Op::Download(_)) {
                        Some(Op::Download(row.token))
                    } else {
                        self.enabled(Op::Stage(row.token))
                            .then_some(Op::Stage(row.token))
                    };
                }
                Page::Browse(rows) if rows[i].token.key == target.key => {
                    if self.pending_row(rows[i].token).is_some() {
                        return Some(Op::Undo(rows[i].token));
                    }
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
