use super::*;
use slew_core::{Gate, MemoryInterface, MemoryRole, Value};
use slew_sim::stable::{Failure, Report};

type Port = (Id, usize);
fn add(c: &mut Circuit, kind: Kind, bits: u8) -> Id {
    let mut value = Component::new(kind, Point::new(200 + c.components.len() as i32 * 300, 600));
    value.bits = bits;
    c.add_component(value)
}
fn link(c: &mut Circuit, a: Port, b: Port) {
    for port in [a, b] {
        let component = c.component(port.0).unwrap();
        let mut tunnel = Component::new(Kind::Tunnel, component.ports()[port.1]);
        tunnel.bits = component.port_width(port.1).unwrap();
        tunnel.label = format!("{}:{}", a.0, a.1);
        c.add_component(tunnel);
    }
}
fn pin(c: &mut Circuit, target: Port) -> Id {
    let id = add(
        c,
        Kind::Pin,
        c.component(target.0).unwrap().port_width(target.1).unwrap(),
    );
    link(c, (id, 0), target);
    id
}
fn register_file(c: &mut Circuit, tool: &api::Component) -> Id {
    let id = c.add_component(Component::from_plugin(
        tool.clone(),
        Point::new(300 + c.components.len() as i32 * 300, 200),
    ));
    let ports = c.component(id).unwrap().ports();
    for &i in &[4, 5, 6, 7] {
        constant(c, ports[i], tool.tool.ports[i].width, 1);
    }
    id
}
fn idle(report: Report) {
    assert_eq!(report.evaluated_plugins, 0);
    assert_eq!(report.sampled_plugins, 0);
    assert_eq!(report.sampled_components, 0);
    assert_eq!(report.evaluated_memories, 0);
}
pub fn run(registry: &Registry, tools: &[api::Component]) {
    for reverse in [false, true] {
        mixed_chain(registry, tools, reverse);
        siblings(registry, tools, reverse);
    }
    invalidation(registry, tools);
    history_and_hidden_writes(registry, tools);
    println!(
        "Wasm stable scheduling: mixed same-edge chain, hierarchy, dependency caches, actions, properties, registry changes, reset and event stepping passed"
    );
}
fn history_and_hidden_writes(registry: &Registry, tools: &[api::Component]) {
    let mut c = Circuit::default();
    let rf = register_file(&mut c, &tools[0]);
    // Read zero while writing word one: dynamic graphics must still be refreshed.
    for port in [6, 7] {
        let at = c.component(rf).unwrap().ports()[port];
        c.components
            .iter_mut()
            .find(|c| c.kind == Kind::Constant && c.position == at)
            .unwrap()
            .constant = 0;
    }
    let data = pin(&mut c, (rf, 2));
    let clk = pin(&mut c, (rf, 3));
    let mut sim = Simulator::default();
    sim.set_plugins(registry.clone());
    sim.synchronize(&c);
    sim.settle_compiled().unwrap();
    sim.set_input(data, 42);
    sim.settle_compiled().unwrap();
    sim.set_input(clk, 1);
    let report = sim.settle_compiled().unwrap();
    assert_eq!(report.sampled_plugins, 1);
    assert_eq!(report.evaluated_plugins, 1);
    assert_eq!(output(&sim, rf), Some(0));
    assert!(text(&sim, rf, "0000002A"));
    for clock in [0, 1, 0] {
        sim.set_input(clk, clock);
        let report = sim.settle_compiled().unwrap();
        assert_eq!(report.sampled_plugins, 1);
        assert_eq!(report.evaluated_plugins, 0);
        assert_eq!(output(&sim, rf), Some(0));
        idle(sim.settle_compiled().unwrap());
    }
    // History-only transitions must still update the state used by event stepping.
    sim.set_headless(true);
    sim.set_input(data, 17);
    sim.advance(128);
    sim.set_input(clk, 1);
    sim.advance(128);
    assert!(sim.plugin_graphics(rf).unwrap().is_empty());
    let frame = sim.plugin_frames().next().unwrap().unwrap();
    assert!(
        frame
            .graphics
            .iter()
            .any(|shape| matches!(shape, api::Shape::Text { text, .. } if text == "00000011"))
    );
    sim.set_headless(false);
    sim.advance(128);
    assert!(text(&sim, rf, "00000011"));
    sim.settle_compiled().unwrap();
    assert!(text(&sim, rf, "00000011"));
}
fn mixed_chain(registry: &Registry, tools: &[api::Component], reverse: bool) {
    let mut c = Circuit::default();
    let first = register_file(&mut c, &tools[0]);
    let second = register_file(&mut c, &tools[0]);
    let ram = add(&mut c, Kind::Ram, 32);
    let memory = c.components.iter_mut().find(|c| c.id == ram).unwrap();
    memory.memory.interface = MemoryInterface::Separate;
    memory.memory.address_bits = 2;
    let data_port = memory.memory_port(MemoryRole::Input).unwrap();
    let clock_port = memory.memory_port(MemoryRole::Clock).unwrap();
    let address = memory.ports()[1];
    constant(&mut c, address, 2, 0);
    let reg = add(&mut c, Kind::Register, 32);
    let data = pin(&mut c, (first, 2));
    let clk = pin(&mut c, (first, 3));
    link(&mut c, (clk, 0), (second, 3));
    link(&mut c, (clk, 0), (reg, 2));
    link(&mut c, (clk, 0), (ram, clock_port));
    let mut previous = first;
    for _ in 0..8 {
        let buffer = add(&mut c, Kind::Gate(Gate::Buffer), 32);
        link(&mut c, (previous, 0), (buffer, 1));
        previous = buffer;
    }
    link(&mut c, (previous, 0), (ram, data_port));
    link(&mut c, (ram, 0), (second, 2));
    link(&mut c, (second, 0), (reg, 1));
    let ports = c.component(reg).unwrap().ports();
    for (i, value) in [(3, 1), (4, 0), (5, 0), (6, 0)] {
        constant(&mut c, ports[i], 1, value);
    }
    if reverse {
        c.components.reverse();
    }
    let mut sim = Simulator::default();
    sim.set_plugins(registry.clone());
    sim.synchronize(&c);
    sim.settle_compiled().unwrap();
    idle(sim.settle_compiled().unwrap());
    sim.set_input(data, 42);
    let report = sim.settle_compiled().unwrap();
    assert_eq!(report.evaluated_plugins, 0); // write data cannot affect reads before sampling
    assert_eq!(report.sampled_plugins, 1);
    for (expected_ram, expected_second, expected_reg) in
        [(0, 0, 0), (42, 0, 0), (42, 42, 0), (42, 42, 42)]
    {
        sim.set_input(clk, 1);
        sim.settle_compiled().unwrap();
        assert_eq!(output(&sim, first), Some(42));
        assert_eq!(output(&sim, ram), Some(expected_ram));
        assert_eq!(output(&sim, second), Some(expected_second));
        assert_eq!(sim.stored_value(reg), Some(Value::known(32, expected_reg)));
        idle(sim.settle_compiled().unwrap());
        sim.set_input(clk, 0);
        sim.settle_compiled().unwrap();
    }
    // Resume event stepping, then re-enter stable mode after a real event edge.
    sim.set_headless(true);
    sim.set_input(data, 17);
    sim.advance(128);
    sim.set_input(clk, 1);
    sim.advance(128);
    assert_eq!(output(&sim, first), Some(17));
    sim.settle_compiled().unwrap();
    assert_eq!(output(&sim, second), Some(42));
    sim.reset();
    sim.settle_compiled().unwrap();
    assert_eq!(output(&sim, first), Some(0));
    assert_eq!(output(&sim, second), Some(0));
    assert_eq!(output(&sim, ram), Some(0));
    assert_eq!(sim.plugin_errors().count(), 0);
}
fn siblings(registry: &Registry, tools: &[api::Component], reverse: bool) {
    let mut p = Project::default();
    let child = p.add("stateful-plugin".into()).unwrap();
    let c = &mut p.circuit_mut(child).unwrap().circuit;
    let rf = register_file(c, &tools[0]);
    let data = pin(c, (rf, 2));
    let clock = pin(c, (rf, 3));
    let out = add(c, Kind::Pin, 32);
    c.components
        .iter_mut()
        .find(|c| c.id == out)
        .unwrap()
        .output = true;
    link(c, (rf, 0), (out, 0));
    let mut instances = vec![];
    let mut interface = vec![];
    for x in [300, 900] {
        let value = p.instance(child, Point::new(x, 1000)).unwrap();
        interface = value.interface.ports.clone();
        instances.push(p.main_circuit_mut().circuit.add_component(value));
    }
    let port = |id| interface.iter().position(|p| p.pin == id).unwrap();
    let c = &mut p.main_circuit_mut().circuit;
    let clk = pin(c, (instances[0], port(clock)));
    link(c, (clk, 0), (instances[1], port(clock)));
    let d = pin(c, (instances[0], port(data)));
    link(c, (instances[0], port(out)), (instances[1], port(data)));
    if reverse {
        c.components.reverse();
        p.circuit_mut(child).unwrap().circuit.components.reverse();
    }
    let mut sim = ProjectSimulator::default();
    sim.set_plugins(registry.clone());
    sim.synchronize(&p, p.main);
    sim.settle_compiled().unwrap();
    sim.set_input(d, 42);
    for expected in [0, 42] {
        sim.set_input(clk, 1);
        sim.settle_compiled().unwrap();
        assert_eq!(output(sim.view(&[instances[0]]).unwrap(), rf), Some(42));
        assert_eq!(
            output(sim.view(&[instances[1]]).unwrap(), rf),
            Some(expected)
        );
        idle(sim.settle_compiled().unwrap());
        sim.set_input(clk, 0);
        sim.settle_compiled().unwrap();
    }
    let checkpoint = sim.checkpoint().unwrap();
    sim.plugin_action(&[instances[0]], rf, "write".into(), "0 BAD".into());
    assert!(sim.runtime_plugin_failure().is_some());
    sim.restore(&checkpoint).unwrap();
    sim.plugin_action(&[instances[0]], rf, "write".into(), "1 ABC".into());
    sim.settle_compiled().unwrap();
    assert_eq!(output(sim.view(&[instances[0]]).unwrap(), rf), Some(0xabc));
    assert_eq!(output(sim.view(&[instances[1]]).unwrap(), rf), Some(42));
    sim.set_plugins(Registry::default());
    assert!(sim.settle_compiled().is_err());
    sim.set_plugins(registry.clone());
    sim.settle_compiled().unwrap();
    assert_eq!(output(sim.view(&[instances[0]]).unwrap(), rf), Some(0));
    sim.reset();
    sim.settle_compiled().unwrap();
    idle(sim.settle_compiled().unwrap());
}
fn invalidation(registry: &Registry, tools: &[api::Component]) {
    let (mut p, rf, clk, _) = fixture(tools);
    let c = &mut p.main_circuit_mut().circuit;
    let mut sim = Simulator::default();
    sim.set_plugins(registry.clone());
    sim.synchronize(c);
    sim.settle_compiled().unwrap();
    sim.set_input(clk, 1);
    sim.settle_compiled().unwrap();
    sim.plugin_action(rf, "write".into(), "1 ABC".into());
    sim.settle_compiled().unwrap();
    assert_eq!(output(&sim, rf), Some(0xabc));
    // Visual reindexing retains state and cached compiled plugin metadata by ID.
    c.add_component(Component::new(Kind::Text, Point::new(2000, 2000)));
    let text = c.components.pop().unwrap();
    c.components.insert(0, text);
    assert!(!sim.synchronize(c));
    sim.settle_compiled().unwrap();
    assert_eq!(output(&sim, rf), Some(0xabc));
    // Electrical edits also retain this instance's words while rematerializing nets.
    let at = c.component(rf).unwrap().ports()[0];
    let probe = Component::new(Kind::Probe, at);
    c.add_component(probe);
    assert!(sim.synchronize(c));
    sim.settle_compiled().unwrap();
    assert_eq!(output(&sim, rf), Some(0xabc));
    for trigger in ["high", "falling"] {
        c.components
            .iter_mut()
            .find(|c| c.id == rf)
            .unwrap()
            .plugin
            .as_mut()
            .unwrap()
            .properties
            .insert("trigger".into(), trigger.into());
        sim.synchronize(c);
        sim.settle_compiled().unwrap();
        assert_eq!(
            output(&sim, rf),
            Some(if trigger == "high" { 42 } else { 0 })
        );
    }
    sim.set_plugins(Registry::default());
    assert!(matches!(
        sim.settle_compiled().unwrap_err().reason,
        Failure::Plugin { .. }
    ));
    sim.set_plugins(registry.clone());
    sim.settle_compiled().unwrap();
    idle(sim.settle_compiled().unwrap());
}
