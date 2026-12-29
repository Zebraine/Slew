use super::*;
use slew_core::{Circuit, Facing, Gate, Point};

fn tap(c: &mut Circuit, port: (Id, usize), label: &str) {
    let x = c.component(port.0).unwrap();
    let mut end = Component::new(Kind::Tunnel, x.ports()[port.1]);
    end.bits = x.port_width(port.1).unwrap();
    end.label = label.into();
    c.add_component(end);
}

fn chain(kind: Kind, count: usize) -> Project {
    let mut p = Project::default();
    let child = p.add("Cell".into()).unwrap();
    let c = &mut p.circuit_mut(child).unwrap().circuit;
    let gate = Component::new(kind, Point::new(300, 0));
    let data = if matches!(kind, Kind::FlipFlop(_)) {
        3
    } else {
        1
    };
    let mut input = Component::new(Kind::Pin, gate.ports()[data]);
    input.bits = gate.port_width(data).unwrap();
    input.pin.three_state = true;
    let mut output = Component::new(Kind::Pin, gate.ports()[0]);
    output.output = true;
    output.bits = gate.port_width(0).unwrap();
    output.facing = Facing::West;
    c.add_component(input);
    c.add_component(output);
    c.add_component(gate);
    for i in 0..count {
        let cell = p.instance(child, Point::new(300 * i as i32, 200)).unwrap();
        let out = cell.interface.ports.iter().position(|p| p.output).unwrap();
        let c = &mut p.main_circuit_mut().circuit;
        let id = c.add_component(cell);
        tap(c, (id, out), &i.to_string());
        tap(c, (id, 1 - out), &((i + 1) % count).to_string());
    }
    p
}

#[test]
fn w6_cycles_follow_only_the_instantiated_chain() {
    for n in [1, 2, 4] {
        let p = chain(Kind::Gate(Gate::Not), n);
        let analysis = Analysis::new(&p, p.main).unwrap();
        assert_eq!(analysis.cycles.len(), 1);
        let path = &analysis.cycles[0].path;
        assert_eq!(path.first(), path.last());
        assert_eq!(
            path.iter().map(|e| e.sheet).collect::<BTreeSet<_>>().len(),
            n + 1
        );
        assert_eq!(
            path.windows(2).filter(|w| w[0].sheet != w[1].sheet).count(),
            n * 2
        );
        assert!(analysis.boundaries.is_empty());
        assert!(Analysis::new(&p, 2).unwrap().cycles.is_empty());
    }
    for kind in [Kind::Register, Kind::FlipFlop(slew_core::FlipFlop::D)] {
        let p = chain(kind, 2);
        let a = Analysis::new(&p, p.main).unwrap();
        assert!(a.cycles.is_empty());
        assert_eq!(a.boundaries.len(), 2);
        assert!(
            a.boundaries
                .iter()
                .all(|&(i, _, r)| i != 0 && r == BoundaryReason::State)
        );
    }
}

#[test]
fn w6_splitter_lanes_cross_pins_without_shorting_the_bus() {
    let mut p = Project::default();
    let child = p.add("Bus".into()).unwrap();
    let c = &mut p.circuit_mut(child).unwrap().circuit;
    let mut gate = Component::new(Kind::Gate(Gate::Buffer), Point::new(200, 200));
    gate.bits = 4;
    for i in 0..2 {
        let mut pin = Component::new(Kind::Pin, gate.ports()[i]);
        pin.bits = 4;
        pin.output = i == 0;
        c.add_component(pin);
    }
    c.add_component(gate);
    let inst = p.instance(child, Point::new(200, 0)).unwrap();
    let c = &mut p.main_circuit_mut().circuit;
    let id = c.add_component(inst);
    let mut splitters = vec![];
    for i in 0..2 {
        let s = c.add_component(Component::new(Kind::Splitter, Point::new(i * 300, 500)));
        tap(c, (s, 0), &i.to_string());
        tap(c, (id, i as usize), &i.to_string());
        splitters.push(s);
    }
    tap(c, (splitters[0], 3), "return");
    tap(c, (splitters[1], 2), "return");
    assert!(Analysis::new(&p, 1).unwrap().cycles.is_empty());
    let c = &mut p.main_circuit_mut().circuit;
    tap(c, (splitters[1], 3), "return");
    let a = Analysis::new(&p, 1).unwrap();
    assert_eq!(a.cycles.len(), 1);
    assert!(a.cycles[0].path.iter().all(|e| e.terminal.bit == 2));
    let c = &mut p.main_circuit_mut().circuit;
    c.add_component(Component::new(Kind::Led, Point::new(0, 500)));
    let a = Analysis::new(&p, 1).unwrap();
    assert!(a.cycles.is_empty());
    assert_eq!(a.bridges.len(), 4);
}

#[test]
fn w6_budget_and_interface_failures_are_explicit() {
    let mut p = chain(Kind::Gate(Gate::Buffer), 2);
    for (nodes, edges, field) in [(1, 100, "hierarchy.nodes"), (100, 1, "hierarchy.edges")] {
        let mut context = ValidationContext::default();
        assert!(Analysis::build(&p, 1, &mut context, nodes, edges).is_err());
        assert_eq!(context.field, field);
        assert_eq!(context.budget, Some((2, 1)));
    }
    p.main_circuit_mut().circuit.components[0]
        .interface
        .ports
        .pop();
    assert_eq!(
        Analysis::new(&p, 1).err().unwrap().context.field,
        "interface"
    );
    p.circuits.pop();
    assert_eq!(Analysis::new(&p, 1).err().unwrap().context.path.len(), 1);
}

#[test]
fn w6_rom_and_pla_data_depend_on_address() {
    for kind in [Kind::Rom, Kind::PlaRom] {
        let mut p = Project::default();
        let c = &mut p.main_circuit_mut().circuit;
        let m = c.add_component(Component::new(kind, Point::ZERO));
        for i in 0..2 {
            let mut splitter = Component::new(Kind::Splitter, Point::new(500, 200 * i));
            splitter.bits = c.component(m).unwrap().port_width(i as usize).unwrap();
            splitter.splitter.fanout = splitter.bits;
            splitter.splitter.distribute(splitter.bits, false);
            let s = c.add_component(splitter);
            tap(c, (m, i as usize), &i.to_string());
            tap(c, (s, 0), &i.to_string());
            tap(c, (s, 1), "feedback");
        }
        assert!(!Analysis::new(&p, 1).unwrap().cycles.is_empty());
    }
}
