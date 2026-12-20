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
    Library,
    Plugin,
    ExportImage,
    Directory,
    Settings(SettingsFileAction),
}
impl Mode {
    pub fn from_action(f: FileAction) -> Option<Self> {
        use FileAction::*;
        Some(match f {
            Open => Self::Open,
            Save | SaveAs => Self::Save(Format::Lrs),
            ImportMemory | ImportPlugin { .. } => Self::Memory,
            ImportLibrary => Self::Library,
            LoadPlugin => Self::Plugin,
            ChoosePluginFallback => Self::Directory,
            Settings(a) => Self::Settings(a),
            _ => return None,
        })
    }
    pub fn text(self) -> (&'static str, &'static str) {
        match self {
            Self::Open => ("Open circuit", "Project files (.circ, .lrs)"),
            Self::Save(_) => ("Save circuit as", "Save as type"),
            Self::Library => (
                "Load .circ Library…",
                "Import an editable snapshot; saved projects do not need the source library.",
            ),
            Self::Plugin => (
                "Load Wasm Plugin…",
                "Wasm plugins provide component graphics and behavior.",
            ),
            Self::Memory => (
                "Import memory image",
                "Logisim .hex · v2.0 raw · replaces all words",
            ),
            Self::ExportImage => ("Export Image…", "PNG image (*.png)"),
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
            Self::Directory => return None,
            Self::Save(f) => f.extension(),
            Self::Open | Self::Library => "circ",
            Self::Plugin => "wasm",
            Self::Memory => "hex",
            Self::ExportImage => "png",
            Self::Settings(_) => "json",
        })
    }
    pub fn saving(self) -> bool {
        matches!(
            self,
            Self::Save(_) | Self::ExportImage | Self::Settings(SettingsFileAction::Export)
        )
    }
    pub fn accepts(self, path: &Path) -> bool {
        path.extension().is_some_and(|s| {
            self.extension()
                .is_some_and(|ext| s.eq_ignore_ascii_case(ext))
                || self == Self::Open && s.eq_ignore_ascii_case("lrs")
        })
    }
    pub fn validate(self, mut path: PathBuf) -> Result<PathBuf, String> {
        if self == Self::Directory {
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
                Self::Settings(_) => "Choose a .json settings file.",
                Self::ExportImage => "Choose a .png image file.",
                Self::Memory => "Choose a regular .hex file.",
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
        mut directory: PathBuf,
        path: PathBuf,
        submit: bool,
    ) -> Result<Outcome, String> {
        if submit {
            if mode == Mode::Directory
                || !path.is_dir()
                || (mode == Mode::ExportImage && mode.accepts(&path))
            {
                return mode.validate(path).map(Outcome::Pick);
            }
            directory = path;
        }
        Picker::scan(mode, &directory).map(|items| Outcome::List(directory, items))
    }
    pub fn scan(mode: Mode, dir: &Path) -> Result<Scan, String> {
        let mut scan = Scan::default();
        for entry in std::fs::read_dir(dir)
            .map_err(|e| e.to_string())?
            .take(LIMIT + 1)
        {
            scan.total += 1;
            if scan.total > LIMIT {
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
    Format(Format),
    Select(usize, bool),
    Submit,
}
pub enum Outcome {
    Pick(PathBuf),
    List(PathBuf, Scan),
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
        let files = Picker::scan(Mode::Open, &root.join("../../examples/cli")).unwrap();
        assert!(files.entries.iter().any(|(p, _)| p.ends_with("adder.lrs")));
        assert!(!files.entries.iter().any(|(p, _)| p.ends_with("README.md")));
        let archive = Picker::scan(Mode::Open, &root.join("../../examples/course/circ")).unwrap();
        assert!(
            archive
                .entries
                .iter()
                .any(|(p, _)| p.ends_with("single-cycle.circ"))
        )
    }
}
