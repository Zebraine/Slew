use super::*;
use slew_core::{Component, Kind, Point};
#[test]
fn only_live_requests_load_the_generator_and_failures_preserve_drafts() {
    let mut project = Project::default();
    let main = project.main;
    project
        .main_circuit_mut()
        .circuit
        .add_component(Component::new(Kind::Pin, Point::ZERO));
    let mut controller = AnalysisController::default();
    let mut generator = Generator::default();
    generator.draft = "unapplied".into();
    let memory = Memory::default();
    assert!(!controller.request(&project, main, false, &memory, &mut generator));
    let (stale, id) = controller.take_analysis_request().unwrap();
    assert_eq!(id, main);
    assert!(controller.take_analysis_request().is_none());
    assert!(!controller.request(&project, main, false, &memory, &mut generator));
    let (serial, _) = controller.take_analysis_request().unwrap();
    assert!(!controller.receive(&project, &mut generator, stale, Ok(Analysis::expressions())));
    assert!(controller.analysis_pending(serial));
    assert!(!controller.receive(
        &project,
        &mut generator,
        serial,
        Err(Error {
            message: "analysis failed",
            detail: String::new()
        })
    ));
    assert!(controller.error().is_some());
    assert_eq!(generator.draft, "unapplied");
    assert!(!controller.request(&project, main, true, &memory, &mut generator));
    assert!(controller.take_analysis_request().is_none());
    let empty = project.add("empty".into()).unwrap();
    assert!(controller.request(&project, empty, false, &memory, &mut generator));
    assert!(!controller.open());
    assert_eq!(generator.target.unwrap().id(), empty);
    assert!(!generator.replace_target);
    assert!(controller.provenance == Provenance::Empty);
}
