use super::{Action, WorkspaceState};
use crate::{
    dialogs::frequency::rate,
    inspector::{Form, Value},
};
use slew_core::Id;
use slew_editor::{
    SimulationAction, appearance,
    project::{CircuitCommand, NameDialog},
    shortcuts::Command,
    workspace::shortcuts::Commands,
};
#[derive(PartialEq, Debug)]
pub enum Layer {
    Host,
    Popup,
    Modal,
    Panel,
}
pub fn top_layer(blocked: bool, popup: bool, modal: bool, panel: bool) -> Option<Layer> {
    [
        (blocked, Layer::Host),
        (popup, Layer::Popup),
        (modal, Layer::Modal),
        (panel, Layer::Panel),
    ]
    .into_iter()
    .find_map(|(on, layer)| on.then_some(layer))
}
pub enum Modal {
    Color(usize, Vec<u8>, Vec<u8>),
    Package(bool),
    Name(NameDialog),
    Remove(Id),
    Rate(String),
    About,
    Error(String),
}
pub fn parse_color(text: &str, len: usize) -> Option<Vec<u8>> {
    let raw = text.trim().strip_prefix('#').unwrap_or(text.trim());
    if raw.len() != len * 2 || !raw.is_ascii() {
        return None;
    }
    raw.as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| u8::from_str_radix(std::str::from_utf8(p).ok()?, 16).ok())
        .collect()
}

impl Modal {
    pub fn accept(&mut self, m: &mut WorkspaceState) -> bool {
        match self {
            Modal::Package(generate) => {
                if *generate {
                    m.appearance.generate_package(&mut m.editor)
                } else {
                    m.appearance.revert(&mut m.editor)
                }
                m.editor.sync_after_frame();
                true
            }
            Modal::Color(slot, _, bytes) => {
                Form::apply(m, *slot, Value::Color(bytes.clone()), false);
                true
            }
            Modal::Rate(n) => {
                if let Some(rate) = rate(n) {
                    m.editor
                        .simulation
                        .set_tick_rate(&mut m.settings.tick_hz, rate);
                    true
                } else {
                    false
                }
            }
            Modal::Name(n) => n.apply(&mut m.editor),
            Modal::Remove(id) => {
                if m.editor.session.project.can_remove(*id)
                    && let Err(err) =
                        m.editor
                            .edit_project_at(*id, CircuitCommand::Remove, String::new())
                {
                    m.editor.project_error = Some(err)
                }
                true
            }
            _ => true,
        }
    }
}
impl WorkspaceState {
    /// Apply a model action. Shells use [super::dispatch_action] to route
    /// window and widget actions and collect any clipboard marker as well.
    pub fn apply_action(&mut self, a: Action) -> Option<Modal> {
        let m = self;
        let mut modal = None;
        let ctx = &m.editor.session.context;
        match a {
            Action::Visibility(id, visibility) => {
                m.commands().finish_edit();
                if let Some(def) = m.editor.session.project.circuit(id) {
                    if def.is_read_only() {
                        m.editor.project_error = Some(slew_editor::libraries::READ_ONLY.into());
                    } else if def.visibility != visibility {
                        let before = m.editor.snapshot();
                        m.editor.session.project.circuit_mut(id).unwrap().visibility = visibility;
                        m.editor.record(before);
                    }
                }
            }
            Action::Detach(id) => {
                m.commands().finish_edit();
                if let Err(error) = m.editor.detach_library_circuit(id) {
                    m.editor.project_error = Some(error);
                }
            }
            Action::Project(id, cmd) => {
                m.commands().finish_edit();
                if m.editor
                    .session
                    .project
                    .circuit(id)
                    .is_some_and(|c| c.is_read_only())
                {
                    m.editor.project_error = Some(slew_editor::libraries::READ_ONLY.into());
                } else if m.editor.session.project.circuit(id).is_some()
                    && cmd.enabled(&m.editor.session.project, id)
                {
                    match cmd {
                        CircuitCommand::Rename | CircuitCommand::Add => {
                            modal = Some(Modal::Name(NameDialog::new(
                                matches!(cmd, CircuitCommand::Rename),
                                &m.editor.session.project.circuit(id).unwrap().name,
                            )))
                        }
                        CircuitCommand::Remove => modal = Some(Modal::Remove(id)),
                        _ => {
                            if let Err(err) = m.editor.edit_project_at(id, cmd, String::new()) {
                                m.editor.project_error = Some(err)
                            }
                        }
                    }
                }
            }
            Action::Command(c) => {
                if Commands::command_enabled(&m.editor, &m.appearance, c) {
                    m.commands().run_command(c)
                }
            }
            Action::File(f) => m.file_actions.push(f),
            Action::Sim(s) => m.editor.simulation.actions.push(s),
            Action::Grid => m.settings.show_grid = !m.settings.show_grid,
            Action::WireOverlappingPorts => {
                m.settings.wire_overlapping_ports = !m.settings.wire_overlapping_ports;
                m.editor.wire_overlapping_ports = m.settings.wire_overlapping_ports;
            }
            Action::ToggleBaseVisibility(kind) => {
                let visible = !m.editor.base_visibility.shows(kind);
                m.editor.set_base_visibility(kind, visible);
                // A display toggle never publishes an in-progress working copy.
                return None;
            }
            Action::Mode(art) => {
                if ctx.appearance_mode != art {
                    m.commands().run_command(Command::ToggleAppearance)
                }
            }
            Action::Rate(rate) => m
                .editor
                .simulation
                .set_tick_rate(&mut m.settings.tick_hz, rate),
            Action::Main(id) => m.editor.set_main_circuit(id),
            Action::Open(id, art) => {
                m.commands().finish_edit();
                m.editor.switch_circuit(id);
                m.editor.session.context.appearance_mode = art
            }
            Action::Ancestor(depth) => {
                for _ in depth..ctx.path.len() {
                    m.editor.leave_instance()
                }
            }
            Action::Instance(id) => m.editor.enter_instance(id),
            Action::Delete => {
                if ctx.appearance_mode {
                    m.appearance
                        .command(&mut m.editor, appearance::Command::Delete)
                } else {
                    m.editor.delete()
                }
            }
            Action::Issue(ids) => {
                if m.editor.bounds_for(&ids).is_some() {
                    m.appearance.leave(&mut m.editor);
                    m.editor.session.selection = ids;
                }
            }
            Action::Tool(t) => {
                m.editor.session.context.appearance_mode = false;
                m.editor.set_tool(t)
            }
            Action::Plugin(l, i) => {
                if let Some(lib) = m.libraries.get(l)
                    && let Some(p) = lib.manifest.components().into_iter().nth(i)
                {
                    m.editor.session.context.appearance_mode = false;
                    m.editor.set_plugin_tool(p)
                }
            }
            Action::Invoke(id, action) => {
                let sim = &mut m.editor.simulation;
                if !sim.view.plugin_errors.contains_key(&id) {
                    let argument = sim
                        .plugin_arguments
                        .get(&(id, action.clone()))
                        .cloned()
                        .unwrap_or_default();
                    sim.actions.push(SimulationAction::PluginAction {
                        id,
                        action,
                        argument,
                    })
                }
            }
            Action::Artwork(cmd) => m.appearance.command(&mut m.editor, cmd),
            Action::Draw(t) => m.appearance.set_tool(&mut m.editor, t),
            Action::Snap => m.appearance.snap = !m.appearance.snap,
            Action::Vertex(id, i) => m.appearance.vertex = Some((id, i)),
            Action::Target(t) => m.appearance.select_target(&mut m.editor, t),
            Action::Property(i, v) => Form::apply(m, i, v, false),
            _ => return None,
        }
        m.editor.sync_after_frame();
        m.refresh_focus();
        modal
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn base_visibility_is_localized_workbench_state_only() {
        use slew_core::{Component, Kind, Point, Project};
        use slew_editor::{Language, i18n::with_language, tf};
        let mut project = Project::default();
        let circuit = &mut project.main_circuit_mut().circuit;
        let kinds = [Kind::Text, Kind::Frame, Kind::Callout];
        let ids = kinds.map(|kind| circuit.add_component(Component::new(kind, Point::ZERO)));
        let mut m = WorkspaceState::new(project, Default::default());
        let original = m.editor.session.project.clone();
        let revision = m.editor.session.revision();
        let geometry = m.editor.session.circuit_revision();
        let settings = m.settings.clone();
        for (kind, id) in kinds.into_iter().zip(ids) {
            m.editor.select_all();
            for visible in [false, true] {
                m.apply_action(Action::ToggleBaseVisibility(kind));
                assert_eq!(m.editor.base_visibility.shows(kind), visible);
                assert_eq!(
                    m.editor.session.selection,
                    ids.into_iter().filter(|&other| other != id).collect()
                );
                assert_eq!(m.editor.session.project, original);
                assert_eq!(m.editor.session.revision(), revision);
                assert_eq!(m.editor.session.circuit_revision(), geometry);
                assert_eq!(m.settings, settings);
                assert!(!m.editor.can_undo() && !m.editor.can_redo());
            }
        }
        for (language, expected) in [
            (Language::English, "Show T on canvas"),
            (Language::SimplifiedChinese, "在画布上显示T"),
        ] {
            assert_eq!(
                with_language(language, || tf!("Show {} on canvas", "T")),
                expected
            );
        }
    }

    #[test]
    fn host_then_popup_then_modal_then_panel_own_key_dispatch() {
        assert_eq!(top_layer(true, true, true, true), Some(Layer::Host));
        assert_eq!(top_layer(false, true, true, true), Some(Layer::Popup));
        assert_eq!(top_layer(false, true, false, true), Some(Layer::Popup));
        assert_eq!(top_layer(false, false, true, true), Some(Layer::Modal));
        assert_eq!(top_layer(false, false, false, true), Some(Layer::Panel));
    }
    #[test]
    fn color_and_frequency_validation_respect_channel_count_and_limits() {
        assert_eq!(parse_color("#12aB3499", 4), Some(vec![18, 171, 52, 153]));
        assert_eq!(parse_color("000000", 4), None);
        assert_eq!(parse_color("zzFF00", 3), None);
        assert_eq!(parse_color("颜色", 3), None);
        assert_eq!(rate("0"), Some(slew_editor::TickHz::UNLIMITED));
        assert_eq!(rate(" 1 "), slew_editor::TickHz::new(1));
        for invalid in ["-1", "1.5", "", "invalid"] {
            assert_eq!(rate(invalid), None);
        }
        assert!(rate(&slew_editor::MAX_TICK_HZ.to_string()).is_some());
        assert_eq!(rate(&(slew_editor::MAX_TICK_HZ + 1).to_string()), None);
    }

    #[test]
    fn custom_rate_zero_selects_unlimited() {
        let mut m = WorkspaceState::default();
        assert!(Modal::Rate("0".into()).accept(&mut m));
        assert!(m.settings.tick_hz.is_unlimited());
        assert_eq!(
            m.editor.simulation.actions,
            [SimulationAction::SetTickRate(
                slew_editor::TickHz::UNLIMITED
            )]
        );
    }
}
