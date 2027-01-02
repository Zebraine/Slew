use crate::{Document, parse_native, serialize_native, validate_component};
use slew_core::{Component, Kind, Point};

fn project() -> Document {
    let mut p = Document::default();
    let child = p.add("child".into()).unwrap();
    let instance = p.instance(child, Point::new(120, 80)).unwrap();
    let c = &mut p.main_circuit_mut().circuit;
    c.add_component(Component::new(Kind::Pin, Point::ZERO));
    c.add_component(instance);
    c.add_wire(Point::ZERO, Point::new(50, 0)).unwrap();
    crate::native::IdentityAssignments::default()
        .complete(&mut p)
        .unwrap();
    p
}

#[test]
fn ids_survive_codec_on_builtin_instance_wire_and_definition() {
    let mut p = project();
    for c in &p.main_circuit().circuit.components {
        validate_component(c, &p).unwrap();
    }
    let bytes = serialize_native(&p).unwrap();
    let reopened = parse_native(&bytes).unwrap();
    assert_eq!(serialize_native(&reopened).unwrap(), bytes);
    let top = &mut p.main_circuit_mut().circuit;
    let duplicate = top.agent_ids.items[&top.components[0].id];
    top.agent_ids.items.insert(top.components[1].id, duplicate);
    assert!(serialize_native(&p).is_err());
}

#[test]
fn normalization_keeps_an_existing_wire_tag_when_an_extension_supplies_the_numeric_id() {
    let mut doc = project();
    let c = &mut doc.main_circuit_mut().circuit;
    let original = c.wires[0];
    let tag = c.agent_ids.items[&original.id];
    c.remove(&std::collections::BTreeSet::from([c.components[0].id]));
    c.add_wire(Point::new(-20, 0), original.a).unwrap();
    c.normalize_wires();
    assert_eq!(c.wires.len(), 1);
    assert_ne!(c.wires[0].id, original.id);
    assert_eq!(c.agent_ids.items[&c.wires[0].id], tag);
    let reopened = parse_native(&serialize_native(&doc).unwrap()).unwrap();
    let c = &reopened.main_circuit().circuit;
    assert_eq!(c.agent_ids.items[&c.wires[0].id], tag);
}
