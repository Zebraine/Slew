use super::*;
use slew_core::{Component, Project};

#[test]
fn w4_missing_custom_binding_is_invalid_even_when_interface_omits_the_pin() {
    let mut project = Project::default();
    let def = project.main_circuit_mut();
    let pin = def
        .circuit
        .add_component(Component::new(Kind::Pin, Point::ZERO));
    let mut art = def.editable_appearance();
    art.ports.clear();
    def.circuit.appearance = Some(art);
    let interface = def.interface();
    assert!(interface.ports.is_empty());
    let err = describe(def, &interface, true).unwrap_err();
    assert_eq!(err.code, "invalid_project");
    assert_eq!(err.details["field_path"], "appearance.ports");
    assert_eq!(err.details["missing_pins"], json!([pin]));
}
