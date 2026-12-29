use super::{COUNTER, component, memory_project, native, session};
use serde_json::{Value, json};
use slew_core::{Arithmetic, Gate, Kind, Point, Project};

#[test]
fn w9_select_a_unique_signal_or_return_every_candidate() {
    let mut p = Project::default();
    let mut multi = vec![];
    let mut single = vec![];
    for n in [1, 2] {
        let id = p.add(format!("Child{n}")).unwrap();
        for y in 0..n {
            let mut pin = component(Kind::Pin, 0, 50 * y);
            pin.output = true;
            p.circuit_mut(id).unwrap().circuit.add_component(pin);
        }
        let instance = p.instance(id, Point::new(n * 300, 0)).unwrap();
        let id = p.main_circuit_mut().circuit.add_component(instance);
        if n == 1 {
            single.push(id)
        } else {
            multi.push(id)
        }
    }
    let c = &mut p.main_circuit_mut().circuit;
    for kind in [
        Kind::Arithmetic(Arithmetic::Adder),
        Kind::Counter,
        Kind::Splitter,
        Kind::Ram,
    ] {
        multi.push(c.add_component(component(kind, multi.len() as i32 * 400, 400)));
    }
    for kind in [
        Kind::Pin,
        Kind::Probe,
        Kind::Gate(Gate::Not),
        Kind::Register,
    ] {
        single.push(c.add_component(component(kind, single.len() as i32 * 400, 800)));
    }
    let mut sim = session(&native(p.clone()));
    let state = sim
        .call("simulation_state", json!({"watch":single}))
        .unwrap();
    assert_eq!(state["watch"].as_array().unwrap().len(), single.len());
    for id in multi {
        let part = p.main_circuit().circuit.component(id).unwrap();
        let err = sim
            .call("simulation_explain", json!({"target":id}))
            .unwrap_err();
        assert_eq!(err.code, "ambiguous_target");
        let ports = err.details["candidates"].as_array().unwrap();
        assert_eq!(ports.len(), part.local_ports().len());
        for (index, port) in ports.iter().enumerate() {
            assert_eq!(
                *port,
                json!({"index":index,"name":part.port_name(index),"bits":part.port_width(index),"role":part.port_role(index)})
            );
        }
        let explicit = sim
            .call("simulation_explain", json!({"target":{"id":id,"port":0}}))
            .unwrap();
        assert_eq!(explicit["resolved_target"]["port"], 0);
    }
}

#[test]
fn w9_selection_preserves_deadline_leaves_and_prioritizes_explicit_targets() {
    let mut sim = session(COUNTER);
    let until = json!({"all":[{"target":1,"op":"has_e"},{"target":1,"op":"is_known"},{"target":3,"op":"has_x"}]});
    let mut test = |options: Value| {
        sim.call("simulation_test",json!({
        "steps":[{"run":{"ticks":2,"until":until}}],"watch":[3,1],"explain_on_failure":options
    })).unwrap()
    };
    let strict = test(json!(true));
    let failure = &strict["failure"];
    assert_eq!(failure["explanation_stop"], "ambiguous_deadline_leaves");
    assert_eq!(
        failure["explanation_candidates"],
        json!([{"index":0,"target":1},{"index":2,"target":3}])
    );
    assert!(failure.get("explanation").is_none());
    for (options, expected) in [
        (json!({"selection":"first_unmatched_leaf"}), 1),
        (json!({"target":3,"selection":"first_unmatched_leaf"}), 3),
        (json!({"target":2}), 0),
    ] {
        let case = test(options);
        assert_eq!(case["watch"], strict["watch"]);
        let other = &case["failure"];
        assert_eq!(other["deadline"], failure["deadline"]);
        if expected == 0 {
            assert_eq!(other["explanation_error"]["code"], "ambiguous_target");
        } else {
            assert_eq!(
                other["explanation"]["resolved_target"]["component"]["id"],
                expected
            );
        }
    }
}

#[test]
fn w9_non_signal_failures_require_one_watch_or_an_explicit_target() {
    let mut sim = session(&memory_project());
    for (watch, stop) in [
        (json!([]), json!("no_signal_target")),
        (json!(["Left/Clk"]), Value::Null),
        (
            json!(["Left/Clk", "Right/Clk"]),
            json!("ambiguous_watch_targets"),
        ),
    ] {
        let case = sim.call("simulation_test", json!({"watch":watch,"steps":[{"assert_memory":{"target":"Left/Data","words":[4]}}],"explain_on_failure":true})).unwrap();
        let failure = &case["failure"];
        assert_eq!(failure["address"], 0);
        assert_eq!(failure["explanation_stop"], stop);
        assert_eq!(failure["explanation"].is_object(), stop.is_null());
    }
}
