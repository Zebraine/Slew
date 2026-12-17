//! A directory scan and path checks always run outside the foreground
//! executor. Only the newest request may update the currently open picker.
use super::*;
use logisim_editor::SettingsFileAction;
use std::path::{Path, PathBuf};

const LIMIT: usize = 10_000;
pub(super) const LEGACY_WARNING: &str =
    "For older tools. Saving stops and lists any data the legacy format cannot preserve.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Lrs,
    Circ,
}
impl Format {
    fn extension(self) -> &'static str {
        match self {
            Self::Lrs => "lrs",
            Self::Circ => "circ",
        }
    }
    fn label(self) -> &'static str {
        tr(match self {
            Self::Lrs => "Logisim-rs Project (*.lrs)",
            Self::Circ => "Legacy Logisim (*.circ)",
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Open,
    OpenNative,
    Copy(Format),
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
            OpenNative => Self::OpenNative,
            Save | SaveAs => Self::Save(Format::Lrs),
            ConvertNative => Self::Copy(Format::Lrs),
            ExportCirc => Self::Copy(Format::Circ),
            ImportMemory | ImportPlugin { .. } => Self::Memory,
            ImportLibrary => Self::Library,
            LoadPlugin => Self::Plugin,
            ExportImage => Self::ExportImage,
            ChoosePluginFallback => Self::Directory,
            Settings(a) => Self::Settings(a),
            _ => return None,
        })
    }
    fn text(self) -> (&'static str, &'static str) {
        match self {
            Self::Open => ("Open circuit", "Project files (.circ, .lrs)"),
            Self::OpenNative => ("Open .lrs…", "Native project (.lrs)"),
            Self::Copy(Format::Lrs) => ("Convert to .lrs…", "Native project (.lrs)"),
            Self::Copy(Format::Circ) => ("Export .circ…", "Legacy Logisim (*.circ)"),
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
            Self::ExportImage => ("Export Image…", "Current canvas viewport (.png)"),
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
    fn extension(self) -> Option<&'static str> {
        Some(match self {
            Self::Directory => return None,
            Self::Save(f) | Self::Copy(f) => f.extension(),
            Self::Open | Self::Library => "circ",
            Self::OpenNative => "lrs",
            Self::Plugin => "wasm",
            Self::Memory => "hex",
            Self::ExportImage => "png",
            Self::Settings(_) => "json",
        })
    }
    fn saving(self) -> bool {
        matches!(
            self,
            Self::Copy(_)
                | Self::Save(_)
                | Self::ExportImage
                | Self::Settings(SettingsFileAction::Export)
        )
    }
    fn accepts(self, path: &Path) -> bool {
        path.extension().is_some_and(|s| {
            self.extension()
                .is_some_and(|ext| s.eq_ignore_ascii_case(ext))
                || self == Self::Open && s.eq_ignore_ascii_case("lrs")
        })
    }
    fn validate(self, mut path: PathBuf) -> Result<PathBuf, String> {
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
    pub scale: u8,
    pub(super) path: String,
    pub(super) error: Option<String>,
    entries: Vec<(PathBuf, bool)>,
    pending: bool,
    pub(super) selected: Option<PathBuf>,
}
impl Picker {
    pub fn new(mode: Mode, directory: PathBuf, suggested: impl Into<String>) -> Self {
        Self {
            mode,
            path: directory.to_string_lossy().into(),
            directory,
            filename: suggested.into(),
            scale: 1,
            error: None,
            entries: vec![],
            pending: false,
            selected: None,
        }
    }
    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }
    pub fn pending(&self) -> bool {
        self.pending
    }
    fn select_format(&mut self, format: Format) {
        let path = Path::new(&self.filename);
        if Mode::Open.accepts(path) {
            self.filename = path
                .with_extension(format.extension())
                .to_string_lossy()
                .into_owned()
        }
        self.selected = None;
        self.mode = Mode::Save(format)
    }
    fn scan(mode: Mode, dir: &Path) -> Result<Vec<(PathBuf, bool)>, String> {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .map_err(|e| e.to_string())?
            .take(LIMIT)
            .flatten()
            .filter_map(|entry| {
                let p = entry.path();
                let folder = p.is_dir();
                (folder || mode.accepts(&p)).then_some((p, folder))
            })
            .collect();
        entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        Ok(entries)
    }
}
#[derive(Clone)]
pub(crate) enum Op {
    Refresh,
    Up,
    Go,
    Format(Format),
    Scale(u8),
    Select(usize, bool),
    Submit,
}
enum Outcome {
    Pick(PathBuf),
    List(PathBuf, Vec<(PathBuf, bool)>),
}
impl State {
    pub(super) fn picker(&self) -> Option<&Picker> {
        self.host.as_ref()?.picker()
    }
    pub(super) fn picker_mut(&mut self) -> Option<&mut Picker> {
        self.host.as_mut()?.picker_mut()
    }
}
impl GpuiWorkspace {
    pub(super) fn picker_action(&mut self, op: Op, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.panels.picker_mut() else {
            return;
        };
        if p.pending {
            return;
        }
        let mut directory = p.directory.clone();
        let mut submit = false;
        match op {
            Op::Refresh => {}
            Op::Up => {
                directory.pop();
            }
            Op::Go => directory = p.directory.join(&p.path),
            Op::Format(f) => p.select_format(f),
            Op::Scale(n) => {
                p.scale = n;
                cx.notify();
                return;
            }
            Op::Select(i, double) => {
                let Some((path, folder)) = p.entries.get(i) else {
                    return;
                };
                if *folder {
                    directory = path.clone()
                } else {
                    p.filename = path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    p.selected = Some(path.clone());
                    p.error = None;
                    if !double {
                        cx.notify();
                        return;
                    }
                    submit = true;
                }
            }
            Op::Submit => submit = true,
        }
        if submit && p.mode != Mode::Directory && p.filename.trim().is_empty() {
            p.error = Some("Enter a file name.".into());
            cx.notify();
            return;
        }
        let mode = p.mode;
        let path = p
            .selected
            .clone()
            .unwrap_or_else(|| directory.join(&p.filename));
        p.pending = true;
        p.error = None;
        self.panels.scan = self.panels.scan.wrapping_add(1);
        let serial = self.panels.scan;
        let task = cx.background_executor().spawn(async move {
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
        });
        cx.spawn_in(w, async move |weak, cx| {
            let result = task.await;
            let _ = cx.update(|w, cx| {
                let _ = weak.update(cx, |v, cx| {
                    if v.panels.scan != serial {
                        return;
                    }
                    let Some(p) = v.panels.picker_mut() else {
                        return;
                    };
                    p.pending = false;
                    match result {
                        Ok(Outcome::Pick(path)) => v.respond(Response::Pick(path), w, cx),
                        Ok(Outcome::List(dir, items)) => {
                            if p.directory != dir {
                                p.selected = None;
                                if !mode.saving() {
                                    p.filename.clear()
                                }
                            }
                            p.path = dir.to_string_lossy().into();
                            p.directory = dir;
                            p.entries = items;
                            let filename = p.filename.clone();
                            v.start_text(Field::Panel(Input::Path), filename, 4096, false, w, cx)
                        }
                        Err(e) => p.error = Some(e),
                    }
                    cx.notify()
                });
            });
        })
        .detach();
        cx.notify()
    }
}
impl Ui<'_> {
    pub(super) fn picker_view(&self, p: &Picker) -> Div {
        let mode = p.mode;
        let s = self.skin;
        let (title, description) = mode.text();
        let mut top = self.line().child(tr(description));
        if let Mode::Save(current) = mode {
            for f in [Format::Lrs, Format::Circ] {
                top = top.child(self.toggle(
                    f.label(),
                    f == current,
                    Action::Panel(Event::Picker(Op::Format(f))),
                ))
            }
        }
        if mode == Mode::ExportImage {
            for scale in [1, 2, 3, 4] {
                top = top.child(self.toggle(
                    format!("{scale}×"),
                    p.scale == scale,
                    Action::Panel(Event::Picker(Op::Scale(scale))),
                ))
            }
        }
        let mut b = column().gap(s.gap()).child(top);
        if matches!(mode, Mode::Copy(Format::Circ) | Mode::Save(Format::Circ)) {
            b = b.child(self.note(tr(LEGACY_WARNING)))
        }
        b = b.child(
            self.line()
                .child(self.btn(
                    "Up",
                    !p.pending && p.directory.parent().is_some(),
                    Event::Picker(Op::Up),
                ))
                .child(self.btn("Refresh", !p.pending, Event::Picker(Op::Refresh)))
                .child(if p.pending {
                    label(&p.path).flex_1()
                } else {
                    self.field(Input::Directory, &p.path, 4096)
                })
                .child(self.btn("Open", !p.pending, Event::Picker(Op::Go))),
        );
        let owner = self.owner.clone();
        let list = gpui::uniform_list(
            ("directory", self.ws.panels.scan as usize),
            p.entries.len(),
            move |range, _, cx| {
                let Some(view) = owner.upgrade() else {
                    return vec![];
                };
                let Some(p) = view.read(cx).panels.picker() else {
                    return vec![];
                };
                range
                    .filter_map(|i| {
                        let (path, dir) = p.entries.get(i)?;
                        let name = path.file_name()?.to_string_lossy();
                        let text = if *dir {
                            format!("{name}/")
                        } else {
                            name.to_string()
                        };
                        let owner = owner.clone();
                        let mut cell = row()
                            .id(("entry", i))
                            .debug_selector(|| format!("entry/{name}"))
                            .w_full()
                            .h(s.height())
                            .px(s.gap())
                            .child(label(text));
                        if !dir && p.filename == name {
                            cell = cell.bg(color(s.a.selected))
                        }
                        Some(hint(
                            cell.cursor_pointer()
                                .hover(move |d| d.bg(color(s.a.soft)))
                                .on_click(move |e, w, cx| {
                                    let _ = owner.update(cx, |v, cx| {
                                        v.panel_event(
                                            Event::Picker(Op::Select(i, e.click_count() >= 2)),
                                            w,
                                            cx,
                                        )
                                    });
                                    cx.stop_propagation()
                                }),
                            s,
                            path.to_string_lossy().into(),
                        ))
                    })
                    .collect()
            },
        )
        .w_full()
        .h(s.px((self.panel_height() - 320.).max(80.)))
        .bg(color(s.p.sunken))
        .flex_shrink_0();
        b = b
            .child(list)
            .child(tr(if mode == Mode::Directory {
                "Folder path"
            } else {
                "File name or full path"
            }))
            .child(row().flex_shrink_0().child(if p.pending {
                label("…")
            } else {
                self.field(Input::Path, &p.filename, 4096)
            }));
        if let Some(error) = &p.error {
            b = b.child(self.warning(tr(error)))
        }
        self.frame(
            tr(title),
            b,
            self.line()
                .child(self.btn("Cancel", true, Event::Respond(Response::Cancel)))
                .child(self.primary(
                    if mode == Mode::Directory {
                        "Use this folder"
                    } else if mode.saving() {
                        "Save"
                    } else {
                        "Open"
                    },
                    !p.pending,
                    Event::Picker(Op::Submit),
                )),
        )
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
            (Mode::OpenNative, "a.lrs"),
            (Mode::Copy(Format::Circ), "a.circ"),
            (Mode::Copy(Format::Lrs), "a.lrs"),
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
        assert!(folders.iter().all(|(_, dir)| *dir));
        assert!(folders.contains(&(path.join("src"), true)));
        let files = Picker::scan(Mode::Open, &root.join("../../examples/agent")).unwrap();
        assert!(files.iter().any(|(p, _)| p.ends_with("adder.lrs")));
        assert!(files.iter().any(|(p, _)| p.ends_with("adder.circ")));
        assert!(!files.iter().any(|(p, _)| p.ends_with("README.md")))
    }
}
