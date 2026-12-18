use super::{Board, Request, json};

#[test]
fn symbol_layout_binds_pins_and_keeps_parent_wires_across_save_and_reset() {
    let mut board = Board::new();
    let ops = json!([
        {"op":"add_circuit","name":"Cell","alias":"cell"},
        {"op":"add_component","circuit_alias":"cell","kind":"Pin","position":[0,0],"properties":{"label":"Data"}},
        {"op":"add_component","circuit_alias":"cell","kind":"Pin","position":[0,60],"properties":{"label":"Enable"},"alias":"en"},
        {"op":"add_component","circuit_alias":"cell","kind":"Pin","position":[100,0],"properties":{"label":"Result","output":true,"facing":"west"}},
        {"op":"set_appearance","circuit_alias":"cell","width":140,"height":80,"title":"Mux","fill":[1,2,3],"stroke":[5,6,7],
            "ports":[{"pin":{"alias":"en"},"side":"west","offset":10},{"pin":{"label":"Result"},"position":[140,40]}]},
        {"op":"add_component","circuit":1,"kind":"subcircuit","circuit_target_alias":"cell","position":[100,100]},
        {"op":"add_wire","circuit":1,"from":[0,110],"to":[100,110]}
    ]);
    let changes = board.patch(ops, false).unwrap();
    let symbol = &changes["changes"][4];
    assert_eq!(symbol["bounds"], json!([[0, 0], [140, 80]]));
    let snapshot = board.snapshot();
    let cell = &snapshot["circuits"][1];
    assert_eq!(cell["custom_appearance"], true);
    let ports = &cell["interface_ports"];
    assert_eq!(symbol["interface_ports"], *ports);
    assert_eq!(ports[0]["offset"], json!([0, 30]));
    assert_eq!(ports[1]["offset"], json!([0, 10]));
    assert_eq!(ports[2]["offset"], json!([140, 40]));
    board.call("project_save", json!({})).unwrap();
    let bytes = std::fs::read(board.dir.0.join("board.lrs")).unwrap();
    let project = logisim_file::parse_native(&bytes).unwrap();
    let art = project.circuits[1].circuit.appearance.as_ref().unwrap();
    assert_eq!(art.shapes.len(), 5);
    assert_eq!(art.shapes[0].paint.fill, Some([1, 2, 3]));
    assert_eq!(art.shapes[0].paint.stroke, Some([5, 6, 7]));
    assert_eq!(logisim_file::serialize_native(&project).unwrap(), bytes);
    let reopened = board
        .service
        .call(
            Request::from_json(json!({"tool":"project_open","arguments":{"path":"board.lrs"}}))
                .unwrap(),
        )
        .unwrap();
    board.session = reopened["session_id"].clone();
    let before = board.snapshot();
    assert_eq!(before["circuits"][1]["interface_ports"], *ports);
    let cid = &before["circuits"][1]["id"];
    let wires = &before["circuits"][0]["wires"];
    for bad in [
        json!([{"pin":{"id":1},"position":[10,10]}]),
        json!([{"pin":{"id":1},"side":"west","offset":15}]),
        json!([{"pin":{"id":1},"position":[0,20]},{"pin":{"id":2},"side":"west","offset":20}]),
        json!([{"pin":{"id":1},"side":"south"},{"pin":{"id":1},"side":"north"}]),
        json!([{"pin":{"label":"missing"},"side":"north"}]),
    ] {
        let err = board.patch(json!([{"op":"reset_appearance","circuit":cid},{"op":"set_appearance","circuit":cid,"width":100,"height":60,"ports":bad}]),false).unwrap_err();
        assert_eq!(err.code, "invalid_edit");
        assert_eq!(err.details["op_index"], 1);
        assert_eq!(before, board.snapshot());
    }
    let restyled = board.patch(json!([{"op":"set_appearance","agent_id":cell["agent_id"],"ports":[{"pin":{"agent_id":cell["components"][1]["agent_id"]},"side":"north"}],"title":"","pin_labels":false}]),false).unwrap();
    assert_eq!(
        restyled["changes"][0]["interface_ports"][1]["offset"],
        json!([10, 0])
    );
    assert_eq!(board.snapshot()["circuits"][0]["wires"], *wires);
    let reset = board
        .patch(json!([{"op":"reset_appearance","id":cid}]), false)
        .unwrap();
    let after = board.snapshot();
    assert_eq!(after["circuits"][1]["custom_appearance"], false);
    assert_eq!(
        reset["changes"][0]["interface_ports"],
        after["circuits"][1]["interface_ports"]
    );
    assert_eq!(after["circuits"][0]["wires"], *wires);
}
