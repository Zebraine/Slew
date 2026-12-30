use slew_core::{
    Component, Point, Project,
    plugin::{PluginSource, api},
};

pub(crate) fn fixture(id: &str, value: u32) -> (Project, Vec<u8>) {
    versioned_fixture(id, "1.0", value)
}

pub(crate) fn versioned_fixture(id: &str, version: &str, value: u32) -> (Project, Vec<u8>) {
    build(
        id,
        version,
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
    build(id, "1.0", value, contract)
}

fn build(id: &str, version: &str, value: u32, contract: api::Response) -> (Project, Vec<u8>) {
    let manifest = api::Manifest {
        abi: 5,
        id: id.into(),
        version: version.into(),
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
        version: version.into(),
        path: "missing.wasm".into(),
        fallback: String::new(),
    });
    let mut guest = slew_plugin_fixtures::Fixture::new(manifest);
    guest.behavior = slew_plugin_fixtures::Behavior::Constant {
        value,
        contract: Some(contract),
    };
    (p, guest.wasm())
}
