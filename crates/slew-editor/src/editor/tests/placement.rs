use super::*;

#[test]
fn fresh_placements_apply_label_size_and_respect_each_gate_family_limit() {
    use slew_core::Parity;
    let mut project = Project::default();
    let child = project.add("child".into()).unwrap();
    for (font, inputs) in [(None, 2), (Some(24), 4), (Some(32), 32)] {
        let mut e: Editor = Editor::new(
            project.clone(),
            crate::Settings {
                default_font_size: font,
                default_gate_inputs: inputs,
                ..Default::default()
            },
        );
        let kinds = Gate::ALL
            .map(Kind::Gate)
            .into_iter()
            .chain(Parity::ALL.map(Kind::Parity))
            .chain([
                Kind::Joystick,
                Kind::Text,
                Kind::PlaRom,
                Kind::Pin,
                Kind::Subcircuit(child),
            ]);
        for (i, kind) in kinds.enumerate() {
            e.set_tool(Tool::Place(kind));
            e.place(Point::new(50 + i as i32 * 100, 50));
            let c = e.session.circuit.components.last().unwrap();
            let expected = match kind {
                Kind::Joystick => 12,
                Kind::PlaRom => font.unwrap_or(12),
                _ => font.unwrap_or(14),
            };
            assert_eq!(c.font.size, expected, "{kind:?}");
            match kind {
                Kind::Gate(g) if g.unary() => {
                    assert_eq!(
                        c.gate_options.inputs,
                        Component::new(kind, Point::ZERO).gate_options.inputs
                    );
                    assert_eq!(c.input_count(), 1);
                }
                Kind::Gate(_) => assert_eq!(c.gate_options.inputs, inputs.min(Gate::MAX_INPUTS)),
                Kind::Parity(_) => assert_eq!(c.parity.inputs, inputs),
                _ => {}
            }
        }
    }
}

#[test]
fn project_and_plugin_templates_stay_out_of_builtin_memory() {
    let mut project = Project::default();
    let child = project.add("child".into()).unwrap();
    let mut e: Editor = Editor::new(
        project,
        crate::Settings {
            remember_last_properties: true,
            ..Default::default()
        },
    );
    for kind in [Kind::Plugin, Kind::Subcircuit(child)] {
        e.set_tool(Tool::Place(kind));
        e.template.label = "transient".into();
        e.set_tool(Tool::Place(Kind::Pin));
        assert!(
            !e.remembered_templates()
                .unwrap()
                .iter()
                .any(|c| c.kind == kind)
        );
        e.set_tool(Tool::Place(kind));
        assert_ne!(e.template.label, "transient");
        if let Kind::Subcircuit(id) = kind {
            assert_eq!(
                e.template,
                e.session.project.instance(id, Point::ZERO).unwrap()
            );
        }
    }
}

#[test]
fn document_replacement_uses_incoming_template_memory_setting() {
    use crate::Settings;
    for old_enabled in [false, true] {
        for new_enabled in [false, true] {
            let settings = Settings {
                remember_last_properties: old_enabled,
                ..Default::default()
            };
            let incoming = Settings {
                remember_last_properties: new_enabled,
                ..settings.clone()
            };
            let mut editor: Editor = Editor::new(Project::default(), settings.clone());
            let mut project = Project::default();
            let id = project
                .main_circuit_mut()
                .circuit
                .add_component(Component::new(Kind::Pin, Point::new(100, 80)));
            editor.replace_document(project.clone(), incoming.clone());
            assert_eq!(
                editor.remembered_templates(),
                new_enabled.then_some([].as_slice()),
                "{old_enabled} -> {new_enabled}"
            );
            assert_eq!(editor.session.project, project);
            assert!(editor.session.selection.is_empty() && !editor.can_undo());
            assert_eq!(editor.tool, Tool::Select);
            assert!(editor.simulation.actions.is_empty());
            editor.set_tool(Tool::Place(Kind::Pin));
            editor.template.bits = 9;
            editor.set_tool(Tool::Place(Kind::Tunnel));
            editor.set_tool(Tool::Place(Kind::Pin));
            assert_eq!(editor.template.bits, if new_enabled { 9 } else { 1 });
            assert_eq!(editor.session.circuit.component(id).unwrap().bits, 1);

            let mut editor: Editor = Editor::new(Project::default(), settings);
            editor.set_tool(Tool::Place(Kind::Pin));
            editor.template.bits = 6;
            editor.set_tool(Tool::Place(Kind::Tunnel));
            editor.template.label = "current".into();
            editor.replace_document(project.clone(), incoming);
            editor.set_tool(Tool::Place(Kind::Tunnel));
            assert_eq!(
                editor.template.label,
                if new_enabled { "current" } else { "tunnel" }
            );
            editor.set_tool(Tool::Place(Kind::Pin));
            assert_eq!(
                editor.template.bits,
                if old_enabled && new_enabled { 6 } else { 1 }
            );
            assert_eq!(editor.session.project, project);
        }
    }
}

#[test]
fn supported_size_defaults_are_used_for_each_new_gate_template() {
    use slew_core::{
        GateSize::{Medium, Narrow, Wide},
        Parity,
    };
    for (default, not_size) in [(Narrow, Narrow), (Medium, Narrow), (Wide, Wide)] {
        let mut editor: Editor = Editor::new(
            Project::default(),
            crate::Settings {
                default_gate_size: default,
                ..Default::default()
            },
        );
        for gate in Gate::ALL {
            editor.set_tool(Tool::Place(Kind::Gate(gate)));
            let expected = match gate {
                Gate::Buffer => Narrow,
                Gate::Not => not_size,
                _ => default,
            };
            assert_eq!(
                editor.template.gate_options.size, expected,
                "{gate:?} / {default:?}"
            );
        }
        for parity in Parity::ALL {
            editor.set_tool(Tool::Place(Kind::Parity(parity)));
            assert_eq!(editor.template.parity.size, default);
        }
    }
}
