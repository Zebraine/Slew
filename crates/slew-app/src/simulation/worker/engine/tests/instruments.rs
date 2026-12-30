use crate::simulation::worker::engine::*;
use slew_core::{BreakpointMode, Component, Kind, Point};

fn configure(project: Project, circuit: Id, path: Vec<Id>) -> Engine {
    let mut engine = Engine::default();
    engine.command(Command::Configure(Context {
        revision: 1,
        root: project.main,
        circuit,
        path,
        project: Arc::new(project),
        language: Language::English,
        plugins: Registry::default(),
    }));
    engine
}

fn action(engine: &mut Engine, action: SimulationAction) {
    engine.command(Command::Action(1, action));
}

#[test]
fn unlimited_stops_at_the_first_settled_hit_and_tick_steps_past_a_held_level() {
    let mut project = Project::default();
    let child = project.add("device".into()).unwrap();
    let c = &mut project.circuit_mut(child).unwrap().circuit;
    let pulse = c.add_component(Component::new(Kind::ResetPulse, Point::ZERO));
    let mut bp = Component::new(Kind::Breakpoint, Point::ZERO);
    bp.breakpoint.active_high = false;
    bp.label = "ready".into();
    bp.breakpoint.message = "Check bus".into();
    let id = c.add_component(bp);
    let instance = project.instance(child, Point::ZERO).unwrap();
    let path = vec![project.main_circuit_mut().circuit.add_component(instance)];
    let mut e = configure(project, child, path.clone());
    action(&mut e, SimulationAction::SetTickRate(TickHz::UNLIMITED));
    action(&mut e, SimulationAction::ToggleTicks);
    for _ in 0..10 {
        e.advance();
        if !e.sim.enabled() {
            break;
        }
    }
    let v = e.snapshot().unwrap().view;
    assert!(!v.enabled && !v.limited && v.issues.is_empty());
    assert_eq!(v.ticks, 2);
    assert!(v.active_breakpoints.contains(&id));
    assert_eq!(v.state_label(), "Paused at breakpoint");
    assert!(v.status().contains("ready · Check bus"));
    let hit = &v.breakpoint_hits[0];
    assert_eq!(hit.instance_path, path);
    assert_eq!(hit.component, id);
    assert_eq!(hit.mode, BreakpointMode::Trigger);
    assert_eq!(hit.hit_count, 1);
    assert!(e.sim.breakpoint_hits().next().is_none());
    action(&mut e, SimulationAction::Tick);
    e.advance();
    let v = e.snapshot().unwrap().view;
    assert_eq!(v.ticks, 3);
    assert!(v.active_breakpoints.contains(&id) && v.breakpoint_hits.is_empty());
    assert!(!v.enabled && v.automatic_ticks);
    action(&mut e, SimulationAction::ToggleEnabled);
    e.advance();
    assert!(e.sim.enabled() && e.sim.ticks() > 3);
    action(&mut e, SimulationAction::ToggleTicks);
    action(&mut e, SimulationAction::TriggerResetPulse { id: pulse });
    e.advance();
    let v = e.snapshot().unwrap().view;
    assert!(!v.active_breakpoints.contains(&id));
    assert_eq!(v.reset_pulse_remaining[&pulse], 2);
    for remaining in [1, 0] {
        action(&mut e, SimulationAction::Tick);
        e.advance();
        assert_eq!(
            e.snapshot().unwrap().view.reset_pulse_remaining[&pulse],
            remaining
        );
    }
    let v = e.snapshot().unwrap().view;
    assert!(!v.enabled);
    assert_eq!(v.breakpoint_hits[0].hit_count, 2);
    action(&mut e, SimulationAction::ToggleEnabled);
    e.advance();
    let v = e.snapshot().unwrap().view;
    assert!(v.enabled && v.active_breakpoints.contains(&id) && v.breakpoint_hits.is_empty());
    action(&mut e, SimulationAction::Reset);
    e.advance();
    let v = e.snapshot().unwrap().view;
    assert!(v.breakpoint_hits.is_empty() && v.active_breakpoints.is_empty());
    assert_eq!(v.reset_pulse_remaining[&pulse], 2);
    for _ in 0..2 {
        action(&mut e, SimulationAction::Tick);
        e.advance();
    }
    assert_eq!(e.snapshot().unwrap().view.breakpoint_hits[0].hit_count, 1);
    action(&mut e, SimulationAction::Reset);
    assert!(e.snapshot().unwrap().view.breakpoint_hits.is_empty());
}

#[test]
fn simultaneous_assertions_survive_snapshot_replacement_and_language_changes() {
    let mut project = Project::default();
    let c = &mut project.main_circuit_mut().circuit;
    for x in [100, 200] {
        let mut bp = Component::new(Kind::Breakpoint, Point::new(x, 50));
        bp.breakpoint.mode = BreakpointMode::AssertEqual;
        bp.breakpoint.message = "Keep this text".into();
        let ports = bp.ports();
        c.add_component(bp);
        for (i, at) in ports.into_iter().take(2).enumerate() {
            let mut value = Component::new(Kind::Constant, at);
            value.constant = i as u32;
            c.add_component(value);
        }
    }
    let root = project.main;
    let mut e = configure(project, root, vec![]);
    e.advance();
    let first = e.snapshot().unwrap().view;
    assert_eq!(first.breakpoint_hits.len(), 2);
    assert!(!first.enabled && first.issues.is_empty() && !first.limited);
    for hit in &first.breakpoint_hits {
        assert_eq!(hit.mode, BreakpointMode::AssertEqual);
        assert!(hit.instance_path.is_empty());
        assert_eq!(hit.actual.number(), Some(0));
        assert_eq!(hit.expected.number(), Some(1));
        assert!(first.active_breakpoints.contains(&hit.component));
    }
    let mut context = e.context.clone().unwrap();
    context.language = Language::SimplifiedChinese;
    e.command(Command::Configure(context));
    let next = e.snapshot().unwrap().view;
    assert_eq!(next.breakpoint_hits, first.breakpoint_hits);
    slew_editor::i18n::with_language(Language::SimplifiedChinese, || {
        let status = next.status();
        assert!(status.starts_with("已在断点处暂停 · 断言相等"));
        assert_eq!(status.matches("Keep this text").count(), 2);
    });
    action(&mut e, SimulationAction::ToggleEnabled);
    e.advance();
    let resumed = e.snapshot().unwrap().view;
    assert!(resumed.enabled && resumed.breakpoint_hits.is_empty());
    assert_eq!(resumed.active_breakpoints, first.active_breakpoints);
}
