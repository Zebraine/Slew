use super::*;
use slew_core::{
    BreakpointMode, CalloutArrow, CalloutElbow, Component, Kind, LedBarOrder, ReductionOp,
};

fn project(parts: impl IntoIterator<Item = Component>) -> Project {
    let mut p = Project::default();
    for part in parts {
        p.main_circuit_mut().circuit.add_component(part);
    }
    IdentityAssignments::default().complete(&mut p).unwrap();
    p
}

fn v4_parts() -> Vec<Component> {
    let new = |k| Component::new(k, Point::new(20, 30));
    let mut slice = new(Kind::BitSlice);
    slice.input_bits = 21;
    slice.bit_slice.lsb = 13;
    let mut reduction = new(Kind::ReductionGate);
    reduction.reduction.op = ReductionOp::Xnor;
    let mut pulse = new(Kind::ResetPulse);
    pulse.reset_pulse.active_high = false;
    pulse.reset_pulse.ticks = 65_535;
    let mut bar = new(Kind::LedBar);
    bar.bits = 32;
    bar.io.on_color = [1, 2, 3, 4];
    bar.io.off_color = [8, 9, 10, 11];
    bar.io.active_high = false;
    bar.led_bar.bit_order = LedBarOrder::LsbFirst;
    let mut hex = new(Kind::HexDisplay);
    hex.io.hex_digits = 8;
    let mut no_dot = new(Kind::HexDisplay);
    no_dot.io.hex_show_dp = false;
    let mut multi = new(Kind::HexDisplay);
    multi.io.set_hex_digits(4);
    let mut bp = new(Kind::Breakpoint);
    bp.bits = 17;
    bp.breakpoint.mode = BreakpointMode::AssertEqual;
    bp.breakpoint.enabled = false;
    bp.breakpoint.message = "Bus mismatch 数据".into();
    let mut note = new(Kind::Callout);
    note.callout.dx = -90;
    note.callout.dy = 210;
    note.callout.elbow = CalloutElbow::Vh;
    note.callout.arrow = CalloutArrow::Both;
    note.label = "Address".into();
    note.color = [31, 71, 11];
    note.font.bold = true;
    vec![slice, reduction, pulse, bar, hex, no_dot, multi, bp, note]
}

fn pack(dto: &Native) -> Vec<u8> {
    let mut out = limits::Output::native(Vec::from(*MAGIC));
    out.bytes.extend_from_slice(&dto.version.to_be_bytes());
    cbor::encode(&mut out, dto).unwrap();
    out.bytes
}

#[test]
fn version_selection_is_minimal_and_preserves_library_and_frame_precedence() {
    let mut p = project([Component::new(Kind::HexDisplay, Point::ZERO)]);
    let original = serialize_native(&p).unwrap();
    assert!(!p.has_v4_primitives());
    assert!(crate::ProjectFormat::Circ.export(&p).is_ok());
    let io = &serde_json::to_value(Native::encode(&p).unwrap()).unwrap()["circuits"][0]["components"]
        [0]["properties"]["io"];
    assert!(io.get("hex_digits").is_none() && io.get("hex_show_dp").is_none());
    for version in 1..=4 {
        match version {
            2 => p.main_circuit_mut().visibility = CircuitVisibility::Private,
            3 => {
                p.main_circuit_mut()
                    .circuit
                    .add_component(Component::new(Kind::Frame, Point::ZERO));
            }
            4 => {
                let sub = p.add("Child".into()).unwrap();
                p.circuit_mut(sub)
                    .unwrap()
                    .circuit
                    .add_component(Component::new(Kind::Callout, Point::ZERO));
            }
            _ => {}
        }
        IdentityAssignments::default().complete(&mut p).unwrap();
        let bytes = serialize_native(&p).unwrap();
        assert_eq!(bytes[4..6], (version as u16).to_be_bytes());
        assert_eq!(
            serialize_native(&parse_native(&bytes).unwrap()).unwrap(),
            bytes
        );
    }
    let mut p = parse_native(&original).unwrap();
    p.main_circuit_mut().circuit.components[0]
        .io
        .set_hex_digits(4);
    assert_eq!(serialize_native(&p).unwrap()[5], 4);
    p.main_circuit_mut().circuit.components[0]
        .io
        .set_hex_digits(1);
    assert_eq!(serialize_native(&p).unwrap(), original);
}

#[test]
fn each_native_extension_roundtrips_exactly_and_refuses_legacy_formats() {
    for part in v4_parts() {
        let p = project([part]);
        assert!(p.has_v4_primitives());
        let bytes = serialize_native(&p).unwrap();
        assert_eq!(&bytes[..6], b"LRS\0\0\x04");
        let restored = parse_native(&bytes).unwrap();
        assert_eq!(restored, p);
        assert_eq!(serialize_native(&restored).unwrap(), bytes);
        assert!(
            crate::ProjectFormat::Circ
                .export(&p)
                .unwrap_err()
                .0
                .contains("v4")
        );
        for v in 1..=3 {
            let mut dto = Native::encode(&p).unwrap();
            dto.version = v;
            if v == 1 {
                dto.circuit_libraries = None;
                dto.circuits[0].visibility = None;
                dto.circuits[0].library_origin = None;
            }
            let err = parse_native(&pack(&dto)).unwrap_err();
            assert!(err.0.contains("version 4"), "{err}");
        }
    }
}

#[test]
fn omitted_display_dot_uses_the_width_default() {
    for digits in [1, 2, 8] {
        let mut display = Component::new(Kind::HexDisplay, Point::ZERO);
        display.io.hex_digits = digits;
        display.io.hex_show_dp = digits != 1;
        let mut dto = Native::encode(&project([display])).unwrap();
        let part = &mut dto.circuits[0].components[0];
        let mut json = serde_json::to_value(&*part).unwrap();
        json["properties"]["io"]
            .as_object_mut()
            .unwrap()
            .remove("hex_show_dp")
            .unwrap();
        *part = serde_json::from_value(json).unwrap();
        let parsed = parse_native(&pack(&dto)).unwrap();
        let io = parsed.main_circuit().circuit.components[0].io;
        assert_eq!(io.hex_digits, digits);
        assert_eq!(io.hex_show_dp, digits == 1);
    }
}

#[test]
fn invalid_v4_properties_are_rejected_on_load() {
    let parts = v4_parts();
    for (index, field, value) in [
        (0, "/input_bits", 0),
        (0, "/input_bits", 33),
        (0, "/bit_slice/lsb", 14),
        (0, "/bits", 9),
        (1, "/bits", 33),
        (2, "/reset_pulse/ticks", 0),
        (2, "/reset_pulse/ticks", 65_536),
        (3, "/bits", 1),
        (3, "/bits", 33),
        (4, "/io/hex_digits", 0),
        (4, "/io/hex_digits", 9),
        (7, "/bits", 0),
        (7, "/bits", 33),
        (8, "/callout/dx", 10_001),
        (8, "/callout/dy", -10_001),
        (8, "/callout/dx", i32::MIN),
    ] {
        let mut dto = Native::encode(&project([parts[index].clone()])).unwrap();
        let part = &mut dto.circuits[0].components[0];
        let mut json = serde_json::to_value(&*part).unwrap();
        *json["properties"].pointer_mut(field).unwrap() = value.into();
        *part = serde_json::from_value(json).unwrap();
        assert!(
            parse_native(&pack(&dto)).is_err(),
            "{index} {field}={value}"
        );
    }
    for invalid in ["zero", "endpoint", "missing", "wrong_kind"] {
        let mut dto = Native::encode(&project([parts[8].clone()])).unwrap();
        let part = &mut dto.circuits[0].components[0];
        let mut json = serde_json::to_value(&*part).unwrap();
        match invalid {
            "zero" => {
                json["properties"]["callout"]["dx"] = 0.into();
                json["properties"]["callout"]["dy"] = 0.into();
            }
            "endpoint" => json["position"]["x"] = (-1_000_000).into(),
            "missing" => {
                json["properties"]
                    .as_object_mut()
                    .unwrap()
                    .remove("callout");
            }
            _ => json["kind"] = "power".into(),
        }
        *part = serde_json::from_value(json).unwrap();
        assert!(parse_native(&pack(&dto)).is_err(), "{invalid}");
    }
}
