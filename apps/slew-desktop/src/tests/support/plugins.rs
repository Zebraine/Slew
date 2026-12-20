use slew_core::{
    Component, Point, Project,
    plugin::{PluginSource, api},
};

pub(crate) fn fixture(id: &str, value: u32) -> (Project, Vec<u8>) {
    fixture_with_contract(
        id,
        value,
        api::Response::StableContract(api::StableContract {
            outputs: vec![api::OutputDependency {
                port: 0,
                inputs: vec![],
            }],
            no_graphics: false,
            graphics_inputs: vec![],
            state_inputs: None,
        }),
    )
}

pub(crate) fn fixture_with_contract(
    id: &str,
    value: u32,
    contract: api::Response,
) -> (Project, Vec<u8>) {
    let manifest = api::Manifest {
        abi: 5,
        id: id.into(),
        version: "1.0".into(),
        name: "External test".into(),
        tools: vec![api::Tool {
            id: "tool".into(),
            name: "Plugin-only tool".into(),
            bounds: [[-20, -20], [20, 20]],
            ports: vec![api::Port {
                id: "out".into(),
                label: "Output".into(),
                at: [20, 0],
                width: 1,
                output: true,
            }],
            graphics: vec![api::Shape::Rect {
                min: [-20, -20],
                max: [20, 20],
                fill: [100, 200, 250, 255],
                stroke: [0, 0, 0, 255],
            }],
            properties: vec![],
            actions: vec![],
        }],
    };
    let mut p = Project::default();
    p.main_circuit_mut()
        .circuit
        .add_component(Component::from_plugin(
            manifest.components().remove(0),
            Point::new(100, 100),
        ));
    p.plugin_sources.push(PluginSource {
        plugin: id.into(),
        version: "1.0".into(),
        path: "missing.wasm".into(),
        fallback: String::new(),
    });
    let encode = |response: api::Response| {
        let json = serde_json::to_vec(&response).unwrap();
        (
            json.len(),
            json.iter()
                .map(|b| format!("\\{b:02x}"))
                .collect::<String>(),
        )
    };
    let (mlen, m) = encode(api::Response::Manifest(manifest));
    let outputs = vec![api::Signal {
        width: 1,
        value,
        unknown: 0,
        error: 0,
    }];
    let (ulen, u) = encode(api::Response::Update(api::Update {
        outputs: outputs.clone(),
        state: vec![],
        graphics: vec![],
    }));
    let (clen, c) = encode(contract);
    let (olen, o) = encode(api::Response::StableOutputs(api::StableOutputs {
        outputs,
        graphics: vec![],
    }));
    let cp = (clen as u64) << 32 | 16384;
    let op = (olen as u64) << 32 | 24576;
    let len = serde_json::to_vec(&api::Request::Describe).unwrap().len();
    let mp = (mlen as u64) << 32 | 4096;
    let up = (ulen as u64) << 32 | 32768;
    let bytes = wat::parse_str(format!(
        r#"(module (memory (export "memory") 1)
        (data (i32.const 4096) "{m}") (data (i32.const 32768) "{u}")
        (data (i32.const 16384) "{c}") (data (i32.const 24576) "{o}")
        (func (export "slew_abi5") (result i32) i32.const 5)
        (func (export "slew_buffer") (param i32) (result i32) i32.const 0)
        (func (export "slew_call") (param $n i32) (result i64)
            local.get $n i32.const {len} i32.eq if i64.const {mp} return end
            i32.const 9 i32.load8_u i32.const 101 i32.eq if i64.const {up} return end
            i32.const 16 i32.load8_u i32.const 99 i32.eq if i64.const {cp} return end
            i64.const {op}))"#
    ))
    .unwrap();
    (p, bytes)
}
