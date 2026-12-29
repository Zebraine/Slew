//! Menu descriptions shared by workbench shells.
use crate::{
    WorkspaceState, dialogs,
    workspace::{Action, Dialog, Zoom},
};
use slew_core::{Id, Kind};
use slew_editor::{
    DocumentView, FileAction, appearance, editor::Tool, i18n::tr, project::CircuitCommand,
    shortcuts::Command, simulation::frequency, tf, workspace::shortcuts::Commands,
};
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Trigger {
    Bar(usize),
    Tools,
    Simulation,
    Status,
    Rate,
    Project,
    Swatch(usize),
    Category,
    Property(usize),
    Setting(usize),
}
#[derive(Clone)]
pub struct Item {
    pub label: String,
    pub hint: String,
    pub enabled: bool,
    pub checked: bool,
    pub action: Action,
}
impl Item {
    pub fn new(label: impl Into<String>, action: Action) -> Self {
        Self {
            label: label.into(),
            action,
            enabled: true,
            checked: false,
            hint: String::new(),
        }
    }
    pub fn selected(mut self, on: bool) -> Self {
        self.checked = on;
        self
    }
    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }
    pub fn separator() -> Self {
        Self::new("", Action::Close).enabled(false)
    }
    fn caption(mut self, label: &str) -> Self {
        self.label = tr(label).into();
        self
    }
}
fn item(label: &str, action: Action) -> Item {
    Item::new(tr(label), action)
}
/// Build choices only when the menu opens. A document may have been authored
/// with a family that is unavailable on this machine.
pub fn font_items(
    current: &str,
    families: &[String],
    action: impl Fn(slew_editor::FontPreset) -> Action,
) -> Vec<Item> {
    use slew_editor::FontPreset;
    let default = current.eq_ignore_ascii_case("Dialog");
    let mut choices =
        vec![Item::new(tr("System default"), action(FontPreset::Dialog)).selected(default)];
    let mut found = default;
    for name in families {
        if FontPreset::valid_name(name) && !name.eq_ignore_ascii_case("Dialog") {
            let selected = name == current;
            found |= selected;
            choices.push(
                Item::new(name, action(FontPreset::Named(name.as_str().into()))).selected(selected),
            );
        }
    }
    if !found {
        choices.insert(
            1,
            Item::new(current, Action::Close)
                .selected(true)
                .enabled(false),
        );
    }
    choices
}

pub fn context_menu_items(m: &WorkspaceState, mac: bool) -> Vec<Item> {
    let mut menu = edit_menu(m, mac);
    if !m.editor.session.context.appearance_mode {
        if let Some(id) = m.editor.context_instance
            && let Some(c) = m.editor.session.circuit.component(id)
            && let Kind::Subcircuit(target) = c.kind
        {
            menu.insert(
                0,
                Item::new(tf!("View {}", c.interface.name), Action::Instance(id)),
            );
            menu.insert(
                1,
                item("Analyze Circuit…", Action::Dialog(Dialog::Analysis(target))),
            );
        }
        menu.push(command_item(m, Command::ToolRotate, mac));
        menu.push(Item::separator());
        menu.extend(view_menu(m, mac));
    }
    menu
}
pub fn command_item(m: &WorkspaceState, c: Command, mac: bool) -> Item {
    let mut i = item(c.label(), Action::Command(c)).enabled(Commands::command_enabled(
        &m.editor,
        &m.appearance,
        c,
    ));
    i.hint = m.settings.shortcuts.get(c).label(mac);
    i
}
pub fn edit_menu(m: &WorkspaceState, mac: bool) -> Vec<Item> {
    use Command::*;
    let c = |v| command_item(m, v, mac);
    if m.editor.session.context.appearance_mode {
        let a = &m.appearance;
        vec![
            c(AppearanceUndo),
            c(AppearanceRedo),
            Item::separator(),
            c(AppearanceCut),
            c(AppearanceCopy),
            c(AppearancePaste),
            c(AppearanceDuplicate),
            item("Delete", Action::Delete).enabled(a.has_selected_shape()),
            c(AppearanceSelectAll),
            Item::separator(),
            c(AppearanceRaise),
            c(AppearanceLower),
            c(AppearanceFront),
            c(AppearanceBack),
            item(
                "Add Vertex",
                Action::Artwork(appearance::Command::AddVertex),
            )
            .enabled(a.can_edit_vertex(&m.editor, false)),
            item(
                "Remove Vertex",
                Action::Artwork(appearance::Command::RemoveVertex),
            )
            .enabled(a.can_edit_vertex(&m.editor, true)),
        ]
    } else {
        vec![
            c(Undo),
            c(Redo),
            Item::separator(),
            c(Cut),
            c(Copy),
            c(Paste),
            c(Duplicate),
            item("Delete", Action::Delete).enabled(!m.editor.session.selection.is_empty()),
            c(SelectAll),
        ]
    }
}
pub fn view_menu(m: &WorkspaceState, mac: bool) -> Vec<Item> {
    vec![
        item("Zoom out", Action::Zoom(Zoom::Factor(1. / 1.1))),
        item("Zoom in", Action::Zoom(Zoom::Factor(1.1))),
        Item {
            hint: reset_chord(mac).into(),
            ..item("Reset canvas", Action::Zoom(Zoom::Reset))
        },
        item("Actual size · 100%", Action::Zoom(Zoom::Set(1.))),
        item("Fit to canvas", Action::Zoom(Zoom::Fit)),
        item("Show grid", Action::Grid).selected(m.settings.show_grid),
    ]
}
pub fn recent_items(m: &WorkspaceState) -> Vec<Item> {
    let mut recent = vec![];
    if m.recent.is_empty() {
        recent.push(item("No recent projects", Action::Close).enabled(false))
    }
    for (i, path) in m
        .recent
        .iter()
        .take(m.settings.workspace.recent_limit)
        .enumerate()
    {
        recent.push(Item::new(path, Action::File(FileAction::OpenRecent(i))))
    }
    recent
}

/// Keep a fitting path intact. Otherwise give the circuit name first claim on
/// the row and let the shell truncate the directory in the remaining space.
pub fn recent_label(
    path: &str,
    width: f32,
    measure: impl FnOnce(&str) -> f32,
) -> (&str, Option<&str>) {
    if measure(path) <= width {
        return (path, None);
    }
    let file = std::path::Path::new(path);
    let name = file.file_name().and_then(|s| s.to_str()).unwrap_or(path);
    let stem = match name.rsplit_once('.') {
        Some((stem, ext))
            if !stem.is_empty()
                && (ext.eq_ignore_ascii_case("lrs") || ext.eq_ignore_ascii_case("circ")) =>
        {
            stem
        }
        _ => name,
    };
    let directory = file
        .parent()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty());
    (stem, directory)
}

pub fn file_menu(m: &WorkspaceState, mac: bool) -> Vec<Item> {
    use Command::*;
    let mut recent = recent_items(m);
    recent.push(Item::separator());
    recent.push(
        item("Clear recent", Action::File(FileAction::ClearRecent)).enabled(!m.recent.is_empty()),
    );
    vec![
        command_item(m, New, mac),
        command_item(m, Open, mac),
        command_item(m, Save, mac),
        command_item(m, SaveAs, mac),
        item("Recent Projects", Action::Popup(recent)),
        Item::separator(),
        item("Export Image…", Action::File(FileAction::ExportImage)),
        item(
            "Export Portable Bundle…",
            Action::File(FileAction::ExportBundle),
        ),
        item(
            "Import Portable Bundle…",
            Action::File(FileAction::ImportBundle),
        ),
        Item::separator(),
        item("Settings", Action::Dialog(Dialog::Settings)),
        command_item(m, Exit, mac),
    ]
}
pub fn project_menu(m: &WorkspaceState, mac: bool, id: Id, context: bool) -> Vec<Item> {
    let e = &m.editor;
    let p = &e.session.project;
    let art = e.session.context.appearance_mode;
    let mut menu = vec![item(
        "Analyze Circuit…",
        Action::Dialog(Dialog::Analysis(id)),
    )];
    if context {
        menu.extend([
            item("Open circuit", Action::Open(id, false)),
            item("Edit appearance", Action::Open(id, true)),
            item(
                "Place instance",
                Action::Tool(Tool::Place(Kind::Subcircuit(id))),
            )
            .enabled(p.can_instantiate(e.session.context.active, id)),
        ])
    } else {
        menu.extend([
            Item::separator(),
            item(
                "Combinational Circuit Generator",
                Action::Dialog(Dialog::Generator),
            ),
            item(
                "Manage Libraries…",
                Action::File(FileAction::ManageLibraries),
            ),
            item("Load Wasm Plugin…", Action::File(FileAction::LoadPlugin)),
            item(
                "Load .circ Library…",
                Action::File(FileAction::ImportLibrary),
            ),
        ])
    }
    menu.extend([
        Item::separator(),
        command_item(m, Command::AddCircuit, mac),
        item(
            "Rename Circuit…",
            Action::Project(id, CircuitCommand::Rename),
        )
        .enabled(CircuitCommand::Rename.enabled(p, id)),
        item("Set as Main Circuit", Action::Main(id))
            .enabled(id != p.main && p.circuit(id).is_some_and(|d| !d.is_read_only())),
    ]);
    for (k, c) in [
        ("Move Circuit Up", CircuitCommand::Up),
        ("Move Circuit Down", CircuitCommand::Down),
        ("Remove Circuit…", CircuitCommand::Remove),
    ] {
        menu.push(item(k, Action::Project(id, c)).enabled(c.enabled(p, id)))
    }
    if !context {
        let mut toggle = command_item(m, Command::ToggleAppearance, mac).selected(art);
        toggle.action = Action::Mode(true);
        menu.extend([
            Item::separator(),
            command_item(m, Command::ReturnParent, mac),
            Item::separator(),
            item("Edit Circuit Layout", Action::Mode(false)).selected(!art),
            toggle,
            item("Revert to Default Appearance", Action::Revert)
                .enabled(e.session.circuit.appearance.is_some()),
            item("Project Options…", Action::Dialog(Dialog::ProjectOptions)),
        ]);
    }
    menu
}
pub fn rate_menu(m: &WorkspaceState) -> Vec<Item> {
    let mut menu = frequency::presets()
        .map(|rate| {
            Item::new(dialogs::frequency::preset(rate), Action::Rate(rate))
                .selected(rate == m.settings.tick_hz)
        })
        .collect::<Vec<_>>();
    menu.extend([Item::separator(), item("Custom…", Action::CustomRate)]);
    menu
}
pub fn simulation_menu(m: &WorkspaceState, mac: bool) -> Vec<Item> {
    use Command::*;
    let v = &m.editor.simulation.view;
    vec![
        command_item(m, Toggle, mac).caption(if v.enabled { "Pause" } else { "Run" }),
        command_item(m, Reset, mac),
        Item::separator(),
        command_item(m, Tick, mac),
        command_item(m, AutomaticTicks, mac).selected(v.automatic_ticks),
        item("Tick frequency", Action::Popup(rate_menu(m))),
    ]
}
pub fn menu_items(
    m: &WorkspaceState,
    document: &DocumentView,
    mac: bool,
    trigger: Trigger,
) -> Vec<Item> {
    match trigger {
        Trigger::Bar(0) => file_menu(m, mac),
        Trigger::Bar(1) => edit_menu(m, mac),
        Trigger::Bar(2) => project_menu(m, mac, m.editor.session.context.active, false),
        Trigger::Bar(3) | Trigger::Simulation => simulation_menu(m, mac),
        Trigger::Bar(4) => view_menu(m, mac),
        Trigger::Bar(5) => window_menu(document),
        Trigger::Bar(6) => help_menu(),
        Trigger::Rate => rate_menu(m),
        Trigger::Status => {
            let mut menu = simulation_menu(m, mac);
            menu.insert(
                0,
                Item::new(m.editor.simulation.view.status(), Action::Close).enabled(false),
            );
            menu
        }
        _ => Vec::new(),
    }
}
pub fn reset_chord(mac: bool) -> &'static str {
    if mac { "Cmd+0" } else { "Ctrl+0" }
}

pub fn window_menu(document: &DocumentView) -> Vec<Item> {
    vec![
        item("Minimize", Action::Minimize),
        item("Maximize / Restore", Action::Maximize),
        item("Close", Action::File(FileAction::Close)),
        Item::separator(),
        Item::new(document.label(), Action::Close)
            .enabled(false)
            .selected(true),
    ]
}
pub fn help_menu() -> Vec<Item> {
    vec![item("About Slew", Action::About)]
}

pub fn menu_bar_labels() -> [&'static str; 7] {
    [
        "File", "Edit", "Project", "Simulate", "View", "Window", "Help",
    ]
    .map(tr)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_labels_only_split_when_the_measured_path_overflows() {
        let width = |s: &str| s.chars().map(|c| if c.is_ascii() { 1. } else { 2. }).sum();
        for (path, stem, parent) in [
            ("a.b.LrS", "a.b", None),
            (
                "/data/designs/version.2.lrs",
                "version.2",
                Some("/data/designs"),
            ),
            ("工程/实验/全加器.CiRc", "全加器", Some("工程/实验")),
            ("work/board.circ.bak", "board.circ.bak", Some("work")),
        ] {
            let exact = width(path);
            assert_eq!(recent_label(path, exact, width), (path, None));
            assert_eq!(recent_label(path, exact - 1., width), (stem, parent));
        }
    }

    #[test]
    fn menus_track_document_selection_and_editor_mode() {
        let mut m = WorkspaceState::default();
        let doc = DocumentView::default();
        assert_eq!(menu_bar_labels().len(), 7);
        assert!(
            menu_items(&m, &doc, false, Trigger::Bar(5))
                .last()
                .unwrap()
                .checked
        );
        m.recent = vec!["one.lrs".into(), "two.lrs".into()];
        m.settings.workspace.recent_limit = 1;
        let items = file_menu(&m, false);
        let Action::Popup(recent) = &items[4].action else {
            panic!()
        };
        assert_eq!(recent.len(), 3);
        assert!(matches!(
            recent[0].action,
            Action::File(FileAction::OpenRecent(0))
        ));
        assert!(recent[2].enabled);
        let id = m.editor.session.context.active;
        let project = project_menu(&m, false, id, false);
        assert!(
            project
                .iter()
                .any(|i| matches!(i.action,Action::Main(target) if target==id) && !i.enabled)
        );
        assert!(
            project
                .iter()
                .any(|i| matches!(i.action, Action::Dialog(Dialog::ProjectOptions)))
        );
        assert!(
            edit_menu(&m, false)
                .iter()
                .any(|i| matches!(i.action, Action::Delete) && !i.enabled)
        );
        assert!(
            context_menu_items(&m, false)
                .iter()
                .any(|i| matches!(i.action, Action::Grid))
        );
        m.editor.session.context.appearance_mode = true;
        assert!(matches!(
            edit_menu(&m, false)[0].action,
            Action::Command(Command::AppearanceUndo)
        ));
        assert!(
            !context_menu_items(&m, false)
                .iter()
                .any(|i| matches!(i.action, Action::Grid))
        );
    }
    #[test]
    fn grid_chords_and_tick_state_follow_the_live_workspace() {
        let mut m = WorkspaceState::default();
        m.settings.show_grid = false;
        let view = view_menu(&m, true);
        assert_eq!(view[2].hint, "Cmd+0");
        assert!(!view[5].checked);
        m.apply_action(view[5].action.clone());
        assert!(view_menu(&m, false)[5].checked);
        m.editor.simulation.view.automatic_ticks = true;
        let items = simulation_menu(&m, false);
        assert!(items[4].checked);
        let Action::Popup(rates) = &items[5].action else {
            panic!()
        };
        assert!(
            rates.iter().all(|item| item.checked
                == matches!(item.action,Action::Rate(n) if n==m.settings.tick_hz))
        );
        assert!(matches!(rates.last().unwrap().action, Action::CustomRate));
        let unlimited = frequency::PRESETS.len();
        assert_eq!(rates[unlimited].label, "Unlimited");
        assert!(rates[unlimited + 1].label.is_empty());
        m.apply_action(rates[unlimited].action.clone());
        assert!(m.settings.tick_hz.is_unlimited());
        let menu = rate_menu(&m);
        assert!(menu[unlimited].checked);
        assert_eq!(menu.iter().filter(|item| item.checked).count(), 1);
    }
}
