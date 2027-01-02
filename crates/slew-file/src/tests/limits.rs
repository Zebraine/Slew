use crate::{Document, parse_native};
use slew_core::{Component, Kind, Point};

#[test]
fn large_multi_circuit_project_roundtrips() {
    let mut project = Document::default();
    project.add("second".into()).unwrap();
    for d in &mut project.circuits {
        for i in 0..2500 {
            d.circuit
                .add_component(Component::new(Kind::Constant, Point::new(i * 10, 0)));
        }
    }
    let bytes = super::encode(project).unwrap();
    let restored = parse_native(&bytes).unwrap();
    assert_eq!(restored.circuits.len(), 2);
    assert_eq!(crate::serialize_native(&restored).unwrap(), bytes);
}
