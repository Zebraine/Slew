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
    scanned: bool,
    raw: bool,
    cursor: Option<usize>,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    total: usize,
    skipped: usize,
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
    pub(super) fn clear_selection(&mut self) {
        self.selected = None;
        self.cursor = None;
    }
    fn destination(&self) -> Option<PathBuf> {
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
    fn folder_selected(&self) -> bool {
        self.cursor
            .and_then(|i| self.entries.get(i))
            .is_some_and(|(_, dir)| *dir)
    }
    fn select(&mut self, i: usize) -> bool {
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
    fn install(&mut self, dir: PathBuf, scan: Scan, op: &Op) {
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
        self.clear_selection();
        self.mode = Mode::Save(format)
    }
    fn scan(mode: Mode, dir: &Path) -> Result<Scan, String> {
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
struct Scan {
    entries: Vec<(PathBuf, bool)>,
    total: usize,
    skipped: usize,
}
#[derive(Clone, PartialEq)]
pub(crate) enum Op {
    Refresh,
    Up,
    Go,
    Back,
    Forward,
    Home,
    Raw,
    Visit(PathBuf),
    Format(Format),
    Scale(u8),
    Select(usize, bool),
    Submit,
}
enum Outcome {
    Pick(PathBuf),
    List(PathBuf, Scan),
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
    pub(super) fn picker_key(
        &mut self,
        k: &str,
        cmd: bool,
        alt: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(p) = self.panels.picker_mut() else {
            return false;
        };
        if p.pending && !(p.raw && k == "escape") {
            return k != "escape";
        }
        let n = p.entries.len();
        let op = match k {
            "escape" if p.raw => {
                p.pending = false;
                p.raw = false;
                p.path = p.directory.to_string_lossy().into();
                p.error = None;
                self.panels.scan = self.panels.scan.wrapping_add(1);
                self.panels.ring.active = None;
                self.edit = None;
                cx.notify();
                return true;
            }
            "l" if cmd => Op::Raw,
            "up" if alt => Op::Up,
            "enter" if p.raw => Op::Go,
            "enter"
                if let Some(i) = p.cursor
                    && self.edit.is_none() =>
            {
                Op::Select(i, true)
            }
            "enter" => Op::Submit,
            "f5" => Op::Refresh,
            _ if p.raw || n == 0 => return false,
            "home" | "end" if self.edit.is_some() => return false,
            "up" | "down" | "home" | "end" | "pageup" | "pagedown" | "page_up" | "page_down" => {
                let i = match k {
                    "home" => 0,
                    "end" => n - 1,
                    "up" => p.cursor.unwrap_or(0).saturating_sub(1),
                    "down" => p.cursor.map_or(0, |i| i + 1),
                    "pageup" | "page_up" => p.cursor.unwrap_or(0).saturating_sub(10),
                    _ => p.cursor.map_or(0, |i| i + 10),
                };
                Op::Select(i.min(n - 1), false)
            }
            _ => return false,
        };
        self.panel_event(Event::Picker(op), w, cx);
        true
    }
    pub(super) fn picker_action(&mut self, op: Op, w: &mut Window, cx: &mut Context<Self>) {
        self.panels.ring.active = None;
        let Some(p) = self.panels.picker_mut() else {
            return;
        };
        if p.pending {
            return;
        }
        let mut directory = p.directory.clone();
        let mut submit = false;
        match &op {
            Op::Refresh => {}
            Op::Raw => {
                p.raw = true;
                let path = p.path.clone();
                self.start_text(Field::Panel(Input::Directory), path, 4096, false, w, cx);
                return;
            }
            Op::Up => {
                directory.pop();
            }
            Op::Visit(path) => directory = path.clone(),
            Op::Back => {
                if let Some(path) = p.back.last() {
                    directory = path.clone()
                }
            }
            Op::Forward => {
                if let Some(path) = p.forward.last() {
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
            Op::Scale(n) => {
                p.scale = *n;
                cx.notify();
                return;
            }
            Op::Select(i, double) => {
                if p.raw || !p.select(*i) {
                    return;
                }
                if !double {
                    self.panels
                        .picker_list
                        .scroll_to_item(*i, gpui::ScrollStrategy::Center);
                    cx.notify();
                    return;
                }
                if p.folder_selected() {
                    directory = p.entries[*i].0.clone()
                } else {
                    submit = true
                }
            }
            Op::Submit => {
                if p.destination().is_none() {
                    return;
                }
                if p.mode != Mode::Directory && p.folder_selected() {
                    directory = p.selected.clone().unwrap()
                } else {
                    submit = true
                }
            }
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
                            let initial = !p.scanned;
                            let changed = p.directory != dir;
                            p.install(dir, items, &op);
                            let current = p.directory.ancestors().count().saturating_sub(1);
                            let filename = p.filename.clone();
                            if initial || changed {
                                v.panels.crumbs.scroll_to_item(2 * current)
                            }
                            if changed {
                                v.panels.picker_list = Default::default()
                            }
                            if initial || matches!(op, Op::Format(_)) {
                                v.start_text(
                                    Field::Panel(Input::Path),
                                    filename,
                                    4096,
                                    false,
                                    w,
                                    cx,
                                )
                            }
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
                top = top.child(self.button(
                    f.label(),
                    if f == current {
                        Button::Selected
                    } else {
                        Button::Secondary
                    },
                    !p.pending && !p.raw,
                    Action::Panel(Event::Picker(Op::Format(f))),
                ))
            }
        }
        if mode == Mode::ExportImage {
            for scale in [1, 2, 3, 4] {
                top = top.child(self.button(
                    format!("{scale}×"),
                    if p.scale == scale {
                        Button::Selected
                    } else {
                        Button::Secondary
                    },
                    !p.pending && !p.raw,
                    Action::Panel(Event::Picker(Op::Scale(scale))),
                ))
            }
        }
        let mut b = column().gap(s.gap()).child(top);
        if matches!(mode, Mode::Copy(Format::Circ) | Mode::Save(Format::Circ)) {
            b = b.child(self.note(tr(LEGACY_WARNING)))
        }
        let mut route = row().gap(s.small()).flex_shrink_0();
        let enabled = !p.pending && !p.raw;
        if p.raw {
            route = route
                .child(if p.pending {
                    label(&p.path).flex_1()
                } else {
                    self.field(Input::Directory, &p.path, 4096)
                })
                .child(self.btn("Go", !p.pending, Event::Picker(Op::Go)));
        } else {
            for (key, on, op) in [
                ("Back", !p.back.is_empty(), Op::Back),
                ("Forward", !p.forward.is_empty(), Op::Forward),
                ("Up", p.directory.parent().is_some(), Op::Up),
                ("Home", true, Op::Home),
                ("Refresh", true, Op::Refresh),
            ] {
                route = route.child(self.btn(key, enabled && on, Event::Picker(op)))
            }
            let mut crumbs = row()
                .id("path-spine")
                .track_scroll(&self.ws.panels.crumbs)
                .flex_1()
                .overflow_x_scroll()
                .gap(s.small())
                .bg(color(s.p.sunken));
            for path in p
                .directory
                .ancestors()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
            {
                let name = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy();
                if path.parent().is_some() {
                    crumbs = crumbs.child(self.note("›"))
                }
                crumbs = crumbs.child(
                    self.button(
                        name.clone(),
                        if path == p.directory {
                            Button::Selected
                        } else {
                            Button::Ghost
                        },
                        enabled,
                        Action::Panel(Event::Picker(Op::Visit(path.into()))),
                    )
                    .max_w(s.px(160.))
                    .debug_selector(|| format!("crumb/{name}")),
                );
            }
            route = route
                .child(crumbs)
                .child(self.btn("Path", enabled, Event::Picker(Op::Raw)))
        }
        b = b.child(route);
        if p.pending {
            b = b.child(self.note(tr("Loading…")))
        } else if p.scanned && p.entries.is_empty() {
            b = b.child(self.note(tr(if p.total == 0 {
                "Empty folder"
            } else {
                "No matching files"
            })))
        }
        if p.total > LIMIT {
            b=b.child(self.warning(tr("Showing matches from the first 10,000 entries. Type a full path to open other files.")))
        }
        if p.skipped > 0 {
            b = b.child(self.warning(tf!("Unreadable entries · {}", p.skipped)))
        }
        let owner = self.owner.clone();
        let list = gpui::uniform_list(
            ("directory", self.ws.panels.scan as usize),
            if p.pending { 0 } else { p.entries.len() },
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
                        let icon = div()
                            .flex_shrink_0()
                            .w(s.px(14.))
                            .h(s.px(12.))
                            .rounded(s.px(2.))
                            .border_1()
                            .border_color(color(s.p.muted))
                            .when(*dir, |v| {
                                v.bg(color(s.a.selected))
                                    .border_color(color(s.a.selected_fg))
                                    .relative()
                                    .child(
                                        div()
                                            .absolute()
                                            .top(s.px(-3.))
                                            .w(s.px(7.))
                                            .h(s.px(3.))
                                            .bg(color(s.a.selected_fg)),
                                    )
                            })
                            .when(!*dir, |v| {
                                v.w(s.px(11.))
                                    .h(s.px(15.))
                                    .bg(color(s.p.inset))
                                    .p(s.px(2.))
                                    .child(
                                        div()
                                            .h(s.px(5.))
                                            .border_y_1()
                                            .border_color(color(s.p.muted)),
                                    )
                            });
                        let owner = owner.clone();
                        let mut cell = row()
                            .id(("entry", i))
                            .debug_selector(|| format!("entry/{name}"))
                            .w_full()
                            .h(s.height())
                            .px(s.gap())
                            .gap(s.gap())
                            .child(icon)
                            .child(
                                label(if *dir {
                                    format!("{name}/")
                                } else {
                                    name.to_string()
                                })
                                .flex_1(),
                            )
                            .child(
                                label(if *dir {
                                    tr("Folder").into()
                                } else {
                                    path.extension()
                                        .unwrap_or_default()
                                        .to_string_lossy()
                                        .to_uppercase()
                                })
                                .font_family(mono())
                                .w(s.px(68.)),
                            );
                        if p.cursor == Some(i) {
                            cell = cell
                                .bg(color(s.a.selected))
                                .text_color(color(s.a.selected_fg))
                                .border_1()
                                .border_color(color(s.a.focus_ring))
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
        .track_scroll(&self.ws.panels.picker_list)
        .w_full()
        .h(s.px((self.panel_height() - 346.).max(76.)))
        .bg(color(s.p.sunken))
        .flex_shrink_0();
        b = b
            .child(list)
            .child(tr(if mode == Mode::Directory {
                "Folder path"
            } else {
                "File name or full path"
            }))
            .child(row().flex_shrink_0().child(if p.pending || p.raw {
                label(&p.filename)
            } else {
                self.field(Input::Path, &p.filename, 4096)
            }));
        if let Some(dest) = p.destination() {
            let full = dest.to_string_lossy();
            b = b.child(hint(
                row().id("picker-target").child(
                    label(settings::middle(
                        &full,
                        ((self.panel_width() - 60.) / 8.) as usize,
                    ))
                    .font_family(mono()),
                ),
                s,
                full.into_owned(),
            ));
        } else {
            b = b.child(self.warning(tr(
                "Press Enter to open the path or Escape to cancel navigation.",
            )))
        }
        if let Some(error) = &p.error {
            b = b.child(self.warning(tr(error)))
        }
        self.frame(
            tr(title),
            b,
            self.line()
                .child(self.btn("Cancel", true, Event::Respond(Response::Cancel)))
                .child(self.primary(
                    if mode != Mode::Directory && p.folder_selected() {
                        "Open"
                    } else if mode == Mode::Directory {
                        "Use this folder"
                    } else if mode.saving() {
                        "Save"
                    } else {
                        "Open"
                    },
                    !p.pending
                        && p.destination().is_some()
                        && (mode == Mode::Directory
                            || p.folder_selected()
                            || !p.filename.trim().is_empty()),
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
        assert!(folders.entries.iter().all(|(_, dir)| *dir));
        assert!(folders.entries.contains(&(path.join("src"), true)));
        let files = Picker::scan(Mode::Open, &root.join("../../examples/agent")).unwrap();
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
