use super::*;
use crate::{Component, Facing, Point};

fn source(id: &str) -> CircuitLibrarySource {
    CircuitLibrarySource {
        id: id.into(),
        name: "Library".into(),
        path: "../source.lrs".into(),
        fallback: r"C:\lib\source.lrs".into(),
        content_sha256: "af".repeat(32),
    }
}

fn snapshot(project: &mut Project, library: &str, transitive: bool) -> Id {
    let id = project
        .add(format!("snapshot {}", project.circuits.len()))
        .unwrap();
    let d = project.circuit_mut(id).unwrap();
    d.library_origin = Some(CircuitOrigin {
        library_id: library.into(),
        source_circuit_agent_id: AgentIdKind::Circuit.encode(id.into()),
        interface_hash: d.interface_fingerprint(),
        pin_map: BTreeMap::new(),
        transitive,
    });
    id
}

#[test]
fn library_records_are_unique_bounded_and_part_of_document_equality() {
    let mut p = Project::default();
    assert!(!p.uses_v2_features());
    assert!(p.main_circuit().is_exported());
    p.main_circuit_mut().visibility = CircuitVisibility::Private;
    assert!(p.uses_v2_features());
    assert!(!p.main_circuit().is_exported());
    p.main_circuit_mut().visibility = CircuitVisibility::Public;
    p.circuit_libraries.push(source("a"));
    assert!(p.uses_v2_features());
    assert_ne!(p, Project::default());
    p.validate().unwrap();
    p.circuit_libraries.push(source("a"));
    assert!(p.validate().is_err());
    p.circuit_libraries = (0..64).map(|i| source(&i.to_string())).collect();
    p.validate().unwrap();
    p.circuit_libraries.push(source("extra"));
    let mut context = ValidationContext::default();
    assert!(p.validate_with(&mut context).is_err());
    assert_eq!(context.budget, Some((65, 64)));

    assert!(source(&"文".repeat(128)).validate().is_ok());
    for id in ["", " ", "bad\n", &"文".repeat(129)] {
        assert!(source(id).validate().is_err());
    }
    for change in [
        |s: &mut CircuitLibrarySource| s.name.clear(),
        |s: &mut CircuitLibrarySource| s.path = "/absolute".into(),
        |s: &mut CircuitLibrarySource| s.path = "a".repeat(1025),
        |s: &mut CircuitLibrarySource| s.fallback = "relative".into(),
        |s: &mut CircuitLibrarySource| s.fallback = "/bad\0".into(),
        |s: &mut CircuitLibrarySource| s.content_sha256 = "A".repeat(64),
        |s: &mut CircuitLibrarySource| s.content_sha256.truncate(63),
    ] {
        let mut s = source("a");
        change(&mut s);
        assert!(s.validate().is_err());
    }
}

#[test]
fn only_local_or_same_library_owners_can_use_internal_snapshots() {
    let mut p = Project::default();
    p.circuit_libraries = vec![source("a"), source("b")];
    let helper = snapshot(&mut p, "a", true);
    let public = snapshot(&mut p, "a", false);
    let foreign = snapshot(&mut p, "b", false);
    assert!(!p.can_remove(p.main));
    assert!(p.circuit(helper).unwrap().is_transitive());
    assert!(!p.circuit(helper).unwrap().is_exported());
    assert!(p.circuit(public).unwrap().is_read_only());
    assert!(p.circuit(public).unwrap().is_exported());
    let other = p.add("other".into()).unwrap();
    p.remove(p.main).unwrap();
    assert_eq!(p.main, other);
    for owner in [other, public, foreign] {
        assert_eq!(p.can_instantiate(owner, helper), owner != foreign);
        let instance = p.instance(helper, Point::ZERO).unwrap();
        p.circuit_mut(owner)
            .unwrap()
            .circuit
            .add_component(instance);
        assert_eq!(p.validate().is_ok(), owner != foreign);
    }
}

#[test]
fn fingerprint_tracks_external_geometry_and_upstream_pin_signatures() {
    let mut p = Project::default();
    let d = p.main_circuit_mut();
    assert_eq!(
        d.interface_fingerprint(),
        "6e91152208659b3fed07baf866d24824"
    );
    for y in [0, 30] {
        let pin = d
            .circuit
            .add_component(Component::new(Kind::Pin, Point::new(0, y)));
        d.circuit.agent_ids.items.insert(pin, pin.into());
    }
    let default = d.interface_fingerprint();
    d.circuit.components.reverse();
    assert_eq!(d.interface_fingerprint(), default);
    d.circuit.components[0].position.y = -10;
    assert_ne!(d.interface_fingerprint(), default);
    d.circuit.appearance = Some(d.editable_appearance());
    let custom = d.interface_fingerprint();
    d.circuit.components[0].label = "renamed".into();
    d.circuit.components[0].position.y = 30;
    d.circuit
        .add_component(Component::new(Kind::Led, Point::ZERO));
    assert_eq!(d.interface_fingerprint(), custom);
    for change in [
        |d: &mut CircuitDefinition| d.circuit.components[0].bits = 3,
        |d: &mut CircuitDefinition| d.circuit.components[0].output = true,
        |d: &mut CircuitDefinition| d.circuit.components[0].facing = Facing::South,
        |d: &mut CircuitDefinition| d.circuit.appearance.as_mut().unwrap().anchor.x += 10,
        |d: &mut CircuitDefinition| d.circuit.appearance.as_mut().unwrap().facing = Facing::North,
        |d: &mut CircuitDefinition| {
            d.circuit
                .appearance
                .as_mut()
                .unwrap()
                .ports
                .get_mut(&1)
                .unwrap()
                .y += 10
        },
        |d: &mut CircuitDefinition| d.circuit.appearance.as_mut().unwrap().shapes.clear(),
        |d: &mut CircuitDefinition| {
            d.circuit.agent_ids.items.insert(1, 99);
        },
    ] {
        let mut edited = d.clone();
        change(&mut edited);
        assert_ne!(edited.interface_fingerprint(), custom);
    }
    d.library_origin = Some(CircuitOrigin {
        library_id: "a".into(),
        source_circuit_agent_id: AgentIdKind::Circuit.encode(42),
        interface_hash: custom.clone(),
        pin_map: d
            .circuit
            .agent_ids
            .items
            .iter()
            .map(|(&pin, &id)| (pin, AgentIdKind::Component.encode(id)))
            .collect(),
        transitive: false,
    });
    d.circuit.agent_ids.items.clear();
    assert_eq!(d.interface_fingerprint(), custom);
}
