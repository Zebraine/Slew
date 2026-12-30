//! A directory scan and path checks always run outside the foreground
//! executor. Only the newest request may update the currently open picker.
use slew_editor::SettingsFileAction;
use slew_editor::{FileAction, i18n::tr};
use std::path::{Path, PathBuf};

pub const LIMIT: usize = 10_000;
pub const LEGACY_WARNING: &str =
    "For older tools. Saving stops and lists any data the legacy format cannot preserve.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Lrs,
    Circ,
}
impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Lrs => "lrs",
            Self::Circ => "circ",
        }
    }
    pub fn label(self) -> &'static str {
        tr(match self {
            Self::Lrs => "Slew Project (*.lrs)",
            Self::Circ => "Legacy Logisim (*.circ)",
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Open,
    Save(Format),
    Memory,
    ExportMemory,
    NativeLibrary,
    InstallLibrary,
    Library,
    Plugin,
    ExportImage,
    ExportBundle,
    ImportBundle,
    BundleDirectory,
    Directory,
    LibraryDirectory,
    Settings(SettingsFileAction),
}
impl Mode {
    pub fn from_action(f: FileAction) -> Option<Self> {
        use FileAction::*;
        Some(match f {
            Open => Self::Open,
            Save | SaveAs => Self::Save(Format::Lrs),
            ImportBundle => Self::ImportBundle,
            ExportMemory => Self::ExportMemory,
            ImportMemory | ImportPlugin { .. } => Self::Memory,
            ImportLibrary => Self::Library,
            LoadPlugin => Self::Plugin,
            ChoosePluginFallback => Self::Directory,
            AddLibraryDirectory => Self::LibraryDirectory,
            Settings(a) => Self::Settings(a),
            _ => return None,
        })
    }
    pub fn text(self) -> (&'static str, &'static str) {
        match self {
            Self::Open => ("Open circuit", "Project files (.circ, .lrs, .lrsb)"),
            Self::ExportBundle => ("Export Portable Bundle…", "Portable bundle (*.lrsb)"),
            Self::ImportBundle => ("Import Portable Bundle…", "Portable bundle (*.lrsb)"),
            Self::BundleDirectory => (
                "Choose destination folder",
                "Choose where to import the project.",
            ),
            Self::Save(_) => ("Save circuit as", "Save as type"),
            Self::NativeLibrary => ("Relink…", "Slew Project (*.lrs)"),
            Self::InstallLibrary => ("Install Library File…", "Library files (*.lrs, *.wasm)"),
            Self::Library => (
                "Load .circ Library…",
                "Import an editable snapshot; saved projects do not need the source library.",
            ),
            Self::Plugin => (
                "Load Wasm Plugin…",
                "Wasm plugins provide component graphics and behavior.",
            ),
            Self::ExportMemory => ("Export memory image", "Memory images (*.hex)"),
            Self::Memory => (
                "Import memory image",
                "Logisim .hex · v2.0 raw · replaces all words",
            ),
            Self::ExportImage => ("Export Image…", "PNG image (*.png)"),
            Self::LibraryDirectory => ("Add Directory…", "Choose a library search directory."),
            Self::Directory => (
                "Plugin fallback directory",
                "Choose the folder containing the plugin files.",
            ),
            Self::Settings(a) => (
                if a == SettingsFileAction::Export {
                    "Export settings…"
                } else {
                    "Import settings…"
                },
                "Settings files (.json)",
            ),
        }
    }
    pub fn extension(self) -> Option<&'static str> {
        Some(match self {
            Self::BundleDirectory | Self::LibraryDirectory | Self::Directory => return None,
            Self::ExportBundle | Self::ImportBundle => "lrsb",
            Self::Save(f) => f.extension(),
            Self::Open | Self::Library => "circ",
            Self::NativeLibrary | Self::InstallLibrary => "lrs",
            Self::Plugin => "wasm",
            Self::Memory | Self::ExportMemory => "hex",
            Self::ExportImage => "png",
            Self::Settings(_) => "json",
        })
    }
    pub fn saving(self) -> bool {
        matches!(
            self,
            Self::Save(_)
                | Self::ExportBundle
                | Self::ExportImage
                | Self::ExportMemory
                | Self::Settings(SettingsFileAction::Export)
        )
    }
    pub fn accepts(self, path: &Path) -> bool {
        path.extension().is_some_and(|s| {
            self.extension()
                .is_some_and(|ext| s.eq_ignore_ascii_case(ext))
                || self == Self::InstallLibrary && s.eq_ignore_ascii_case("wasm")
                || self == Self::Open
                    && (s.eq_ignore_ascii_case("lrs") || s.eq_ignore_ascii_case("lrsb"))
        })
    }
    pub fn validate(self, mut path: PathBuf) -> Result<PathBuf, String> {
        if self.extension().is_none() {
            if !path.is_absolute() {
                return Err("Choose an absolute directory.".into());
            }
            let dir = path.canonicalize().map_err(|e| e.to_string())?;
            if !dir.is_dir() {
                return Err("Choose an existing directory.".into());
            }
            if dir.to_str().is_none() {
                return Err("Choose a directory with a UTF-8 path.".into());
            }
            return Ok(dir);
        }
        if self.saving() && path.extension().is_none() {
            path.set_extension(self.extension().unwrap());
        }
        if !self.accepts(&path) {
            return Err(match self {
                Self::ExportBundle | Self::ImportBundle => "Choose a .lrsb file.",
                Self::Settings(_) => "Choose a .json settings file.",
                Self::ExportImage => "Choose a .png image file.",
                Self::Memory | Self::ExportMemory => "Choose a regular .hex file.",
                Self::InstallLibrary => "Choose a .lrs or .wasm library.",
                Self::Plugin => "Choose a regular .wasm file.",
                Self::Library => "Choose a regular .circ file.",
                _ => "Choose a project file with the indicated extension.",
            }
            .into());
        }
        if path.is_dir() {
            return Err("Choose a file, not a directory.".into());
        }
        Ok(path)
    }
}
#[derive(Clone)]
pub struct Picker {
    pub mode: Mode,
    pub directory: PathBuf,
    pub filename: String,
    pub path: String,
    pub error: Option<String>,
    entries: Vec<(PathBuf, bool)>,
    pub pending: bool,
    pub scanned: bool,
    pub raw: bool,
    cursor: Option<usize>,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    pub total: usize,
    pub skipped: usize,
    pub selected: Option<PathBuf>,
}
impl Picker {
    pub fn new(mode: Mode, directory: PathBuf, suggested: impl Into<String>) -> Self {
        Self {
            mode,
            path: directory.to_string_lossy().into(),
            directory,
            filename: suggested.into(),
            error: None,
            entries: vec![],
            pending: false,
            scanned: false,
            raw: false,
            cursor: None,
            back: vec![],
            forward: vec![],
            total: 0,
            skipped: 0,
            selected: None,
        }
    }
    pub fn enabled(&self, op: &Op) -> bool {
        !self.pending
            && match op {
                Op::Back => self.back().is_some(),
                Op::Forward => self.forward().is_some(),
                Op::Up => self.directory.parent().is_some(),
                Op::Go => self.raw,
                Op::Select(i, _) => !self.raw && *i < self.entries.len(),
                Op::Submit => !self.raw,
                _ => true,
            }
    }
    pub fn clear_selection(&mut self) {
        self.selected = None;
        self.cursor = None;
    }
    pub fn destination(&self) -> Option<PathBuf> {
        if self.raw || self.path != self.directory.to_string_lossy() {
            return None;
        }
        let mut path = self
            .selected
            .clone()
            .unwrap_or_else(|| self.directory.join(&self.filename));
        if self.mode.saving()
            && path.extension().is_none()
            && !self.folder_selected()
            && !self.filename.trim().is_empty()
        {
            path.set_extension(self.mode.extension()?);
        }
        Some(path)
    }
    pub fn folder_selected(&self) -> bool {
        self.cursor
            .and_then(|i| self.entries.get(i))
            .is_some_and(|(_, dir)| *dir)
    }
    pub fn select(&mut self, i: usize) -> bool {
        let Some((path, folder)) = self.entries.get(i) else {
            return false;
        };
        self.cursor = Some(i);
        self.selected = Some(path.clone());
        self.error = None;
        if !folder {
            self.filename = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        } else if !self.mode.saving() {
            self.filename.clear()
        }
        true
    }
    pub fn install(&mut self, dir: PathBuf, scan: Scan, op: &Op) {
        if self.directory != dir {
            match op {
                Op::Back => {
                    self.back.pop();
                    self.forward.push(self.directory.clone())
                }
                Op::Forward => {
                    self.forward.pop();
                    self.back.push(self.directory.clone())
                }
                _ => {
                    self.forward.clear();
                    self.back.push(self.directory.clone())
                }
            }
            self.clear_selection();
            if !self.mode.saving() {
                self.filename.clear()
            }
        }
        self.path = dir.to_string_lossy().into();
        self.raw = false;
        self.scanned = true;
        self.directory = dir;
        self.entries = scan.entries;
        self.total = scan.total;
        self.skipped = scan.skipped;
        self.cursor = self
            .entries
            .iter()
            .position(|(p, _)| Some(p) == self.selected.as_ref());
        if self.cursor.is_none() {
            self.selected = None
        }
    }
    pub fn entries(&self) -> &[(PathBuf, bool)] {
        &self.entries
    }
    pub fn cursor(&self) -> Option<usize> {
        self.cursor
    }
    pub fn back(&self) -> Option<&PathBuf> {
        self.back.last()
    }
    pub fn forward(&self) -> Option<&PathBuf> {
        self.forward.last()
    }
    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }
    pub fn pending(&self) -> bool {
        self.pending
    }
    pub fn select_format(&mut self, format: Format) {
        let path = Path::new(&self.filename);
        if Mode::Open.accepts(path) {
            self.filename = path
                .with_extension(format.extension())
                .to_string_lossy()
                .into_owned()
        }
        self.clear_selection();
        self.mode = Mode::Save(format)
    }
    /// Perform the filesystem work for one request off the foreground thread.
    /// Install a listing only if the requesting picker is still current.
    pub fn resolve(
        mode: Mode,
        directory: PathBuf,
        path: PathBuf,
        submit: bool,
    ) -> Result<Outcome, String> {
        Self::resolve_with_limit(mode, directory, path, submit, LIMIT)
    }
    fn resolve_with_limit(
        mode: Mode,
        mut directory: PathBuf,
        path: PathBuf,
        submit: bool,
        limit: usize,
    ) -> Result<Outcome, String> {
        if submit {
            if mode.extension().is_none()
                || !path.is_dir()
                || (mode == Mode::ExportImage && mode.accepts(&path))
            {
                return mode.validate(path).map(Outcome::Pick);
            }
            directory = path;
        }
        Self::scan_with_limit(mode, &directory, limit).map(|items| Outcome::List(directory, items))
    }
    pub fn scan(mode: Mode, dir: &Path) -> Result<Scan, String> {
        Self::scan_with_limit(mode, dir, LIMIT)
    }
    fn scan_with_limit(mode: Mode, dir: &Path, limit: usize) -> Result<Scan, String> {
        let mut scan = Scan::default();
        for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
            scan.total += 1;
            if scan.total > limit {
                break;
            }
            let Ok(entry) = entry else {
                scan.skipped += 1;
                continue;
            };
            let path = entry.path();
            let folder = path.is_dir();
            if folder || mode.accepts(&path) {
                scan.entries.push((path, folder))
            }
        }
        scan.entries
            .sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        Ok(scan)
    }
}
#[derive(Default)]
pub struct Scan {
    entries: Vec<(PathBuf, bool)>,
    total: usize,
    skipped: usize,
}
#[derive(Clone, PartialEq)]
pub enum Op {
    Refresh,
    Up,
    Go,
    Back,
    Forward,
    Home,
    Raw,
    Visit(PathBuf),
    /// A complete selection returned by a host picker, validated off the UI thread.
    Choose(PathBuf),
    Format(Format),
    Select(usize, bool),
    Submit,
}
pub enum Outcome {
    Pick(PathBuf),
    List(PathBuf, Scan),
}

pub enum Key {
    Ignore,
    Handled,
    CancelEdit,
    Apply(Op),
}
pub enum Effect {
    None,
    Edit(String),
    Reveal(usize),
    Resolve(Request),
}
pub struct Request {
    pub serial: u64,
    pub op: Op,
    mode: Mode,
    directory: PathBuf,
    path: PathBuf,
    submit: bool,
}
impl Request {
    /// Resolve the complete listing for callers that virtualize directory rows.
    /// Like `resolve`, this must run off the foreground thread.
    pub fn resolve_all(self) -> Result<Outcome, String> {
        self.resolve_with_limit(usize::MAX)
    }

    pub fn resolve(self) -> Result<Outcome, String> {
        self.resolve_with_limit(LIMIT)
    }

    fn resolve_with_limit(self, limit: usize) -> Result<Outcome, String> {
        if let Op::Choose(path) = self.op {
            // A directory returned for a file request is invalid, not a request to navigate.
            return self.mode.validate(path).map(Outcome::Pick);
        }
        Picker::resolve_with_limit(self.mode, self.directory, self.path, self.submit, limit)
    }
}
pub enum Update {
    Pick(PathBuf),
    List {
        crumb: Option<usize>,
        changed: bool,
        filename: Option<String>,
    },
    Error,
}
impl super::DialogState {
    pub fn picker_key(&mut self, k: &str, cmd: bool, alt: bool, editing: bool) -> Key {
        let Some(p) = self.picker_mut() else {
            return Key::Ignore;
        };
        if p.pending && !(p.raw && k == "escape") {
            return if k == "escape" {
                Key::Ignore
            } else {
                Key::Handled
            };
        }
        let n = p.entries().len();
        let op = match k {
            "escape" if p.raw => {
                p.pending = false;
                p.raw = false;
                p.path = p.directory.to_string_lossy().into();
                p.error = None;
                self.scan = self.scan.wrapping_add(1);
                self.ring.active = None;
                return Key::CancelEdit;
            }
            "l" if cmd => Op::Raw,
            "up" if alt => Op::Up,
            "enter" if p.raw => Op::Go,
            "enter"
                if let Some(i) = p.cursor()
                    && !editing =>
            {
                Op::Select(i, true)
            }
            "enter" => Op::Submit,
            "f5" => Op::Refresh,
            _ if p.raw || n == 0 => return Key::Ignore,
            "home" | "end" if editing => return Key::Ignore,
            "up" | "down" | "home" | "end" | "pageup" | "pagedown" | "page_up" | "page_down" => {
                let i = match k {
                    "home" => 0,
                    "end" => n - 1,
                    "up" => p.cursor().unwrap_or(0).saturating_sub(1),
                    "down" => p.cursor().map_or(0, |i| i + 1),
                    "pageup" | "page_up" => p.cursor().unwrap_or(0).saturating_sub(10),
                    _ => p.cursor().map_or(0, |i| i + 10),
                };
                Op::Select(i.min(n - 1), false)
            }
            _ => return Key::Ignore,
        };
        Key::Apply(op)
    }
    pub fn picker_action(&mut self, op: Op) -> Effect {
        self.ring.active = None;
        let Some(p) = self.picker_mut() else {
            return Effect::None;
        };
        if !p.enabled(&op) {
            return Effect::None;
        }
        let mut directory = p.directory.clone();
        let mut submit = false;
        match &op {
            Op::Refresh | Op::Choose(_) => {}
            Op::Raw => {
                p.raw = true;
                let path = p.path.clone();
                return Effect::Edit(path);
            }
            Op::Up => {
                directory.pop();
            }
            Op::Visit(path) => directory = path.clone(),
            Op::Back => {
                if let Some(path) = p.back() {
                    directory = path.clone()
                }
            }
            Op::Forward => {
                if let Some(path) = p.forward() {
                    directory = path.clone()
                }
            }
            Op::Home => {
                if let Some(home) = std::env::home_dir() {
                    directory = home
                }
            }
            Op::Go => {
                if p.path != p.directory.to_string_lossy() {
                    directory = p.directory.join(&p.path)
                }
            }
            Op::Format(f) => p.select_format(*f),
            Op::Select(i, double) => {
                if p.raw || !p.select(*i) {
                    return Effect::None;
                }
                if !double {
                    return Effect::Reveal(*i);
                }
                if p.folder_selected() {
                    directory = p.entries()[*i].0.clone()
                } else {
                    submit = true
                }
            }
            Op::Submit => {
                if p.destination().is_none() {
                    return Effect::None;
                }
                if p.mode.extension().is_some() && p.folder_selected() {
                    directory = p.selected.clone().unwrap()
                } else {
                    submit = true
                }
            }
        }
        if submit && p.mode.extension().is_some() && p.filename.trim().is_empty() {
            p.error = Some("Enter a file name.".into());

            return Effect::None;
        }
        let mode = p.mode;
        let path = p
            .selected
            .clone()
            .unwrap_or_else(|| directory.join(&p.filename));
        p.pending = true;
        p.error = None;
        self.scan = self.scan.wrapping_add(1);
        let serial = self.scan;
        Effect::Resolve(Request {
            serial,
            op,
            mode,
            directory,
            path,
            submit,
        })
    }
    pub fn receive_picker(
        &mut self,
        serial: u64,
        op: &Op,
        result: Result<Outcome, String>,
    ) -> Option<Update> {
        if self.scan != serial {
            return None;
        }
        let p = self.picker_mut()?;
        p.pending = false;
        Some(match result {
            Ok(Outcome::Pick(path)) => Update::Pick(path),
            Ok(Outcome::List(dir, items)) => {
                let initial = !p.scanned;
                let changed = p.directory != dir;
                p.install(dir, items, op);
                let current = p.directory.ancestors().count().saturating_sub(1);
                Update::List {
                    crumb: (initial || changed).then_some(current),
                    changed,
                    filename: (initial || matches!(op, Op::Format(_))).then(|| p.filename.clone()),
                }
            }
            Err(e) => {
                p.error = Some(e);
                Update::Error
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mode_filters_match_typed_extensions() {
        for (mode, valid) in [
            (Mode::Open, "a.CiRC"),
            (Mode::Open, "a.LRS"),
            (Mode::Save(Format::Circ), "a.circ"),
            (Mode::Memory, "a.HEX"),
            (Mode::ExportMemory, "a.HEX"),
            (Mode::Plugin, "a.WASM"),
            (Mode::Library, "a.circ"),
            (Mode::ExportImage, "a.png"),
            (Mode::Settings(SettingsFileAction::Import), "a.json"),
            (Mode::Settings(SettingsFileAction::Export), "a.json"),
        ] {
            assert!(mode.accepts(Path::new(valid)));
            assert_eq!(mode.validate(valid.into()).unwrap(), Path::new(valid));
            assert!(mode.validate("a.txt".into()).is_err());
            assert_eq!(mode.validate("a".into()).is_ok(), mode.saving());
        }
        for mode in [Mode::Library, Mode::Memory, Mode::Directory] {
            assert!(!mode.accepts(Path::new("x.lrs")))
        }
        let mut picker = Picker::new(Mode::Save(Format::Lrs), PathBuf::new(), "file.LRS");
        picker.select_format(Format::Circ);
        assert_eq!(picker.filename, "file.circ");
        assert_eq!(
            picker.mode.validate("file".into()).unwrap(),
            PathBuf::from("file.circ")
        )
    }
    #[test]
    fn directory_is_canonical_and_lists_only_folders() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let path = Mode::Directory.validate(root.join("src/..")).unwrap();
        assert_eq!(path, root.canonicalize().unwrap());
        assert!(Mode::Directory.validate(root.join("Cargo.toml")).is_err());
        let folders = Picker::scan(Mode::Directory, &path).unwrap();
        assert!(folders.entries.iter().all(|(_, dir)| *dir));
        assert!(folders.entries.contains(&(path.join("src"), true)));
        let files = Picker::scan(Mode::Open, &root.join("../../examples")).unwrap();
        assert!(files.entries.iter().any(|(p, _)| p.ends_with("adder.lrs")));
        assert!(!files.entries.iter().any(|(p, _)| p.ends_with("README.md")));
        assert!(
            files
                .entries
                .iter()
                .any(|(p, dir)| *dir && p.ends_with("library"))
        );
        assert!(
            files
                .entries
                .iter()
                .any(|(p, _)| p.ends_with("single-cycle.lrs"))
        );
    }

    #[test]
    fn picker_pages_clamp_and_escape_invalidates_pending_raw_path() {
        let mut state = super::super::DialogState::default();
        let mut p = Picker::new(Mode::Open, PathBuf::from("dir"), "");
        p.install(
            "dir".into(),
            Scan {
                entries: vec![("one.lrs".into(), false), ("two.lrs".into(), false)],
                total: 2,
                skipped: 0,
            },
            &Op::Refresh,
        );
        state.present_host(super::super::HostDialog::Picker(p));
        let Key::Apply(op) = state.picker_key("page_down", false, false, false) else {
            panic!()
        };
        assert!(matches!(state.picker_action(op), Effect::Reveal(0)));
        let Key::Apply(op) = state.picker_key("page_down", false, false, false) else {
            panic!()
        };
        assert!(matches!(state.picker_action(op), Effect::Reveal(1)));
        assert!(matches!(state.picker_action(Op::Raw), Effect::Edit(_)));
        let Effect::Resolve(req) = state.picker_action(Op::Go) else {
            panic!()
        };
        assert!(matches!(
            state.picker_key("escape", false, false, true),
            Key::CancelEdit
        ));
        assert!(
            state
                .receive_picker(req.serial, &req.op, Err("late".into()))
                .is_none()
        );
        assert!(state.picker().unwrap().error.is_none());
    }
}
