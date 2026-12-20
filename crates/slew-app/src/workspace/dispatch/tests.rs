use super::*;
use crate::{
    dialogs::{Event, HostDialog, PreferenceRequest, Response},
    workspace::LayoutTab,
};
use slew_core::{Kind, Point};
use slew_editor::{
    FileAction, SimulationAction, TickHz, appearance,
    editor::{CLIPBOARD_MARKER, Tool},
    shortcuts::Command,
};

#[derive(Default)]
struct Shell {
    model: WorkspaceState,
    layout: WorkspaceLayout,
    navigation: Navigation,
    modal: Option<Modal>,
    collapsed: BTreeSet<usize>,
    host_blocked: bool,
    loading: bool,
    cancel_load: bool,
}

impl Shell {
    fn act(&mut self, action: Action) -> ActionEffect {
        dispatch_action(
            ActionContext {
                model: &mut self.model,
                layout: &mut self.layout,
                navigation: &mut self.navigation,
                modal: &mut self.modal,
                collapsed: &mut self.collapsed,
                host_blocked: self.host_blocked,
                loading: self.loading,
                cancel_load: &mut self.cancel_load,
            },
            action,
        )
    }

    fn apply(&mut self, action: Action) {
        assert!(matches!(
            self.act(action),
            ActionEffect::Applied {
                clipboard: None,
                modal: None
            }
        ));
    }

    fn place_pin(&mut self) {
        self.model.editor.set_tool(Tool::Place(Kind::Pin));
        self.model.editor.place(Point::ZERO);
    }
}

#[test]
fn drain_takes_all_channels_once_in_queue_order_and_retains_analysis_owner() {
    let mut s = Shell::default();
    s.place_pin();
    let root = s.model.editor.session.project.main;
    let mut panels = DialogState::default();
    assert!(panels.open_page(&mut s.model, Dialog::Analysis(root), false));
    let files = [FileAction::Save, FileAction::OpenRecent(3)];
    let simulation = [SimulationAction::Reset, SimulationAction::Tick];
    let dialogs = [Dialog::Settings, Dialog::Analysis(root)];
    let preferences = [
        PreferenceRequest::ResetLayout,
        PreferenceRequest::UndoLayout,
    ];
    s.model.file_actions.extend(files);
    s.model.editor.simulation.actions.extend(simulation.clone());
    let mut pending = dialogs.to_vec();
    panels.responses.extend([
        (HostDialog::Unsaved, Response::Cancel),
        (HostDialog::Unsaved, Response::Save),
    ]);
    panels.preferences.extend(preferences);
    let mut cancel = true;
    let first = drain_requests(&mut s.model, &mut panels, &mut pending, &mut cancel);
    assert!(first.cancel_load && !cancel);
    assert_eq!(first.files, files);
    assert_eq!(first.simulation, simulation);
    assert_eq!(first.dialogs, dialogs);
    let analysis = first.analysis.unwrap();
    assert_eq!(analysis.root, root);
    assert_eq!(*analysis.project, s.model.editor.session.project);
    assert!(panels.analysis.analysis_pending(analysis.serial));
    assert!(matches!(
        first.responses.as_slice(),
        [
            (HostDialog::Unsaved, Response::Cancel),
            (HostDialog::Unsaved, Response::Save)
        ]
    ));
    assert_eq!(first.preferences, preferences);

    let next = drain_requests(&mut s.model, &mut panels, &mut pending, &mut cancel);
    assert!(!next.cancel_load && next.files.is_empty() && next.simulation.is_empty());
    assert!(next.dialogs.is_empty() && next.analysis.is_none());
    assert!(next.responses.is_empty() && next.preferences.is_empty());
    assert!(!analysis.cancelled());
    panels.reset();
    assert!(analysis.cancelled());
}

#[test]
fn host_guard_precedes_cancellation_popup_and_model_actions() {
    let mut s = Shell {
        host_blocked: true,
        loading: true,
        ..Default::default()
    };
    for action in [
        Action::CancelLoad,
        Action::Popup(vec![]),
        Action::File(FileAction::Open),
        Action::Section(1),
    ] {
        let effect = s.act(action);
        assert!(matches!(effect, ActionEffect::Ignored));
        assert!(!effect.dismisses_popup());
    }
    assert!(!s.cancel_load && s.model.file_actions.is_empty() && s.collapsed.is_empty());
    s.host_blocked = false;
    assert!(matches!(
        s.act(Action::CancelLoad),
        ActionEffect::CancelLoad
    ));
    assert!(s.cancel_load);
    s.loading = false;
    assert!(!s.act(Action::CancelLoad).dismisses_popup());
    assert!(!s.cancel_load);
}

#[test]
fn popup_stack_survives_menu_navigation_and_closes_for_panel_events() {
    let mut s = Shell::default();
    for trigger in [None, Some(Trigger::Rate)] {
        let items = vec![Item::new("Custom", Action::CustomRate)];
        let effect = s.act(match trigger {
            Some(id) => Action::Menu(id, items),
            None => Action::Popup(items),
        });
        assert!(!effect.dismisses_popup());
        let ActionEffect::OpenPopup {
            trigger: actual,
            items,
        } = effect
        else {
            panic!()
        };
        assert_eq!(actual, trigger);
        assert_eq!(items[0].label, "Custom");
        assert!(matches!(items[0].action, Action::CustomRate));
    }
    let row = s.act(Action::MenuRow(2, 5));
    assert!(!row.dismisses_popup());
    assert!(matches!(
        row,
        ActionEffect::ActivateMenuRow { depth: 2, index: 5 }
    ));
    let panel = s.act(Action::Panel(Event::Shift(3, true)));
    assert!(panel.dismisses_popup());
    assert!(matches!(
        panel,
        ActionEffect::PanelEvent(Event::Shift(3, true))
    ));
    assert!(matches!(
        s.act(Action::Dialog(Dialog::Generator)),
        ActionEffect::OpenDialog(Dialog::Generator)
    ));
    assert!(matches!(s.act(Action::Close), ActionEffect::CloseOverlay));
    assert!(matches!(s.act(Action::Accept), ActionEffect::AcceptModal));
}

#[test]
fn modal_effects_preserve_color_draft_and_package_direction() {
    let mut s = Shell::default();
    assert!(matches!(
        s.act(Action::About),
        ActionEffect::ShowModal(Modal::About)
    ));
    for (action, generate) in [(Action::Generate, true), (Action::Revert, false)] {
        assert!(
            matches!(s.act(action), ActionEffect::ShowModal(Modal::Package(actual)) if actual == generate)
        );
    }
    let ActionEffect::ShowModal(Modal::Color(3, original, mut draft)) =
        s.act(Action::PickColor(3, vec![1, 2, 3, 4]))
    else {
        panic!()
    };
    assert_eq!(original, draft);
    draft[0] = 5;
    assert_eq!(original, [1, 2, 3, 4]);
}

#[test]
fn rate_selection_edits_an_open_draft_or_applies_to_the_model() {
    let mut s = Shell::default();
    let before = s.model.settings.tick_hz;
    let rate = TickHz::new(37).unwrap();
    let ActionEffect::ShowModal(Modal::Rate(text)) = s.act(Action::CustomRate) else {
        panic!()
    };
    assert_eq!(text, before.get().to_string());
    s.modal = Some(Modal::Rate(text));
    assert!(matches!(
        s.act(Action::Rate(rate)),
        ActionEffect::FocusModal
    ));
    assert!(matches!(&s.modal, Some(Modal::Rate(text)) if text == "37"));
    assert_eq!(s.model.settings.tick_hz, before);
    assert!(s.model.editor.simulation.actions.is_empty());
    s.modal = None;
    s.apply(Action::Rate(rate));
    assert_eq!(s.model.settings.tick_hz, rate);
    assert_eq!(
        s.model.editor.simulation.actions,
        [SimulationAction::SetTickRate(37)]
    );
}

#[test]
fn sidebar_actions_keep_tab_search_and_fold_state_consistent() {
    let mut s = Shell::default();
    for action in [
        Action::Section(1),
        Action::Tab(LayoutTab::Components),
        Action::Clear,
        Action::Group("gates".into()),
        Action::Issues,
    ] {
        assert!(action.sidebar_only());
    }
    assert!(!Action::Grid.sidebar_only());
    s.navigation.set_query(LayoutTab::Circuits, "main".into());
    s.navigation.set_query(LayoutTab::Components, "pin".into());
    s.navigation.focused = Some(2);
    s.apply(Action::Tab(LayoutTab::Components));
    assert_eq!(s.layout.tab, LayoutTab::Components);
    assert_eq!(s.navigation.focused, None);
    s.apply(Action::Group("search/gates".into()));
    s.apply(Action::Group("gates".into()));
    s.apply(Action::Clear);
    assert_eq!(s.navigation.query(LayoutTab::Circuits), "main");
    assert!(s.navigation.query(LayoutTab::Components).is_empty());
    assert_eq!(s.navigation.toggled, BTreeSet::from(["gates".into()]));
    s.apply(Action::Group("gates".into()));
    assert!(s.navigation.toggled.is_empty());
    s.apply(Action::Section(1));
    s.apply(Action::Section(4));
    assert!(matches!(s.act(Action::Issues), ActionEffect::RevealIssues));
    assert_eq!(s.collapsed, BTreeSet::from([1]));
    s.apply(Action::Section(1));
    assert!(s.collapsed.is_empty());
}

#[test]
fn window_zoom_and_inline_rename_are_host_effects() {
    let mut s = Shell::default();
    assert!(matches!(
        s.act(Action::Minimize),
        ActionEffect::MinimizeWindow
    ));
    assert!(matches!(
        s.act(Action::Maximize),
        ActionEffect::MaximizeWindow
    ));
    let zoom = Zoom::Factor(1.25);
    assert!(matches!(s.act(Action::Zoom(zoom)), ActionEffect::Zoom(z) if z == zoom));
    assert!(matches!(
        s.act(Action::Project(42, CircuitCommand::Rename)),
        ActionEffect::RenameCircuit(42)
    ));
    let root = s.model.editor.session.project.main;
    assert!(matches!(
        s.act(Action::Project(root, CircuitCommand::Add)),
        ActionEffect::Applied {
            modal: Some(Modal::Name(_)),
            clipboard: None
        }
    ));
}

#[test]
fn model_actions_publish_circuit_and_appearance_clipboards_once() {
    let mut s = Shell::default();
    s.place_pin();
    let effect = s.act(Action::Command(Command::Copy));
    assert!(
        matches!(effect, ActionEffect::Applied { clipboard: Some(marker), modal: None } if marker == CLIPBOARD_MARKER)
    );
    assert!(s.model.editor.take_clipboard().is_none());

    s.apply(Action::Mode(true));
    s.apply(Action::Artwork(appearance::Command::All));
    let effect = s.act(Action::Artwork(appearance::Command::Copy));
    assert!(
        matches!(effect, ActionEffect::Applied { clipboard: Some(marker), modal: None } if marker.contains("appearance"))
    );
    assert!(s.model.appearance.take_clipboard().is_none());
    s.apply(Action::File(FileAction::SaveAs));
    assert_eq!(s.model.file_actions, [FileAction::SaveAs]);
}
