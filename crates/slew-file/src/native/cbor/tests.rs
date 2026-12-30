use super::*;
use crate::native::VERSION_V2;
use crate::native::binary::plugin_field;
use serde::Serializer;
use slew_core::CircuitVisibility;
use slew_core::plugin::api;

#[test]
fn native_versions_require_matching_headers_and_exact_library_fields() {
    let mut project = Project::default();
    project.main_circuit_mut().circuit.agent_ids.circuit = Some(1);
    for version in [VERSION_V1, VERSION_V2] {
        let v1 = version == VERSION_V1;
        let mut valid = serialize_native(&project).unwrap();
        assert_eq!(document(&valid).unwrap().version, version);
        valid[5] = if v1 { 2 } else { 1 };
        assert!(parse_native(&valid).unwrap_err().0.contains("version"));
        for slot in [5, 7, 8] {
            let mut dto = Native::encode(&project).unwrap();
            match slot {
                5 => dto.circuit_libraries = v1.then(Vec::new),
                7 => dto.circuits[0].visibility = v1.then_some(CircuitVisibility::Public),
                8 => dto.circuits[0].library_origin = v1.then_some(None),
                _ => unreachable!(),
            }
            let mut out = limits::Output::native(Vec::from(*MAGIC));
            out.bytes.extend_from_slice(&version.to_be_bytes());
            encode(&mut out, &dto).unwrap();
            assert!(
                parse_native(&out.bytes)
                    .unwrap_err()
                    .0
                    .contains("Library fields")
            );
            if v1 {
                let legacy = serde_json::to_vec(&dto).unwrap();
                assert!(crate::native::parse_legacy_json(&legacy).is_err());
            }
        }
        project.main_circuit_mut().visibility = CircuitVisibility::Private;
    }
}

fn bytes(value: &impl Serialize) -> Vec<u8> {
    let mut out = limits::Output::default();
    encode(&mut out, value).unwrap();
    out.bytes
}

fn fixture<T: Serialize + for<'de> Deserialize<'de> + std::fmt::Debug + PartialEq>(
    value: T,
    wire: &[u8],
) {
    assert_eq!(bytes(&value), wire);
    assert_eq!(decode::<T>(wire).unwrap(), value);
}

#[test]
fn integers_use_the_shortest_width_and_check_ranges() {
    for (n, wire) in [
        (0u64, &[0][..]),
        (23, &[23]),
        (24, &[0x18, 24]),
        (255, &[0x18, 255]),
        (256, &[0x19, 1, 0]),
        (65535, &[0x19, 255, 255]),
        (65536, &[0x1a, 0, 1, 0, 0]),
        (u32::MAX.into(), &[0x1a, 255, 255, 255, 255]),
        (1 << 32, &[0x1b, 0, 0, 0, 1, 0, 0, 0, 0]),
        (u64::MAX, &[0x1b, 255, 255, 255, 255, 255, 255, 255, 255]),
    ] {
        fixture(n, wire);
    }
    for (n, wire) in [
        (-1i64, &[0x20][..]),
        (-24, &[0x37]),
        (-25, &[0x38, 24]),
        (-256, &[0x38, 255]),
        (-257, &[0x39, 1, 0]),
        (-65536, &[0x39, 255, 255]),
        (-65537, &[0x3a, 0, 1, 0, 0]),
        (i64::MIN, &[0x3b, 127, 255, 255, 255, 255, 255, 255, 255]),
        (i64::MAX, &[0x1b, 127, 255, 255, 255, 255, 255, 255, 255]),
    ] {
        fixture(n, wire);
    }
    assert!(decode::<u8>(&bytes(&256u16)).is_err());
    assert!(decode::<u32>(&[0x20]).is_err());
    assert!(decode::<i8>(&bytes(&-129i16)).is_err());
    assert!(decode::<i64>(&bytes(&u64::MAX)).is_err());
    assert!(decode::<i64>(&[0x3b, 128, 0, 0, 0, 0, 0, 0, 0]).is_err());
    assert!(decode::<u8>(&[0xf4]).is_err());
    assert!(decode::<bool>(&[1]).is_err());
}

#[test]
fn skipped_fields_retain_their_declared_slots() {
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Sparse {
        #[serde(skip_serializing_if = "Option::is_none")]
        first: Option<u8>,
        a: u8,
        #[serde(skip_serializing_if = "Option::is_none")]
        middle: Option<u8>,
        b: u8,
        #[serde(skip_serializing_if = "Option::is_none")]
        last: Option<u8>,
    }
    fixture(
        Sparse {
            first: None,
            a: 12,
            middle: None,
            b: 13,
            last: None,
        },
        &[0xa2, 1, 12, 3, 13],
    );
    fixture(
        Sparse {
            first: Some(1),
            a: 12,
            middle: None,
            b: 13,
            last: Some(2),
        },
        &[0xa4, 0, 1, 1, 12, 3, 13, 4, 2],
    );
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
enum Example {
    Unit,
    #[serde(rename = "n")]
    New(u8),
    Pair(u8, bool),
    Record {
        #[serde(skip_serializing_if = "Option::is_none")]
        skipped: Option<u8>,
        value: bool,
    },
}

#[test]
fn variant_keys_depend_on_the_payload_form() {
    use Example::*;
    fixture(Unit, &[0]);
    fixture(New(6), &[0xa1, 0x61, b'n', 6]);
    fixture(Pair(4, true), b"\xa1\x64Pair\x82\x04\xf5");
    fixture(
        Record {
            skipped: None,
            value: false,
        },
        &[0xa1, 3, 0xa1, 1, 0xf4],
    );
    assert_eq!(decode::<Example>(b"\x64Unit").unwrap(), Unit);
    assert_eq!(decode::<Example>(&[0xa1, 1, 6]).unwrap(), New(6));
    assert_eq!(
        decode::<Example>(b"\xa1\x66Record\xa1\x01\xf4").unwrap(),
        Record {
            skipped: None,
            value: false
        },
    );
    for invalid in [
        &[0x82, 1, 6][..],
        &[0x81, 0],
        &[0xa0],
        &[0xa2, 1, 6, 1, 7],
        &[1],
        &[0xa1, 1],
        &[0xa1, 2, 0x81, 4],
        &[0xa1, 2, 0x83, 4, 0xf5, 0],
        &[0, 0],
    ] {
        assert!(decode::<Example>(invalid).is_err(), "{invalid:?}");
    }
}

#[test]
fn malformed_or_unsupported_wire_values_are_rejected() {
    fixture((false, true, None::<u8>), &[0x83, 0xf4, 0xf5, 0xf6]);
    fixture("Aλ".to_string(), &[0x63, b'A', 0xce, 0xbb]);
    for invalid in [
        &[][..],
        &[0x18],
        &[0x19, 1],
        &[0x1a, 0, 1, 2],
        &[0x1b, 0, 1, 2, 3, 4, 5, 6],
        &[0x1c],
        &[0x1d],
        &[0x1e],
        &[0x1f],
        &[0x41, 0],
        &[0x61, 0xff],
        &[0x62, b'a'],
        &[0x7f, 0xff],
        &[0x81],
        &[0x9f, 0xff],
        &[0xa1, 0],
        &[0xbf, 0xff],
        &[0xc0, 0],
        &[0xf0],
        &[0xf7],
        &[0xf8, 20],
        &[0xf9, 0, 0],
        &[0xfa, 0, 0, 0, 0],
        &[0xfb, 0, 0, 0, 0, 0, 0, 0, 0],
    ] {
        assert!(
            decode::<serde::de::IgnoredAny>(invalid).is_err(),
            "{invalid:?}"
        );
    }
    assert!(decode::<String>(&[0x61, 0xff]).is_err());
    assert!(decode::<std::collections::BTreeMap<String, u8>>(&[0xa1, 0x61, 0xff, 1]).is_err());
}

#[test]
fn encoder_rejects_unsupported_types_and_bounds_the_entire_output() {
    let mut out = limits::Output::default();
    assert!(ser::Encoder(&mut out).serialize_bytes(&[1]).is_err());
    assert!(ser::Encoder(&mut out).serialize_seq(None).is_err());
    assert!(ser::Encoder(&mut out).serialize_map(None).is_err());
    assert!(encode(&mut out, &1.0f32).is_err());
    assert!(encode(&mut out, &1.0f64).is_err());
    assert!(out.bytes.is_empty());
    out.bytes.resize(MAX_BYTES - 1, 0);
    encode(&mut out, &false).unwrap();
    assert!(encode(&mut out, &true).unwrap_err().0.contains("8 MiB"));
    assert_eq!(out.bytes.len(), MAX_BYTES);
}

#[test]
fn binary_plugin_field_preserves_tool_definitions_and_text_dictionary() {
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Wrapper {
        #[serde(with = "plugin_field")]
        plugin: Option<api::Component>,
    }
    let color = [1, 2, 3, 255];
    let min = [-10, -20];
    let max = [10, 20];
    let values = vec!["A".into(), "B".into()];
    let properties = [
        ("enabled", "true", api::PropertyKind::Boolean),
        (
            "offset",
            "-3",
            api::PropertyKind::Integer { min: -10, max: 10 },
        ),
        ("mode", "A", api::PropertyKind::Choice { values }),
    ];
    let component = api::Component {
        plugin: "test".into(),
        version: "1".into(),
        properties: properties
            .iter()
            .map(|(id, v, _)| ((*id).into(), (*v).into()))
            .collect(),
        tool: api::Tool {
            id: "widget".into(),
            name: "Widget".into(),
            bounds: [min, max],
            ports: vec![api::Port {
                id: "out".into(),
                label: "Q".into(),
                at: [10, 0],
                width: 8,
                output: true,
            }],
            graphics: vec![
                api::Shape::Rect {
                    min,
                    max,
                    fill: color,
                    stroke: color,
                },
                api::Shape::Line {
                    a: min,
                    b: max,
                    color,
                },
                api::Shape::Ellipse {
                    min,
                    max,
                    fill: color,
                    stroke: color,
                },
                api::Shape::Text {
                    at: [0, 0],
                    text: "Q".into(),
                    size: 10,
                    color,
                },
            ],
            properties: properties
                .into_iter()
                .map(|(id, default, kind)| api::Property {
                    id: id.into(),
                    label: id.into(),
                    default: default.into(),
                    kind,
                })
                .collect(),
            actions: vec![api::Action {
                id: "set".into(),
                label: "Set".into(),
                argument: Some("B".into()),
            }],
        },
    };
    let value = Wrapper {
        plugin: Some(component),
    };
    let wire = bytes(&value);
    // One wrapper field holding the ten-field PluginV1 map.
    assert!(wire.starts_with(&[0xa1, 0, 0xaa]));
    check(&wire).unwrap();
    assert_eq!(decode::<Wrapper>(&wire).unwrap(), value);
    fixture(Wrapper { plugin: None }, &[0xa1, 0, 0xf6]);
}
