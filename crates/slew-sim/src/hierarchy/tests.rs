mod bitslice;
use super::*;
use crate::Bit;
use slew_core::{Component, Facing, Gate, Point};
fn inverter(p: &mut Project, name: &str, bits: u8) -> (Id, Id, Id) {
    let id = p.add(name.into()).unwrap();
    let c = &mut p.circuit_mut(id).unwrap().circuit;
    let mut input = Component::new(Kind::Pin, Point::new(100, 100));
    input.bits = bits;
    let input = c.add_component(input);
    let mut gate = Component::new(Kind::Gate(Gate::Not), Point::new(180, 100));
    gate.bits = bits;
    c.add_component(gate);
    let mut output = Component::new(Kind::Pin, Point::new(240, 100));
    output.bits = bits;
    output.output = true;
    output.facing = Facing::West;
    let output = c.add_component(output);
    c.add_wire(Point::new(100, 100), Point::new(160, 100));
    c.add_wire(Point::new(180, 100), Point::new(240, 100));
    (id, input, output)
}
#[test]
fn nested_instances_are_isolated_and_four_state_signals_cross_boundaries() {
    let mut p = Project::default();
    let (inv, child_input, child_output) = inverter(&mut p, "inv", 4);
    let wrapper = p.add("wrapper".into()).unwrap();
    let inner = p.instance(inv, Point::new(200, 100)).unwrap();
    let inner_id = p.circuit_mut(wrapper).unwrap().circuit.add_component(inner);
    let c = &mut p.circuit_mut(wrapper).unwrap().circuit;
    let mut input = Component::new(Kind::Pin, Point::new(100, 100));
    input.bits = 4;
    c.add_component(input);
    let mut output = Component::new(Kind::Pin, Point::new(250, 100));
    output.bits = 4;
    output.output = true;
    output.facing = Facing::West;
    c.add_component(output);
    c.add_wire(Point::new(100, 100), Point::new(170, 100));
    c.add_wire(Point::new(200, 100), Point::new(250, 100));
    let mut ids = vec![];
    for (i, value) in [10, 15].into_iter().enumerate() {
        let y = 100 + i as i32 * 100;
        let instance = p.instance(wrapper, Point::new(200, y)).unwrap();
        let c = &mut p.main_circuit_mut().circuit;
        let instance = c.add_component(instance);
        let mut input = Component::new(Kind::Pin, Point::new(100, y));
        input.bits = 4;
        let input = c.add_component(input);
        c.add_wire(Point::new(100, y), Point::new(170, y));
        ids.push((instance, input, value));
    }
    p.refresh_interfaces(false);
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&p, p.main);
    for (_, input, value) in &ids {
        sim.set_input(*input, *value);
    }
    sim.settle().unwrap();
    for (instance, _, value) in &ids {
        let leaf = sim.view(&[*instance, inner_id]).unwrap();
        assert_eq!(
            leaf.port_value(child_input, 0).unwrap().number(),
            Some(*value)
        );
        assert_eq!(
            leaf.port_value(child_output, 0).unwrap().number(),
            Some(15 ^ value)
        );
    }
    // A disconnected parent input must replace the nested Pin's standalone zero drive.
    p.main_circuit_mut().circuit.wires.clear();
    sim.synchronize(&p, p.main);
    sim.settle().unwrap();
    let leaf = sim.view(&[ids[0].0, inner_id]).unwrap();
    assert_eq!(
        leaf.port_value(child_input, 0).unwrap().bit(0),
        Bit::Unknown
    );
    assert_eq!(leaf.port_value(child_output, 0).unwrap().bit(0), Bit::Error);
}
#[test]
fn tunnels_and_multiple_output_ports_are_local_to_each_instance() {
    let mut p = Project::default();
    let sub = p.add("pass".into()).unwrap();
    let c = &mut p.circuit_mut(sub).unwrap().circuit;
    let mut input = Component::new(Kind::Pin, Point::new(100, 100));
    input.bits = 4;
    c.add_component(input);
    for x in [100, 200] {
        let mut t = Component::new(Kind::Tunnel, Point::new(x, 100));
        t.bits = 4;
        t.label = "local".into();
        c.add_component(t);
    }
    for (y, value) in [(100, None), (200, Some(3))] {
        let mut pin = Component::new(Kind::Pin, Point::new(200, y));
        pin.bits = 4;
        pin.output = true;
        pin.facing = Facing::West;
        c.add_component(pin);
        if let Some(value) = value {
            let mut source = Component::new(Kind::Constant, Point::new(200, y));
            source.bits = 4;
            source.constant = value;
            c.add_component(source);
        }
    }
    let mut outputs = vec![];
    for (i, value) in [10, 12].into_iter().enumerate() {
        let y = 100 + i as i32 * 100;
        let instance = p.instance(sub, Point::new(200, y)).unwrap();
        let ports = instance.interface.ports.clone();
        let c = &mut p.main_circuit_mut().circuit;
        let id = c.add_component(instance);
        let mut source = Component::new(Kind::Constant, Point::new(170, y));
        source.bits = 4;
        source.constant = value;
        c.add_component(source);
        outputs.push((id, value, ports));
    }
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&p, 1);
    sim.settle().unwrap();
    for (id, value, ports) in outputs {
        let outputs: Vec<_> = ports
            .iter()
            .enumerate()
            .filter(|(_, p)| p.output)
            .map(|(i, _)| sim.view(&[]).unwrap().port_value(id, i).unwrap().number())
            .collect();
        assert_eq!(outputs, vec![Some(value), Some(3)]);
    }
    sim.set_enabled(false);
    sim.reset();
    assert!(!sim.enabled());
    sim.settle().unwrap();
    assert_eq!(sim.pending_count(), 0);
}
#[test]
fn deep_or_recursive_projects_fail_without_partial_simulation() {
    let mut p = Project::default();
    let mut parent = 1;
    for i in 0..34 {
        let next = p.add(format!("c{i}")).unwrap();
        let c = p.instance(next, Point::ZERO).unwrap();
        p.circuit_mut(parent).unwrap().circuit.add_component(c);
        parent = next;
    }
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&p, 1);
    assert!(sim.error().unwrap().contains("32"));
    assert!(sim.view(&[]).is_none());
    let c = p.instance(1, Point::ZERO).unwrap();
    p.circuit_mut(parent).unwrap().circuit.add_component(c);
    sim.synchronize(&p, 1);
    assert!(sim.error().unwrap().contains("recursive"));
}
#[test]
fn parked_hierarchy_releases_accelerators_and_restores_pending_drives() {
    let mut project = Project::default();
    let (child, _, output) = inverter(&mut project, "child", 1);
    let (active, _, _) = inverter(&mut project, "active", 1);
    project
        .circuit_mut(active)
        .unwrap()
        .circuit
        .add_component(Component::new(Kind::Clock, Point::new(100, 300)));
    let active_part = project.instance(active, Point::new(200, 500)).unwrap();
    project
        .main_circuit_mut()
        .circuit
        .add_component(active_part);
    let part = project.instance(child, Point::new(200, 100)).unwrap();
    let c = &mut project.main_circuit_mut().circuit;
    let instance = c.add_component(part);
    let pin = c.add_component(Component::new(Kind::Pin, Point::new(170, 100)));
    let ram = c.add_component(Component::new(Kind::Ram, Point::new(400, 100)));
    c.add_component(Component::new(Kind::Clock, Point::new(100, 300)));
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&project, project.main);
    sim.settle().unwrap();
    assert!(sim.tick());
    sim.settle().unwrap();
    sim.set_memory_word(&[], ram, 0, 42);
    sim.set_input(pin, 1);
    assert!(sim.pending_count() > 0);
    assert!(matches!(sim.links, links::Cache::Bound(_)));
    assert!(sim.states[&[instance][..]].sim.dense.is_none());
    assert_eq!(
        sim.states
            .values()
            .filter(|i| i.sim.dense.is_some())
            .count(),
        2
    );

    sim.synchronize(&project, child);
    // Dense and Links own the accelerator budget leases.
    assert!(matches!(sim.links, links::Cache::Unbound));
    let parked = &sim.cached_roots[&project.main];
    assert_eq!(parked.states.len(), 3);
    assert!(
        parked
            .states
            .values()
            .all(|i| i.sim.stable_plan.is_none() && i.sim.dense.is_none())
    );
    sim.synchronize(&project, project.main);
    assert_eq!(sim.ticks(), 1);
    assert_eq!(
        sim.view(&[]).unwrap().memory_contents(ram).unwrap().get(0),
        42
    );
    assert_eq!(sim.input(pin), Some(Value::known(1, 1)));
    sim.settle().unwrap();
    assert_eq!(
        sim.view(&[instance]).unwrap().port_value(output, 0),
        Some(Value::known(1, 0))
    );
    assert!(matches!(sim.links, links::Cache::Bound(_)));
    sim.synchronize(&project, child);
    sim.reset();
    assert!(sim.cached_roots.is_empty());
}

#[test]
fn shared_edits_release_old_projects_without_sharing_instance_memory() {
    let mut p = Project::default();
    let child = p.add("child".into()).unwrap();
    let ram = p
        .circuit_mut(child)
        .unwrap()
        .circuit
        .add_component(Component::new(Kind::Ram, Point::ZERO));
    let [a, b] = [100, 200].map(|y| {
        let instance = p.instance(child, Point::new(200, y)).unwrap();
        p.main_circuit_mut().circuit.add_component(instance)
    });
    let mut p = Arc::new(p);
    let mut sim = ProjectSimulator::default();
    assert!(sim.synchronize_shared(p.clone(), p.main));
    assert!(!sim.synchronize_shared(p.clone(), p.main));
    sim.set_memory_word(&[a], ram, 0, 42);
    sim.settle().unwrap();
    let check = |sim: &ProjectSimulator, p: &Arc<Project>| {
        assert!(Arc::ptr_eq(&sim.project, p));
        assert!(std::ptr::eq(
            &*sim.view(&[]).unwrap().circuit,
            &p.main_circuit().circuit
        ));
        for (id, value) in [(a, 42), (b, 0)] {
            let view = sim.view(&[id]).unwrap();
            assert!(std::ptr::eq(
                &*view.circuit,
                &p.circuit(child).unwrap().circuit
            ));
            assert_eq!(view.memory_contents(ram).unwrap().get(0), value);
        }
    };
    check(&sim, &p);
    let old = Arc::downgrade(&p);
    Arc::make_mut(&mut p).circuits.reverse();
    assert!(!sim.synchronize_shared(p.clone(), p.main));
    assert!(old.upgrade().is_none());
    check(&sim, &p);

    sim.synchronize_shared(p.clone(), child);
    let old = Arc::downgrade(&p);
    let pin = Arc::make_mut(&mut p)
        .main_circuit_mut()
        .circuit
        .add_component(Component::new(Kind::Pin, Point::ZERO));
    assert!(!sim.synchronize_shared(p.clone(), child));
    assert!(old.upgrade().is_none());
    sim.synchronize_shared(p.clone(), p.main);
    sim.settle().unwrap();
    assert!(sim.input(pin).is_some());
    check(&sim, &p);
}

#[test]
fn standalone_navigation_retains_inputs_and_reset_clears_them() {
    let mut p = Project::default();
    let (child, _, _) = inverter(&mut p, "child", 1);
    let pin = p
        .main_circuit_mut()
        .circuit
        .add_component(Component::new(Kind::Pin, Point::ZERO));
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&p, 1);
    sim.set_input(pin, 1);
    sim.settle().unwrap();
    sim.synchronize(&p, child);
    sim.settle().unwrap();
    sim.synchronize(&p, 1);
    sim.settle().unwrap();
    assert_eq!(sim.input(pin).unwrap().number(), Some(1));
    sim.synchronize(&p, child);
    sim.reset();
    sim.synchronize(&p, 1);
    sim.settle().unwrap();
    assert_eq!(sim.input(pin).unwrap().number(), Some(0));
}
#[test]
fn custom_package_rotation_works_and_visual_edits_preserve_paused_signals() {
    let mut p = Project::default();
    let (child, input, output) = inverter(&mut p, "pack", 4);
    let mut art = p.circuit(child).unwrap().editable_appearance();
    art.facing = Facing::North;
    p.circuit_mut(child).unwrap().circuit.appearance = Some(art);
    let mut instance = p.instance(child, Point::new(200, 200)).unwrap();
    instance.facing = Facing::West;
    let input_index = instance
        .interface
        .ports
        .iter()
        .position(|port| port.pin == input)
        .unwrap();
    let output_index = instance
        .interface
        .ports
        .iter()
        .position(|port| port.pin == output)
        .unwrap();
    let mut source = Component::new(Kind::Constant, instance.ports()[input_index]);
    source.bits = 4;
    source.constant = 10;
    let id = p.main_circuit_mut().circuit.add_component(instance);
    p.main_circuit_mut().circuit.add_component(source);
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&p, p.main);
    sim.settle().unwrap();
    assert_eq!(
        sim.view(&[])
            .unwrap()
            .port_value(id, output_index)
            .unwrap()
            .number(),
        Some(5)
    );
    sim.set_enabled(false);
    let steps = sim.steps();
    let value = sim.view(&[id]).unwrap().port_value(output, 0);
    p.circuit_mut(child)
        .unwrap()
        .circuit
        .appearance
        .as_mut()
        .unwrap()
        .shapes[0]
        .paint
        .fill = Some([100, 150, 200]);
    p.refresh_interfaces(true);
    assert!(!sim.synchronize(&p, p.main));
    assert!(!sim.enabled());
    assert_eq!(sim.steps(), steps);
    assert_eq!(sim.view(&[id]).unwrap().port_value(output, 0), value);
}

#[test]
fn shared_template_matches_synchronization_and_restores_settled_instances() {
    fn shared<T: Send + Sync + Clone>() {}
    shared::<CompiledTemplate>();
    shared::<ProjectCheckpoint>();

    let mut p = Project::default();
    let (inv, _, output) = inverter(&mut p, "inv", 1);
    let mut children = vec![];
    for y in [100, 200] {
        let child = p.instance(inv, Point::new(200, y)).unwrap();
        children.push(p.main_circuit_mut().circuit.add_component(child));
    }
    let c = &mut p.main_circuit_mut().circuit;
    let input = c.add_component(Component::new(Kind::Pin, Point::new(170, 100)));
    c.add_component(Component::new(Kind::Clock, Point::new(20, 300)));
    let p = Arc::new(p);
    let plugins = slew_plugin::Registry::default();
    let template = CompiledTemplate::new(p.clone(), p.main, &plugins).unwrap();
    let new = || ProjectSimulator::from_template(template.clone(), plugins.clone()).unwrap();
    let a = new();
    let b = new();
    assert!(template.estimated_bytes() > size_of::<slew_core::Circuit>());
    assert!(a.estimated_bytes() >= template.initial_runtime_bytes());
    assert_eq!(a.estimated_bytes(), b.estimated_bytes());
    let x = a.view(&[children[0]]).unwrap();
    assert!(std::ptr::eq(&*x.circuit, &p.circuit(inv).unwrap().circuit));
    for y in [
        a.view(&[children[1]]).unwrap(),
        b.view(&[children[0]]).unwrap(),
    ] {
        assert!(std::ptr::eq(&*x.circuit, &*y.circuit));
        assert!(Arc::ptr_eq(&x.network, &y.network));
        assert!(Arc::ptr_eq(
            x.initial_resolution.as_ref().unwrap(),
            y.initial_resolution.as_ref().unwrap()
        ));
        assert!(Arc::ptr_eq(&x.plan, &y.plan));
        let stable = |s: &Simulator| s.stable_template.as_ref().unwrap().clone().unwrap();
        assert!(Arc::ptr_eq(&stable(x), &stable(y)));
    }
    for mut sim in [a, b] {
        let mut reference = ProjectSimulator::default();
        reference.synchronize(&p, p.main);
        assert!(sim.checkpoint().is_err());
        for value in [0, 1, 0] {
            sim.set_input(input, value);
            reference.set_input(input, value);
            assert_eq!(sim.settle().unwrap(), reference.settle().unwrap());
            assert!(sim.is_settled());
            assert_eq!(sim.steps(), reference.steps());
            assert_eq!(sim.diagnostics(&[]).len(), reference.diagnostics(&[]).len());
            for path in reference.states.keys() {
                assert_eq!(
                    sim.view(path).unwrap().values,
                    reference.view(path).unwrap().values
                );
            }
            assert_eq!(
                sim.view(&[children[1]])
                    .unwrap()
                    .port_value(output, 0)
                    .unwrap()
                    .bit(0),
                Bit::Error
            );
        }
        sim.set_enabled(false);
        let saved = sim.checkpoint().unwrap();
        assert!(saved.template().shares_compilation(&template));
        let mut fork = ProjectSimulator::from_checkpoint(&saved, plugins.clone()).unwrap();
        sim.set_input(input, 1);
        let pending = sim.pending_count();
        assert!(pending > 0);
        assert!(sim.checkpoint().is_err());
        let rollback = sim.savepoint().unwrap();
        sim.step_batch().unwrap();
        rollback.rollback(&mut sim).unwrap();
        assert_eq!(sim.pending_count(), pending);
        sim.step_batch().unwrap();
        assert_eq!(fork.input(input).unwrap().number(), Some(0));
        sim.restore(&saved).unwrap();
        assert!(!sim.enabled());
        assert_eq!(sim.input(input), fork.input(input));
        for next in [&mut sim, &mut fork] {
            assert!(next.tick());
            next.settle().unwrap();
            assert_eq!(next.ticks(), 1);
            next.restore(&saved).unwrap();
            assert_eq!(next.ticks(), 0);
            assert_eq!(next.steps(), reference.steps());
        }
    }
}

#[test]
fn parent_diagnostics_resolve_hidden_drives_without_building_child_views() {
    let mut p = Project::default();
    let (child, _, _) = inverter(&mut p, "child", 4);
    let circuit = &mut p.circuit_mut(child).unwrap().circuit;
    // Conflict with the inverter on some inputs. The pull-only net is
    // independent and must produce its own issue even on a clean output.
    let mut driver = Component::new(Kind::Constant, Point::new(180, 100));
    driver.bits = 4;
    driver.constant = 15;
    circuit.add_component(driver);
    let mut pull = Component::new(Kind::PullResistor, Point::new(320, 100));
    pull.bus.pull = slew_core::Pull::Error;
    circuit.add_component(pull);
    circuit.add_component(Component::new(Kind::Tunnel, Point::new(320, 100)));
    let part = p.instance(child, Point::new(200, 100)).unwrap();
    let root = &mut p.main_circuit_mut().circuit;
    let id = root.add_component(part);
    let mut pin = Component::new(Kind::Pin, Point::new(170, 100));
    pin.bits = 4;
    let input = root.add_component(pin);
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&p, p.main);
    for value in [0, 1, 15, 0] {
        sim.set_input(input, value);
        assert_eq!(sim.settle().unwrap().inlined_instances, 1);
        let own = sim.view(&[]).unwrap().diagnostics().len();
        let issues = sim.diagnostics(&[]);
        assert_eq!(sim.views.cached().count(), 0);
        let child_issues = sim.view(&[id]).unwrap().diagnostics();
        assert_eq!(child_issues.len(), 1 + usize::from(value != 0));
        assert_eq!(issues.len(), own + child_issues.len());
        for (parent, child) in issues[own..].iter().zip(child_issues) {
            assert_eq!(parent.problem, child.problem);
            assert_eq!(parent.components, [id]);
            assert!(parent.wires.is_empty());
        }
    }
}

#[test]
fn quiescence_ignores_child_clock_bridges_but_observes_inlined_probes() {
    for probe in [false, true] {
        let mut p = Project::default();
        let (child, _, output) = inverter(&mut p, "inverter", 1);
        if probe {
            p.circuit_mut(child)
                .unwrap()
                .circuit
                .add_component(Component::new(Kind::Probe, Point::new(180, 100)));
        }
        let part = p.instance(child, Point::new(200, 100)).unwrap();
        let root = &mut p.main_circuit_mut().circuit;
        let instance = root.add_component(part);
        root.add_component(Component::new(Kind::Clock, Point::new(170, 100)));
        let mut sim = ProjectSimulator::default();
        sim.synchronize(&p, p.main);
        assert_eq!(sim.settle().unwrap().inlined_instances, 1);
        let before = sim.visible_output_fingerprint();
        let empty = sim.capture_plugin_states(0).unwrap();
        assert_eq!(sim.views.cached().count(), usize::from(probe));
        let read = |s: &ProjectSimulator| s.view(&[instance]).unwrap().port_value(output, 0);
        let old = read(&sim);
        assert!(sim.tick());
        sim.settle().unwrap();
        assert!(!sim.take_state_mutated());
        assert!(!sim.take_plugin_history_mutated());
        assert!(sim.plugin_states_match(&empty));
        assert_eq!(sim.visible_output_fingerprint() != before, probe);
        assert_ne!(old, read(&sim));
    }
}

#[test]
fn quiescence_counts_empty_plugin_states_by_path_and_component_id() {
    use slew_core::plugin::api;
    // An unavailable tool has no state bytes, but its identity still matters.
    let tool = Component::from_plugin(
        api::Component {
            plugin: "missing".into(),
            version: "1".into(),
            tool: api::Tool {
                id: "test".into(),
                name: "Test".into(),
                bounds: [[0, 0], [10, 10]],
                ports: vec![],
                properties: vec![],
                graphics: vec![],
                actions: vec![],
            },
            properties: Default::default(),
        },
        Point::ZERO,
    );
    let mut project = Project::default();
    let child = project.add("child".into()).unwrap();
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&project, project.main);
    let empty = sim.capture_plugin_states(0).unwrap();
    let id = project
        .circuit_mut(child)
        .unwrap()
        .circuit
        .add_component(tool.clone());
    let part = project.instance(child, Point::ZERO).unwrap();
    project.main_circuit_mut().circuit.add_component(part);
    sim.synchronize(&project, project.main);
    let nested = sim.capture_plugin_states(0).unwrap();
    assert!(!sim.plugin_states_match(&empty));
    assert!(sim.plugin_states_match(&nested));
    sim.synchronize(&project, child);
    assert!(!sim.plugin_states_match(&nested));
    let root = sim.capture_plugin_states(0).unwrap();
    let circuit = &mut project.circuit_mut(child).unwrap().circuit;
    circuit.remove(&[id].into());
    let replacement = circuit.add_component(tool);
    sim.synchronize(&project, child);
    assert!(!sim.plugin_states_match(&root));
    project
        .circuit_mut(child)
        .unwrap()
        .circuit
        .remove(&[replacement].into());
    sim.synchronize(&project, child);
    assert!(!sim.plugin_states_match(&root));
    assert!(sim.plugin_states_match(&empty));
}

#[test]
fn quiescence_bounds_the_combined_period_across_active_instances_only() {
    let mut p = Project::default();
    let child = p.add("slow".into()).unwrap();
    let mut slow = Component::new(Kind::Clock, Point::ZERO);
    slow.sequential.low_ticks = 4095;
    p.circuit_mut(child).unwrap().circuit.add_component(slow);
    let instance = p.instance(child, Point::new(200, 100)).unwrap();
    p.main_circuit_mut().circuit.add_component(instance);
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&p, p.main);
    assert_eq!(sim.quiescence_period(), Some(4096));
    let mut fast = Component::new(Kind::Clock, Point::ZERO);
    fast.sequential.high_ticks = 2;
    p.main_circuit_mut().circuit.add_component(fast);
    sim.synchronize(&p, p.main);
    assert_eq!(sim.quiescence_period(), None);
    sim.synchronize(&p, child);
    assert_eq!(sim.quiescence_period(), Some(4096));
}

#[test]
fn lazy_children_are_cached_per_pass_and_checkpointed_without_prior_reads() {
    let mut p = Project::default();
    let (child, _, output) = inverter(&mut p, "child", 1);
    let part = p.instance(child, Point::new(200, 100)).unwrap();
    let c = &mut p.main_circuit_mut().circuit;
    let id = c.add_component(part);
    let input = c.add_component(Component::new(Kind::Pin, Point::new(170, 100)));
    let ram = c.add_component(Component::new(Kind::Ram, Point::new(400, 100)));
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&p, p.main);
    sim.set_defer_visuals(true);
    for value in [0, 1, 0, 1] {
        sim.set_input(input, value);
        assert_eq!(sim.settle().unwrap().inlined_instances, 1);
        sim.sync_visuals(&[id]).unwrap();
        assert!(sim.states[&[id][..]].sim.stable_plan.is_none());
        assert_eq!(sim.views.cached().count(), 0);
    }
    let saved = sim.checkpoint().unwrap();
    let read = |s: &ProjectSimulator| {
        s.view(&[id])
            .unwrap()
            .port_value(output, 0)
            .unwrap()
            .number()
    };
    assert_eq!(read(&sim), Some(0));
    assert_eq!(sim.views.cached().count(), 1);
    sim.set_input(input, 0);
    sim.settle().unwrap();
    assert_eq!(sim.views.cached().count(), 0);
    sim.set_memory_word(&[], ram, 0, 99);
    assert_eq!(read(&sim), Some(1));
    assert!(std::ptr::eq(
        sim.view(&[id]).unwrap(),
        sim.view(&[id]).unwrap()
    ));
    sim.restore(&saved).unwrap();
    assert_eq!(read(&sim), Some(0));
    sim.settle().unwrap();
    sim.set_input(input, 0);
    assert_eq!(read(&sim), Some(0));
    sim.step_batch().unwrap();
    assert_eq!(read(&sim), Some(1));
}

#[test]
fn drained_changes_match_committed_nets_including_lazy_children() {
    let mut project = Project::default();
    let (child, _, output) = inverter(&mut project, "child", 4);
    let part = project.instance(child, Point::new(200, 100)).unwrap();
    let root = &mut project.main_circuit_mut().circuit;
    let id = root.add_component(part);
    let mut pin = Component::new(Kind::Pin, Point::new(170, 100));
    pin.bits = 4;
    pin.pin.three_state = true;
    let input = root.add_component(pin);
    root.add_component(Component::new(Kind::Ground, Point::new(400, 100)));
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&project, project.main);
    let paths: [&[Id]; 2] = [&[id], &[]];
    let full = |sim: &ProjectSimulator| {
        paths.map(|path| {
            sim.view(path)
                .unwrap()
                .signal_nets()
                .map(|n| n.value)
                .collect::<Vec<_>>()
        })
    };
    let mut previous = full(&sim);
    let prefixes = [(paths[0], previous[0].len()), (paths[1], previous[1].len())];
    sim.track_signal_changes(&prefixes).unwrap();
    assert_eq!(sim.settle().unwrap().inlined_instances, 1);
    let targets = [
        (paths[0], output, 0),
        (paths[1], input, 0),
        (paths[0], output, 0),
    ];
    let selection = sim.select_signals(targets).unwrap();
    let mut compare = |sim: &mut ProjectSimulator| {
        let mut seen = std::collections::BTreeSet::new();
        sim.drain_signal_changes(|instance, net, value, ports| {
            assert!(seen.insert((instance, net)));
            assert!(!ports.is_empty());
            previous[instance][net] = value;
        });
        let frame = selection.read(sim).unwrap();
        assert_eq!(sim.views.cached().count(), 0);
        for ((path, component, port), value) in targets.iter().zip(frame.iter()) {
            assert_eq!(
                sim.view(path).unwrap().port_value(*component, *port),
                Some(*value)
            );
        }
        assert_eq!(previous, full(sim));
        sim.drain_signal_changes(|_, _, _, _| panic!("duplicate after drain"));
        seen.len()
    };
    compare(&mut sim);
    let saved = sim.checkpoint().unwrap();
    let baseline = selection.read(&sim).unwrap();
    sim.set_input(input, 5);
    sim.step_batch().unwrap();
    assert_eq!(compare(&mut sim), 4);
    sim.set_input_unknown_at(&[], input);
    sim.settle().unwrap();
    sim.set_input(input, 7);
    sim.settle().unwrap();
    assert_eq!(compare(&mut sim), 4);
    sim.reset();
    sim.settle().unwrap();
    compare(&mut sim);
    sim.restore(&saved).unwrap();
    assert_eq!(selection.read(&sim).unwrap(), baseline);
    sim.track_signal_changes(&prefixes).unwrap();
    sim.set_input_unknown_at(&[], input);
    sim.settle().unwrap();
    compare(&mut sim);
}

#[test]
fn held_segments_are_charged_to_live_and_checkpoint_storage() {
    let mut p = Project::default();
    p.main_circuit_mut().circuit.add_component(Component::new(
        Kind::Plexer(slew_core::Plexer::DisplayDecoder),
        Point::ZERO,
    ));
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&p, p.main);
    sim.settle().unwrap();
    let live = sim.estimated_bytes();
    let saved = sim.checkpoint().unwrap().estimated_bytes();
    let map = &mut sim.states.get_mut(&[][..]).unwrap().sim.display_decoders;
    assert_eq!(map.len(), 1);
    map.clear();
    let bytes = checkpoint::tree_bytes::<Id, [Value; 7]>(1);
    assert_eq!(live - sim.estimated_bytes(), bytes);
    assert_eq!(saved - sim.checkpoint().unwrap().estimated_bytes(), bytes);
}

#[test]
fn explains_split_bits_in_repeated_inline_and_scheduled_instances() {
    for bridged in [false, true] {
        let mut p = Project::default();
        let child = p.add("Split".into()).unwrap();
        let c = &mut p.circuit_mut(child).unwrap().circuit;
        let mut split = Component::new(Kind::Splitter, Point::new(200, 100));
        split.bits = 4;
        let points = split.ports();
        let splitter = c.add_component(split);
        let mut input = Component::new(Kind::Pin, points[0]);
        input.bits = 4;
        let pin = c.add_component(input);
        let mut output = Component::new(Kind::Pin, points[4]);
        output.output = true;
        output.facing = Facing::West;
        let out = c.add_component(output);
        if bridged {
            c.add_component(Component::new(Kind::Register, Point::new(500, 300)));
        }
        p.refresh_interfaces(false);
        let mut ids = vec![];
        for y in [100, 300] {
            let part = p.instance(child, Point::new(200, y)).unwrap();
            let index = |id| {
                part.interface
                    .ports
                    .iter()
                    .position(|p| p.pin == id)
                    .unwrap()
            };
            let mut src = Component::new(Kind::Pin, part.ports()[index(pin)]);
            src.bits = 4;
            let port = index(out);
            let c = &mut p.main_circuit_mut().circuit;
            ids.push((c.add_component(part), port, c.add_component(src)));
        }
        let mut sim = ProjectSimulator::default();
        sim.synchronize(&p, p.main);
        sim.set_input(ids[1].2, 8);
        assert_eq!(
            sim.settle().unwrap().inlined_instances,
            if bridged { 0 } else { 2 }
        );
        for (i, &(instance, port, src)) in ids.iter().enumerate() {
            let graph = sim.explain(&[], (instance, port), &[0], 12, 128).unwrap();
            assert!(graph.truncated.is_empty());
            assert!(
                graph
                    .nodes
                    .iter()
                    .all(|n| n.path.is_empty() || n.path == [instance])
            );
            assert!(graph.nodes.iter().any(|n| n.component == splitter
                && n.path == [instance]
                && n.role == "alias"
                && n.bit == 3
                && n.inlined != bridged));
            assert!(graph.nodes.iter().any(|n| n.component == src
                && n.path.is_empty()
                && n.bit == 3
                && n.drive == Some(if i == 0 { Bit::Zero } else { Bit::One })));
            for relation in ["child_output", "splitter_drive", "parent_input"] {
                assert!(graph.edges.iter().any(|e| e.relation == relation));
            }
            assert_eq!(
                graph,
                sim.explain(&[], (instance, port), &[0], 12, 128).unwrap()
            );
        }
    }
}

#[test]
fn distinguishes_contention_floating_width_faults_and_storage_without_time_changes() {
    let mut p = Project::default();
    let c = &mut p.main_circuit_mut().circuit;
    let a = c.add_component(Component::new(Kind::Pin, Point::ZERO));
    let b = c.add_component(Component::new(Kind::Pin, Point::ZERO));
    let floating = c.add_component(Component::new(Kind::Led, Point::new(200, 0)));
    let mut wide = Component::new(Kind::Pin, Point::new(300, 0));
    wide.bits = 4;
    let mismatch = c.add_component(wide);
    c.add_component(Component::new(Kind::Led, Point::new(300, 0)));
    let reg = c.add_component(Component::new(Kind::Register, Point::new(500, 0)));
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&p, p.main);
    sim.set_input(b, 1);
    sim.settle().unwrap();
    for (id, expected) in [
        (a, "conflicting_drives"),
        (floating, "floating_input"),
        (mismatch, "width_mismatch"),
    ] {
        let g = sim.explain(&[], (id, 0), &[0], 12, 128).unwrap();
        assert_eq!(g.nodes[0].finding, Some(expected));
    }
    let g = sim.explain(&[], (reg, 0), &[0], 12, 128).unwrap();
    assert!(
        g.nodes
            .iter()
            .any(|n| n.stop == Some(crate::explain::Stop::Storage))
    );
    sim.set_enabled(false);
    sim.set_input(a, 1);
    let before = (
        sim.ticks(),
        sim.steps(),
        sim.pending_count(),
        sim.view(&[]).unwrap().stored_value(reg),
    );
    assert!(before.2 > 0);
    for (depth, nodes, reason) in [(0, 8, "max_depth"), (5, 1, "max_nodes")] {
        let g = sim.explain(&[], (a, 0), &[0], depth, nodes).unwrap();
        assert!(g.truncated.contains(reason));
        assert!(g.nodes.len() <= nodes);
    }
    assert_eq!(
        before,
        (
            sim.ticks(),
            sim.steps(),
            sim.pending_count(),
            sim.view(&[]).unwrap().stored_value(reg)
        )
    );
}

#[test]
fn explanation_labels_only_back_edges_as_cycles() {
    let mut p = Project::default();
    let c = &mut p.main_circuit_mut().circuit;
    let mut gate = Component::new(Kind::Gate(Gate::And), Point::new(200, 100));
    gate.gate_options.inputs = 2;
    let ports = gate.ports();
    let id = c.add_component(gate);
    c.add_wire(ports[1], ports[2]).unwrap();
    let a = c.add_component(Component::new(Kind::Pin, ports[1]));
    let loop_id = c.add_component(Component::new(Kind::Gate(Gate::Not), Point::new(500, 0)));
    let contacts = c.component(loop_id).unwrap().ports();
    c.add_wire(contacts[0], contacts[1]).unwrap();
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&p, p.main);
    let _ = sim.settle();
    let g = sim.explain(&[], (id, 0), &[0], 16, 64).unwrap();
    assert!(
        g.edges
            .iter()
            .any(|e| e.shared && g.nodes[e.to].component == a)
    );
    assert!(!g.edges.iter().any(|e| e.cycle));
    let g = sim.explain(&[], (loop_id, 0), &[0], 16, 64).unwrap();
    assert!(g.edges.iter().any(|e| e.cycle && !e.shared));
}

#[test]
fn explanations_bound_fanout_and_distinguish_pull_witnesses() {
    let mut p = Project::default();
    let c = &mut p.main_circuit_mut().circuit;
    let id = c.add_component(Component::new(Kind::Led, Point::ZERO));
    for pull in [slew_core::Pull::One, slew_core::Pull::Zero] {
        let mut resistor = Component::new(Kind::PullResistor, Point::ZERO);
        resistor.bus.pull = pull;
        c.add_component(resistor);
    }
    let crowded = Point::new(300, 0);
    let bus = c.add_component(Component::new(Kind::Led, crowded));
    for _ in 0..256 {
        c.add_component(Component::new(Kind::Pin, crowded));
    }
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&p, p.main);
    sim.settle().unwrap();
    let result = sim.explain(&[], (id, 0), &[0], 4, 8).unwrap();
    assert_eq!(result.nodes[0].finding, Some("conflicting_pulls"));
    assert_eq!(result.nodes.iter().filter(|n| n.role == "pull").count(), 2);
    let crowded = sim.explain(&[], (bus, 0), &[0], 4, 8).unwrap();
    assert_eq!(crowded.nodes.len(), 8);
    assert!(crowded.truncated.contains("max_nodes"));
}

#[test]
fn w9_explanation_separates_document_lookup_from_state() {
    use crate::explain::Stop;
    for (kind, expected) in [
        (Kind::Rom, Stop::Rom),
        (Kind::PlaRom, Stop::Rom),
        (Kind::Ram, Stop::Storage),
        (Kind::Random, Stop::Storage),
        (Kind::Register, Stop::Storage),
    ] {
        let mut project = Project::default();
        let id = project
            .main_circuit_mut()
            .circuit
            .add_component(Component::new(kind, Point::ZERO));
        let mut sim = ProjectSimulator::default();
        sim.synchronize(&project, project.main);
        sim.settle().unwrap();
        let graph = sim.explain(&[], (id, 0), &[0], 12, 128).unwrap();
        assert!(
            graph.nodes.iter().any(|n| n.stop == Some(expected)),
            "{kind:?} {graph:?}"
        );
    }
}
