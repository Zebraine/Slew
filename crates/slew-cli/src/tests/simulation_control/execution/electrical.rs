use super::*;
use slew_core::{Circuit, Facing, Id, Pull};

fn check(s: &mut Session, scope: &str) -> Value {
    s.call("project_check", json!({"scope":scope,"detail":"all"}))
        .unwrap()
}

fn findings<'a>(result: &'a Value, code: &str) -> Vec<&'a Value> {
    result["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["code"] == code)
        .collect()
}

fn label(c: &mut Circuit, p: Point, bits: u8, name: &str) {
    let mut t = Component::new(Kind::Tunnel, p);
    t.label = name.into();
    t.bits = bits;
    c.add_component(t);
}

fn pin(c: &mut Circuit, p: Point, bits: u8, output: bool) {
    let mut pin = Component::new(Kind::Pin, p);
    pin.bits = bits;
    pin.output = output;
    if output {
        pin.facing = Facing::West;
    }
    c.add_component(pin);
}

// Wire two occurrences of a single definition in series with a parent gate.
fn ring(p: &mut Project, child: Id, bits: u8) -> Vec<Id> {
    let mut ids = vec![];
    for (x, input, output) in [(300, "A", "B"), (500, "B", "C")] {
        let inst = p.instance(child, Point::new(x, 100)).unwrap();
        let c = &mut p.main_circuit_mut().circuit;
        let out = inst.interface.ports.iter().position(|p| p.output).unwrap();
        let ports = inst.ports();
        ids.push(c.add_component(inst));
        label(c, ports[out], bits, output);
        label(c, ports[1 - out], bits, input);
    }
    let c = &mut p.main_circuit_mut().circuit;
    let mut gate = component(Kind::Gate(Gate::Not), 100, 100);
    gate.bits = bits;
    label(c, gate.ports()[0], bits, "A");
    label(c, gate.ports()[1], bits, "C");
    c.add_component(gate);
    ids
}

#[test]
fn w6_rooted_cycles_are_closed_and_definition_findings_are_unique() {
    let mut p = Project::default();
    let child = p.add("Cell".into()).unwrap();
    let unused = p.add("Unused".into()).unwrap();
    p.circuit_mut(unused)
        .unwrap()
        .circuit
        .add_component(component(Kind::Led, 0, 0));
    let c = &mut p.circuit_mut(child).unwrap().circuit;
    let gate = component(Kind::Gate(Gate::Not), 200, 200);
    pin(c, gate.ports()[1], 1, false);
    pin(c, gate.ports()[0], 1, true);
    c.add_component(gate);
    c.add_component(component(Kind::Led, 500, 200));
    let ids = ring(&mut p, child, 1);
    let mut s = open_project(&native(p));
    let local = check(&mut s, "definition");
    assert_eq!(
        local,
        s.call("project_check", json!({"detail":"all"})).unwrap()
    );
    assert_eq!(local["analysis"], "conservative_local_dependencies");
    assert_eq!(local["cycles"], json!([]));
    assert_eq!(findings(&local, "floating_input").len(), 2);
    assert_eq!(
        local["boundaries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|b| b["kind"] == "subcircuit" && b["instance_path"] == json!([]))
            .count(),
        2
    );
    let hierarchy = check(&mut s, "hierarchy");
    assert_eq!(hierarchy, check(&mut s, "hierarchy"));
    assert_eq!(hierarchy["analysis"], "conservative_hierarchy_dependencies");
    let project = &s.service.sessions[&s.id].project;
    let child = project.named("Cell").unwrap().id;
    let root = project.main;
    let floats = findings(&hierarchy, "floating_input");
    assert_eq!(floats.len(), 1);
    assert_eq!(floats[0]["circuit_id"], child);
    let feedback = findings(&hierarchy, "combinational_feedback");
    assert_eq!(feedback.len(), 1);
    assert_eq!(feedback[0]["cross_sheet"], true);
    assert_eq!(feedback[0]["root_circuit_id"], root);
    assert_eq!(
        feedback[0]["circuit_ids"],
        json!([root.min(child), root.max(child)])
    );
    assert_eq!(
        feedback[0]["instance_paths"],
        json!([[], [ids[0]], [ids[1]]])
    );
    let cycle = &hierarchy["cycles"][0];
    assert_eq!(cycle["instance_paths"], feedback[0]["instance_paths"]);
    let path = cycle["path"].as_array().unwrap();
    assert_eq!(path.iter().filter(|e| e["kind"] == "interface").count(), 4);
    for (i, edge) in path.iter().enumerate() {
        assert_eq!(edge["to"], path[(i + 1) % path.len()]["from"]);
        let from = &edge["from"];
        assert!(from["instance_path"].is_array());
        for key in ["circuit_id", "component", "port", "bit", "net_id"] {
            assert!(from[key].is_u64());
        }
    }
    let single = s
        .call(
            "project_check",
            json!({"scope":"hierarchy","circuit":"Cell","detail":"cycles"}),
        )
        .unwrap();
    assert_eq!(single["cycles"], json!([]));
    assert_eq!(single["boundaries"][0]["kind"], "external_input");
    assert_eq!(single["boundaries"][0]["instance_path"], json!([]));
}

#[test]
fn w6_width_errors_retain_physical_pulls_without_aliases() {
    let mut p = Project::default();
    let c = &mut p.main_circuit_mut().circuit;
    pin(c, Point::ZERO, 4, false);
    c.add_component(component(Kind::Led, 0, 0));
    for pull in [Pull::Zero, Pull::One] {
        let mut r = component(Kind::PullResistor, 0, 0);
        r.bus.pull = pull;
        c.add_component(r);
    }
    let mut s = open_project(&native(p));
    for scope in ["definition", "hierarchy"] {
        let out = check(&mut s, scope);
        assert_eq!(out["summary"], json!({"errors":1,"warnings":1}));
        let mismatch = findings(&out, "width_mismatch")[0];
        let gap = &out["coverage_gaps"][0];
        assert_eq!(gap["kind"], "width_mismatch");
        assert_eq!(gap["net_id"], mismatch["net_id"]);
        assert_eq!(gap["instance_path"], json!([]));
        assert_eq!(mismatch["skipped_checks"], gap["skipped_checks"]);
        assert!(
            gap["skipped_checks"]
                .as_array()
                .unwrap()
                .contains(&json!("multiple_drivers"))
        );
        for d in [mismatch, findings(&out, "opposing_pulls")[0]] {
            assert_eq!(d["widths"], json!([1, 4]));
            assert_eq!(d["endpoints"].as_array().unwrap().len(), 4);
            assert_eq!(d["pulls"][0]["value"], "zero");
            assert_eq!(d["pulls"][1]["value"], "one");
            assert!(d["pulls"][0].get("bit").is_none());
            for k in ["aliases", "bits", "bit_indices"] {
                assert!(d.get(k).is_none());
            }
        }
        let compact = s.call("project_check", json!({"scope":scope})).unwrap();
        assert_eq!(
            compact["diagnostics"][0]["skipped_checks"],
            gap["skipped_checks"]
        );
        assert_eq!(compact["diagnostics"][0]["widths"], json!([1, 4]));
        assert!(compact["diagnostics"][0].get("bits").is_none());
    }
}

#[test]
fn w6_nested_release_evidence_stops_at_mismatch_and_distinguishes_pulls() {
    let mut p = Project::default();
    let child = p.add("Source".into()).unwrap();
    let mid = p.add("Wrapper".into()).unwrap();
    let c = &mut p.circuit_mut(child).unwrap().circuit;
    for x in [100, 300, 500, 700, 900] {
        pin(c, Point::new(x, 100), 1, true);
    }
    c.add_component(component(Kind::Gate(Gate::Not), 100, 100));
    c.add_component(component(Kind::ControlledBuffer, 300, 100));
    pin(c, Point::new(500, 100), 2, false);
    c.add_component(component(Kind::PullResistor, 700, 100));
    let inst = p.instance(child, Point::new(100, 100)).unwrap();
    let c = &mut p.circuit_mut(mid).unwrap().circuit;
    for (port, pin_def) in inst.ports().into_iter().zip(&inst.interface.ports) {
        if pin_def.output {
            pin(c, port, 1, true);
        }
    }
    c.add_component(inst);
    let wrapper = p.instance(mid, Point::new(300, 300)).unwrap();
    let c = &mut p.main_circuit_mut().circuit;
    let ports = wrapper.ports();
    c.add_component(wrapper);
    for point in ports {
        c.add_component(Component::new(Kind::Ground, point));
    }
    let mut s = open_project(&native(p));
    for scope in ["definition", "hierarchy"] {
        let result = check(&mut s, scope);
        let mut modes = vec![];
        for code in ["multiple_drivers", "conditional_contention"] {
            for d in findings(&result, code) {
                assert_eq!(d["circuit_id"], s.service.sessions[&s.id].project.main);
                assert_eq!(d["bit_indices"], json!([0]));
                let drivers = d["aliases"][0]["drivers"].as_array().unwrap();
                assert!(drivers.iter().any(|d| d["release_capability"] == "never"));
                let source = drivers.iter().find(|d| d["component_id"] == 1).unwrap();
                modes.push(source["release_capability"].as_str().unwrap());
            }
        }
        modes.sort();
        if scope == "definition" {
            assert_eq!(modes, ["unknown"; 5]);
            assert!(findings(&result, "multiple_drivers").is_empty());
        } else {
            assert_eq!(modes, ["never", "never", "possible", "possible", "unknown"]);
            assert_eq!(findings(&result, "multiple_drivers").len(), 2);
            assert_eq!(findings(&result, "conditional_contention").len(), 3);
            assert_eq!(result["coverage_gaps"][0]["instance_path"], json!([1, 6]));
        }
    }
}

#[test]
fn w6_opaque_plugin_breaks_feedback_and_keeps_conditional_contention() {
    let (_modules, mut source, tool) = super::super::action_project::plugin_tool(
        slew_plugin_fixtures::registers(),
        "register-file",
    );
    source.path = "absent.wasm".into();
    let mut p = Project::default();
    p.plugin_sources.push(source);
    let child = p.add("BlackBox".into()).unwrap();
    let c = &mut p.circuit_mut(child).unwrap().circuit;
    let plugin = Component::from_plugin(tool, Point::new(300, 200));
    let width = plugin.port_width(0).unwrap();
    let data = (0..plugin.ports().len())
        .find(|&i| !plugin.drives_port(i) && plugin.port_width(i) == Some(width))
        .unwrap();
    pin(c, plugin.ports()[data], width, false);
    pin(c, plugin.ports()[0], width, true);
    let mut driver = Component::new(Kind::ControlledBuffer, plugin.ports()[0]);
    driver.bits = width;
    c.add_component(driver);
    c.add_component(plugin);
    let ids = ring(&mut p, child, width);
    let c = &mut p.main_circuit_mut().circuit;
    let mut second = component(Kind::ControlledBuffer, 100, 500);
    second.bits = width;
    c.add_component(second);
    label(c, Point::new(100, 500), width, "B");
    let mut s = open_project(&native(p));
    let result = check(&mut s, "hierarchy");
    assert_eq!(result["cycles"], json!([]));
    assert_eq!(findings(&result, "plugin_unavailable").len(), 1);
    assert!(findings(&result, "unpulled_tri_state").is_empty());
    assert!(findings(&result, "multiple_drivers").is_empty());
    let ds = findings(&result, "conditional_contention");
    assert_eq!(ds.len(), 2);
    assert_eq!(result["tri_state_summary"]["total_warnings"], 0);
    for d in ds {
        assert_eq!(d["release_classification"], "variable_or_unknown");
        assert!(
            d["root_sources"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["circuit_name"] == "BlackBox"
                    && r["kind"] == Kind::Plugin.name()
                    && r["release_capability"] == "unknown"
                    && r["constant_enabled"] == false)
        );
        let drivers = d["aliases"][0]["drivers"].as_array().unwrap();
        assert!(drivers.iter().any(|d| d["release_capability"] == "unknown"));
        assert!(
            drivers
                .iter()
                .any(|d| d["release_capability"] == "possible")
        );
    }
    for id in ids {
        assert!(
            result["boundaries"]
                .as_array()
                .unwrap()
                .iter()
                .any(|b| b["kind"] == "plugin" && b["instance_path"] == json!([id]))
        );
    }
}

#[test]
fn w6_limits_and_invalid_projects_echo_scope_and_explain_gaps() {
    for (depth, instances, field) in [(33, 1, "hierarchy.depth"), (1, 1024, "hierarchy.instances")]
    {
        let mut p = Project::default();
        let mut parent = p.main;
        for level in 0..depth {
            let child = p.add(format!("Cell{level}")).unwrap();
            for i in 0..instances {
                let inst = p.instance(child, Point::new(i * 100, 0)).unwrap();
                p.circuit_mut(parent).unwrap().circuit.add_component(inst);
            }
            parent = child;
        }
        let mut s = open_project(&native(p));
        let r = check(&mut s, "hierarchy");
        assert_eq!(r["scope"], "hierarchy");
        assert_eq!(r["ok"], false);
        assert_eq!(r["diagnostics"][0]["code"], "hierarchy_limit");
        assert_eq!(r["coverage_gaps"][0]["field"], field);
        assert_eq!(
            r["coverage_gaps"][0]["instance_path"]
                .as_array()
                .unwrap()
                .len(),
            depth
        );
        let session = s.service.sessions.get_mut(&s.id).unwrap();
        std::sync::Arc::make_mut(&mut session.project)
            .circuits
            .pop();
        for scope in ["definition", "hierarchy"] {
            let r = check(&mut s, scope);
            assert_eq!(r["scope"], scope);
            assert_eq!(r["diagnostics"][0]["code"], "invalid_project");
            assert_eq!(r["coverage_gaps"][0]["kind"], "invalid_project");
            assert_eq!(r["cycles"], json!([]));
        }
    }
}

#[test]
fn w6_open_pin_and_switch_release_but_gates_do_not() {
    let mut p = Project::default();
    let c = &mut p.main_circuit_mut().circuit;
    let mut input = component(Kind::Pin, 100, 100);
    input.pin.three_state = true;
    c.add_component(input);
    c.add_component(component(Kind::Switch, 100, 100));
    c.add_component(component(Kind::Gate(Gate::Not), 400, 100));
    c.add_component(component(Kind::Constant, 400, 100));
    c.add_component(component(Kind::ControlledInverter, 400, 100));
    let mut s = open_project(&native(p));
    let local = check(&mut s, "definition");
    assert_eq!(
        local["diagnostics"],
        check(&mut s, "hierarchy")["diagnostics"]
    );
    assert_eq!(findings(&local, "conditional_contention").len(), 2);
    let unpulled = findings(&local, "unpulled_tri_state");
    assert_eq!(unpulled.len(), 1);
    assert_eq!(unpulled[0]["components"], json!([1, 2]));
    assert!(
        unpulled[0]["aliases"][0]["drivers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|d| d["release_capability"] == "possible")
    );
    let conflict = findings(&local, "multiple_drivers");
    assert_eq!(conflict.len(), 1);
    assert_eq!(conflict[0]["components"], json!([3, 4]));
    assert_eq!(
        conflict[0]["aliases"][0]["drivers"][0]["release_capability"],
        "never"
    );
}

#[test]
fn w6_direct_pin_loop_has_unknown_release_and_stateful_child_cuts_it() {
    for storage in [false, true] {
        let mut p = Project::default();
        let child = p.add("Pass".into()).unwrap();
        let c = &mut p.circuit_mut(child).unwrap().circuit;
        let mut register = component(Kind::Register, 200, 100);
        register.bits = 1;
        pin(c, register.ports()[1], 1, false);
        pin(c, register.ports()[0], 1, true);
        if storage {
            c.add_component(register);
        } else {
            c.add_wire(register.ports()[1], register.ports()[0]);
        }
        let inst = p.instance(child, Point::new(400, 100)).unwrap();
        let c = &mut p.main_circuit_mut().circuit;
        for point in inst.ports() {
            label(c, point, 1, "link");
        }
        let id = c.add_component(inst);
        c.add_component(component(Kind::ControlledBuffer, 700, 100));
        label(c, Point::new(700, 100), 1, "link");
        let mut s = open_project(&native(p));
        let r = check(&mut s, "hierarchy");
        let drivers = findings(&r, "conditional_contention")[0]["aliases"][0]["drivers"]
            .as_array()
            .unwrap();
        let capability =
            &drivers.iter().find(|d| d["component_id"] == id).unwrap()["release_capability"];
        if storage {
            assert_eq!(capability, "possible");
            assert_eq!(r["cycles"], json!([]));
            assert_eq!(r["boundaries"][0]["kind"], "state");
            assert_eq!(r["boundaries"][0]["instance_path"], json!([id]));
            assert_eq!(findings(&r, "unpulled_tri_state").len(), 3);
        } else {
            assert_eq!(capability, "unknown");
            assert_eq!(r["cycles"][0]["cross_sheet"], true);
            assert!(findings(&r, "unpulled_tri_state").is_empty());
        }
    }
}

#[test]
fn w6_expanded_items_and_stale_bindings_have_separate_gaps() {
    let mut p = Project::default();
    let id = p.add("Leaf".into()).unwrap();
    let child = &mut p.circuit_mut(id).unwrap().circuit;
    for i in 0..65 {
        child.add_component(component(Kind::Ground, 100 * i, 100));
    }
    for i in 0..1000 {
        let inst = p.instance(id, Point::new(100 * i, 0)).unwrap();
        p.main_circuit_mut().circuit.add_component(inst);
    }
    let mut s = open_project(&native(p));
    let r = check(&mut s, "hierarchy");
    assert_eq!(r["diagnostics"][0]["code"], "hierarchy_limit");
    assert_eq!(r["coverage_gaps"][0]["field"], "hierarchy.items");
    let session = s.service.sessions.get_mut(&s.id).unwrap();
    let project = std::sync::Arc::make_mut(&mut session.project);
    project.main_circuit_mut().circuit.components.truncate(1);
    let child = project.named("Leaf").unwrap().id;
    pin(
        &mut project.circuit_mut(child).unwrap().circuit,
        Point::ZERO,
        1,
        true,
    );
    let r = check(&mut s, "hierarchy");
    assert_eq!(r["diagnostics"][0]["code"], "invalid_project");
    assert_eq!(r["coverage_gaps"][0]["field"], "interface");
    assert_eq!(r["coverage_gaps"][0]["component"], 1);
}

#[test]
fn w6_local_feedback_in_repeated_instances_preserves_distinct_paths() {
    let mut p = Project::default();
    let id = p.add("Loops".into()).unwrap();
    let child = &mut p.circuit_mut(id).unwrap().circuit;
    let gate = component(Kind::Gate(Gate::Not), 200, 200);
    child.add_wire(gate.ports()[0], gate.ports()[1]);
    child.add_component(gate);
    for x in [100, 300] {
        let inst = p.instance(id, Point::new(x, 0)).unwrap();
        p.main_circuit_mut().circuit.add_component(inst);
    }
    let mut s = open_project(&native(p));
    let local = check(&mut s, "definition");
    assert_eq!(local["cycles"].as_array().unwrap().len(), 1);
    assert_eq!(
        local["cycles"][0]["path"][0]["from"]["instance_path"],
        json!([])
    );
    let hierarchy = check(&mut s, "hierarchy");
    let cycles = hierarchy["cycles"].as_array().unwrap();
    assert_eq!(cycles.len(), 2);
    assert_ne!(cycles[0]["instance_paths"], cycles[1]["instance_paths"]);
    for cycle in cycles {
        assert_eq!(cycle["cross_sheet"], false);
        assert_eq!(
            cycle["members"][0]["instance_path"],
            cycle["instance_paths"][0]
        );
        assert_eq!(cycle["circuit_id"], local["cycles"][0]["circuit_id"]);
    }
}

#[test]
fn release_controls_distinguish_constant_and_variable_register_selects() {
    for (source, high, expected) in [
        (Kind::Constant, true, Some(1)),
        (Kind::Power, true, Some(1)),
        (Kind::Pin, true, None),
        (Kind::Ground, false, Some(0)),
        (Kind::Power, false, Some(1)),
    ] {
        let mut p = Project::default();
        let c = &mut p.main_circuit_mut().circuit;
        let mut reg = component(Kind::Register, 200, 100);
        reg.sequential.select_high = high;
        let sel = reg.ports()[4];
        let id = c.add_component(reg);
        c.add_component(Component::new(source, sel));
        let mut s = open_project(&native(p));
        for detail in ["ports", "all", "cycles"] {
            let result = s.call("project_check", json!({"detail":detail})).unwrap();
            let warnings = findings(&result, "unpulled_tri_state");
            assert_eq!(warnings.len(), 1);
            if detail == "cycles" {
                assert!(warnings[0].get("release_controls").is_none());
                continue;
            }
            let active = u8::from(high);
            let mut control = json!({"component_id":id,"control_port":4,"control_port_name":"sel","active_level":active,"constant_enabled":expected==Some(active)});
            if let Some(value) = expected {
                control["tied_constant"] = value.into();
            }
            assert_eq!(warnings[0]["release_controls"], json!([control]));
        }
    }
}

#[test]
fn tri_state_groups_follow_tied_and_variable_sources_through_instances() {
    let mut p = Project::default();
    let child = p.add("Drivers".into()).unwrap();
    let c = &mut p.circuit_mut(child).unwrap().circuit;
    for (index, control) in [Some(Kind::Power), Some(Kind::Pin), None]
        .into_iter()
        .enumerate()
    {
        let mut driver = component(Kind::ControlledBuffer, 200, 100 + index as i32 * 100);
        driver.bits = 8;
        pin(c, driver.position, 8, true);
        if let Some(kind) = control {
            c.add_component(Component::new(kind, driver.ports()[2]));
        }
        c.add_component(driver);
    }
    for x in [300, 500] {
        let inst = p.instance(child, Point::new(x, 100)).unwrap();
        let c = &mut p.main_circuit_mut().circuit;
        for (port, def) in inst.ports().into_iter().zip(&inst.interface.ports) {
            if !def.output {
                c.add_component(Component::new(Kind::Power, port));
            }
        }
        c.add_component(inst);
    }
    let mut s = open_project(&native(p));
    let loaded = &s.service.sessions[&s.id].project;
    let child = loaded.named("Drivers").unwrap().id;
    let mut both = [loaded.main, child];
    both.sort();
    for (scope, copies) in [("definition", 1), ("hierarchy", 3)] {
        let result = s.call("project_check", json!({"scope":scope})).unwrap();
        let summary = &result["tri_state_summary"];
        assert_eq!(summary["total_warnings"], 3 * copies);
        assert_eq!(summary["tied_active_warnings"], copies);
        assert_eq!(summary["variable_or_unknown_warnings"], 2 * copies);
        let warnings = findings(&result, "unpulled_tri_state");
        let groups = summary["groups"].as_array().unwrap();
        assert_eq!(groups.len(), 3);
        for group in groups {
            assert_eq!(group["warning_count"], copies);
            assert_eq!(
                group["sample_nets"].as_array().unwrap().len(),
                copies as usize
            );
            assert_eq!(
                group["affected_circuits"],
                if copies == 1 {
                    json!([child])
                } else {
                    json!(both)
                }
            );
            let source = &group["root_source"];
            assert_eq!(source["circuit_id"], child);
            assert_eq!(source["kind"], Kind::ControlledBuffer.name());
            assert_eq!(source["port"], 0);
            assert_eq!(group["release_capability"], "possible");
            for sample in group["sample_nets"].as_array().unwrap() {
                let d = warnings
                    .iter()
                    .find(|d| {
                        d["circuit_id"] == sample["circuit_id"] && d["net_id"] == sample["net_id"]
                    })
                    .unwrap();
                assert_eq!(d["propagated"], d["circuit_id"] != child);
                assert_eq!(d["release_classification"], group["classification"]);
                assert_eq!(d["root_sources"].as_array().unwrap().len(), 1);
                let root = &d["root_sources"][0];
                assert_eq!(root["component_id"], source["component_id"]);
                assert_eq!(
                    root["constant_enabled"],
                    group["classification"] == "tied_active"
                );
                assert_eq!(root["release_capability"], "possible");
            }
        }
        assert_eq!(summary, &check(&mut s, scope)["tri_state_summary"]);
    }
}

#[test]
fn floating_output_bridge_has_no_invented_root_driver() {
    let mut p = Project::default();
    let child = p.add("Floating".into()).unwrap();
    pin(
        &mut p.circuit_mut(child).unwrap().circuit,
        Point::ZERO,
        1,
        true,
    );
    let inst = p.instance(child, Point::ZERO).unwrap();
    p.main_circuit_mut().circuit.add_component(inst);
    let mut s = open_project(&native(p));
    let result = check(&mut s, "hierarchy");
    let d = findings(&result, "unpulled_tri_state")[0];
    assert_eq!(d["propagated"], true);
    assert_eq!(d["root_sources"], json!([]));
    assert_eq!(d["release_classification"], "variable_or_unknown");
    let group = &result["tri_state_summary"]["groups"][0];
    assert_eq!(group["root_source"], Value::Null);
    assert_eq!(group["release_capability"], "unknown");
    assert_eq!(group["warning_count"], 1);
}
