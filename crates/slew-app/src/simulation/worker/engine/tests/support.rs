use crate::simulation::worker::engine::*;
use slew_core::{Component, Kind, Point};

pub(super) fn example_context(file: &str) -> Context {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(file);
    let project = Arc::new(slew_file::parse_native(&std::fs::read(&file).unwrap()).unwrap());
    let mut plugins = Registry::default();
    for source in &project.plugin_sources {
        plugins
            .load(&std::fs::read(file.parent().unwrap().join(&source.path)).unwrap())
            .unwrap();
    }
    Context {
        revision: 1,
        root: project.main,
        circuit: project.main,
        project,
        path: vec![],
        language: Language::English,
        plugins,
    }
}

pub(super) fn pending_engine() -> Engine {
    let mut project = Project::default();
    project
        .main_circuit_mut()
        .circuit
        .add_component(Component::new(Kind::Clock, Point::new(100, 100)));
    let mut engine = Engine::default();
    engine.command(Command::Configure(Context {
        revision: 1,
        root: project.main,
        circuit: project.main,
        project: Arc::new(project),
        path: vec![],
        language: Language::English,
        plugins: Registry::default(),
    }));
    assert!(engine.sim.pending_count() > 0);
    engine
}

pub(super) fn sampling_project() -> (Project, Id, Id, Id) {
    use slew_core::{Circuit, FlipFlop, Gate};
    fn link(c: &mut Circuit, a: (Id, usize), b: (Id, usize)) {
        for port in [a, b] {
            let mut tunnel =
                Component::new(Kind::Tunnel, c.component(port.0).unwrap().ports()[port.1]);
            tunnel.label = format!("{}:{}", a.0, a.1);
            c.add_component(tunnel);
        }
    }
    let mut project = Project::default();
    let c = &mut project.main_circuit_mut().circuit;
    let data = c.add_component(Component::new(Kind::Pin, Point::new(100, 100)));
    let clock = c.add_component(Component::new(Kind::Clock, Point::new(100, 500)));
    let ff = c.add_component(Component::new(
        Kind::FlipFlop(FlipFlop::D),
        Point::new(300, 500),
    ));
    let mut previous = data;
    for i in 0..8 {
        let next = c.add_component(Component::new(
            Kind::Gate(Gate::Buffer),
            Point::new(300 + 200 * i, 100),
        ));
        link(c, (previous, 0), (next, 1));
        previous = next;
    }
    link(c, (previous, 0), (ff, 3));
    link(c, (clock, 0), (ff, 2));
    (project, data, clock, ff)
}

pub(super) fn compiled_engine() -> (Engine, Id, Id, Id) {
    let (project, data, clock, ff) = sampling_project();
    let mut engine = Engine::default();
    engine.command(Command::Configure(Context {
        revision: 1,
        root: project.main,
        circuit: project.main,
        project: Arc::new(project),
        path: vec![],
        language: Language::English,
        plugins: Registry::default(),
    }));
    (engine, data, clock, ff)
}
pub(super) fn finish(engine: &mut Engine) {
    for _ in 0..128 {
        engine.advance();
        if engine.sim.pending_count() == 0 {
            break;
        }
    }
    assert_eq!(engine.sim.pending_count(), 0);
    assert!(engine.sim.enabled());
}

pub(super) fn automatic(context: Context) -> Engine {
    let mut engine = Engine::default();
    engine.command(Command::Configure(context));
    finish(&mut engine);
    engine.command(Command::Action(
        1,
        SimulationAction::SetTickRate(TickHz::UNLIMITED),
    ));
    engine.command(Command::Action(1, SimulationAction::ToggleTicks));
    engine
}

pub(super) fn sleep(engine: &mut Engine) -> u64 {
    let start = engine.sim.ticks();
    for _ in 0..1024 {
        if engine.advance().is_none() || engine.sim.ticks() > start + 4096 {
            break;
        }
    }
    let ticks = engine.sim.ticks();
    assert!(
        engine.quiescence.is_sleeping(),
        "still active at {ticks} ticks"
    );
    let snapshot = engine.snapshot().unwrap();
    assert!(snapshot.view.enabled && snapshot.view.automatic_ticks);
    assert_eq!(snapshot.view.pending, 0);
    assert_eq!(snapshot.view.ticks, ticks);
    assert_eq!(engine.advance(), None);
    assert!(!engine.wanted());
    assert_eq!(engine.sim.ticks(), ticks);
    ticks
}

pub(super) fn keep_running(engine: &mut Engine, ticks: u64) {
    let target = engine.sim.ticks() + ticks;
    while engine.sim.ticks() < target || engine.sim.pending_count() != 0 {
        assert_eq!(
            engine.advance_until(Some(Instant::now())),
            Some(Duration::ZERO)
        );
        assert!(!engine.quiescence.is_sleeping());
    }
}
