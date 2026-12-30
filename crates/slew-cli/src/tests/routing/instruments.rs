use super::{Board, Value, fs, json};
use crate::memory::Category;

#[test]
fn live_png_and_state_preserve_initial_hits_and_show_all_instruments() {
    let mut b = Board::new();
    b.patch(json!([
        {"op":"add_component","circuit":1,"kind":"ResetPulse","position":[0,0]},
        {"op":"add_component","circuit":1,"kind":"Breakpoint","position":[0,0],"properties":{"label":"Boot"}},
        {"op":"add_component","circuit":1,"kind":"Constant","position":[0,100],"properties":{"bits":32,"value":305419896}},
        {"op":"add_component","circuit":1,"kind":"HexDisplay","position":[0,100],"properties":{"digits":8,"show_dp":true}},
        {"op":"add_component","circuit":1,"kind":"LedBar","position":[0,100],"properties":{"bits":32}},
        {"op":"add_component","circuit":1,"kind":"BitSlice","position":[40,100],"properties":{"bits":4}},
        {"op":"add_component","circuit":1,"kind":"ReductionGate","position":[80,100],"properties":{"bits":4}},
        {"op":"add_component","circuit":1,"kind":"Callout","position":[0,200],"properties":{"label":"Boot","dy":-70}},
        {"op":"add_component","circuit":1,"kind":"Constant","position":[10,100],"properties":{"bits":8,"value":128}}
    ]),false).unwrap();
    let opened = b.call("simulation_open", json!({})).unwrap();
    assert_eq!(opened["breakpoint_hits"][0]["label"], "Boot");
    let doc = &b.service.sessions[b.session.as_str().unwrap()];
    let mut lease = b
        .service
        .cache
        .memory
        .try_reserve(0, Category::Runtimes)
        .unwrap();
    let (_, view) = doc
        .simulation
        .as_ref()
        .unwrap()
        .render_view(&doc.project, &[], None, &mut lease)
        .unwrap();
    assert_eq!(view.hex_indicators[&4].len(), 8);
    assert_eq!(view.indicators[&4], view.hex_indicators[&4][0]);
    assert!(view.indicators[&4][7]);
    assert!(!view.hex_indicators[&4][7][7]);
    assert_eq!(view.led_bar_lights[&5].len(), 32);
    assert_eq!(&view.led_bar_lights[&5][28..], &[true, false, false, false]);
    assert_eq!(view.reset_pulse_remaining[&1], 2);
    assert!(view.active_breakpoints.contains(&2));
    let result = b
        .call(
            "project_render",
            json!({"output":"live.png","include_simulation":true}),
        )
        .unwrap();
    let png = fs::read(b.dir.0.join("live.png")).unwrap();
    assert_eq!(result["bytes"], png.len());
    assert!(png.starts_with(b"\x89PNG"));
    let watch = json!([{"id":1,"port":"out"},{"id":2,"port":"trigger"},{"id":4,"port":"in"},{"id":4,"port":"value"},{"id":4,"port":"dp"},{"id":5,"port":"in"},{"id":6,"port":"out"},{"id":7,"port":"out"}]);
    for _ in 0..2 {
        let state = b.call("simulation_state", json!({"watch":watch})).unwrap();
        assert_eq!(state["breakpoint_hits"], opened["breakpoint_hits"]);
        assert_eq!(state["active_breakpoints"], json!([2]));
        let numbers: Vec<_> = state["watch"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["number"].as_u64().unwrap())
            .collect();
        assert_eq!(numbers, [1, 1, 305419896, 305419896, 128, 305419896, 8, 1]);
    }
    for target in watch.as_array().unwrap() {
        b.call("simulation_explain", json!({"target":target}))
            .unwrap();
    }
    let stop = b.call("simulation_run", json!({"ticks":6})).unwrap();
    assert_eq!(stop["ticks_advanced"], 0);
    assert_eq!(stop["stop_reason"], "breakpoint");
    assert_eq!(stop["breakpoint_hits"], opened["breakpoint_hits"]);
    let next=b.call("simulation_run",json!({"ticks":6,"watch":watch,"vcd":{"output":"bus.vcd"},"until":{"target":{"id":1,"port":"out"},"op":"eq","value":0}})).unwrap();
    assert_eq!(next["ticks_advanced"], 2);
    assert_eq!(next["stop_reason"], "condition_matched");
    assert_eq!(next["breakpoint_hits"], json!([]));
    let vcd = fs::read_to_string(b.dir.0.join("bus.vcd")).unwrap();
    assert!(vcd.contains("00010010001101000101011001111000"));
    let test=b.call("simulation_test",json!({"steps":[{"tick":{"count":3}},{"trigger_reset_pulse":{"target":1}},
        {"assert":{"target":1,"op":"eq","value":1}},{"assert":{"target":6,"op":"eq","value":8}},
        {"assert":{"target":7,"op":"eq","value":1}},{"assert":{"target":{"id":4,"port":"dp"},"op":"eq","value":128}}]})).unwrap();
    assert_eq!(test["assertions_passed"], 4);
    let batch = b
        .call(
            "simulation_batch",
            json!({"cases":[{"steps":[
                {"tick":{"count":3}},{"trigger_reset_pulse":{"target":1}},
                {"run":{"ticks":3}},{"assert":{"target":1,"op":"eq","value":0}}
            ]}]}),
        )
        .unwrap();
    assert_eq!(batch["passed"], true, "{batch}");
}

#[test]
fn nested_breakpoints_stop_together_once_per_transition_and_pulses_rearm() {
    let mut b = Board::new();
    b.patch(json!([
        {"op":"add_circuit","name":"Cell"},
        {"op":"add_component","circuit":2,"kind":"ResetPulse","position":[0,10],"properties":{"label":"Reset"}},
        {"op":"add_component","circuit":2,"kind":"Breakpoint","position":[0,10],"properties":{"label":"Done","active_high":false,"message":"end"}},
        {"op":"add_component","circuit":2,"kind":"Breakpoint","position":[0,0],"properties":{"label":"Check","mode":"assert_equal","message":"different"}},
        {"op":"add_component","circuit":2,"kind":"Power","position":[0,-10]},
        {"op":"add_component","circuit":1,"kind":"Subcircuit","position":[200,200],"circuit_id":2,"properties":{"label":"Unit"}}
    ]),false).unwrap();
    b.call("simulation_open", json!({})).unwrap();
    let state = |b: &mut Board| {
        b.call("simulation_state", json!({"path":["Unit"]}))
            .unwrap()
    };
    assert_eq!(state(&mut b)["components"][0]["remaining_ticks"], 2);
    b.call("simulation_tick", json!({})).unwrap();
    assert_eq!(state(&mut b)["reset_pulse_remaining"]["1"], 1);
    let watch =
        json!([{"id":3,"port":"actual"},{"id":3,"port":"expected"},{"id":3,"port":"enable"}]);
    let run = |b: &mut Board| {
        b.call(
            "simulation_run",
            json!({"ticks":8,"path":["Unit"],"watch":watch,"include_state":true,
        "until":{"target":{"id":3,"port":"expected"},"op":"eq","value":0}}),
        )
        .unwrap()
    };
    let hit = run(&mut b);
    assert_eq!(hit["stop_reason"], "breakpoint", "{hit}");
    assert_eq!(hit["ticks_advanced"], 1);
    assert_eq!(hit["fault"], Value::Null);
    assert_eq!(hit["state"]["reset_pulse_remaining"]["1"], 0);
    let zero = json!({"binary":"0","number":0,"bits":1});
    let one = json!({"binary":"1","number":1,"bits":1});
    let expected = |n| {
        json!([
            {"component":2,"instance_path":[1],"label":"Done","message":"end","mode":"trigger","actual":zero,"expected":zero,"hit_count":n},
            {"component":3,"instance_path":[1],"label":"Check","message":"different","mode":"assert_equal","actual":zero,"expected":one,"hit_count":n}
        ])
    };
    assert_eq!(hit["breakpoint_hits"], expected(1));
    assert_eq!(state(&mut b)["breakpoint_hits"], json!([]));
    assert_eq!(state(&mut b)["active_breakpoints"], json!([2, 3]));
    assert_eq!(
        b.call("simulation_tick", json!({})).unwrap()["breakpoint_hits"],
        json!([])
    );
    let resumed = b.call("simulation_run", json!({"ticks":5})).unwrap();
    assert_eq!(resumed["ticks_advanced"], 5);
    assert_eq!(resumed["stop_reason"], "tick_limit");
    let action = "simulation_trigger_reset_pulse";
    let before = state(&mut b);
    assert!(b.call(action, json!({"target":"Unit/Done"})).is_err());
    assert_eq!(state(&mut b), before);
    let rearmed = b
        .call(action, json!({"target":{"path":["Unit"],"label":"Reset"}}))
        .unwrap();
    assert_eq!(rearmed["state"]["active_breakpoints"], json!([]));
    assert_eq!(rearmed["state"]["reset_pulse_remaining"]["1"], 2);
    assert_eq!(run(&mut b)["breakpoint_hits"], expected(2));
    b.call("simulation_reset", json!({})).unwrap();
    assert_eq!(state(&mut b)["reset_pulse_remaining"]["1"], 2);
    assert_eq!(
        b.call("simulation_tick", json!({})).unwrap()["breakpoint_hits"],
        json!([])
    );
    let tick = b.call("simulation_tick", json!({})).unwrap();
    assert_eq!(tick["stop_reason"], "breakpoint");
    assert_eq!(tick["breakpoint_hits"], expected(1));
    b.call("simulation_reset", json!({})).unwrap();
    let ignored = b
        .call(
            "simulation_run",
            json!({"ticks":5,"stop_on_breakpoint":false}),
        )
        .unwrap();
    assert_eq!(ignored["stop_reason"], "tick_limit");
    assert_eq!(ignored["ticks_advanced"], 5);
    assert_eq!(state(&mut b)["breakpoint_hits"], json!([]));
}

#[test]
fn paused_step_and_settle_each_drain_their_own_hits() {
    let mut b = Board::new();
    b.patch(
        json!([
            {"op":"add_component","circuit":1,"kind":"Pin","position":[0,0]},
            {"op":"add_component","circuit":1,"kind":"Breakpoint","position":[0,0]}
        ]),
        false,
    )
    .unwrap();
    b.call("simulation_open", json!({})).unwrap();
    b.call("simulation_set_enabled", json!({"enabled":false}))
        .unwrap();
    for (command, count) in [("simulation_step", 1), ("simulation_settle", 2)] {
        b.call("simulation_set_input", json!({"id":1,"value":1}))
            .unwrap();
        let hit = b.call(command, json!({})).unwrap();
        assert_eq!(hit["breakpoint_hits"][0]["hit_count"], count, "{hit}");
        assert_eq!(hit["stop_reason"], "breakpoint");
        assert_eq!(hit["state"]["components"][1]["active"], true);
        assert_eq!(
            b.call(command, json!({})).unwrap()["breakpoint_hits"],
            json!([])
        );
        b.call("simulation_set_input", json!({"id":1,"value":0}))
            .unwrap();
        b.call("simulation_settle", json!({})).unwrap();
    }
}
