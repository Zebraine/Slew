use super::*;
use logisim_core::Project;

#[test]
fn recall_requires_matching_identity_and_geometry_and_keeps_only_the_latest_build() {
    let mut memory = Memory::default();
    let mut project = Project::default();
    let other = project.add("other".into()).unwrap();
    let original = project.main_circuit().clone();
    let expressions = crate::generation::Generator::default().analysis;
    memory.remember(&original, expressions.clone());
    assert!(memory.recall(project.circuit(other).unwrap()).is_none());

    project.main_circuit_mut().circuit.label.text = "edited".into();
    assert!(memory.recall(project.main_circuit()).is_none());
    assert_eq!(memory.recall(&original), Some(expressions.clone()));

    memory.remember(project.main_circuit(), expressions.clone());
    assert!(memory.recall(&original).is_none());
    assert_eq!(memory.recall(project.main_circuit()), Some(expressions));
}
