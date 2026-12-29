//! Embedded, standalone Python files and managed workspace setup.
mod index;

use crate::{Result, Service, io, native};
use serde_json::{Value, json};
use std::{fs, path::Path};

pub static SDK: &str = include_str!("../python/slew.py");
pub static STUBS: &str = include_str!("../python/slew.pyi");

pub fn api_index() -> String {
    index::render(STUBS)
}

const PYRIGHT: &str = r#"{"stubPath": "typings", "typeCheckingMode": "standard"}
"#;

const STARTER: &str = r#""""Run with slew-cli run circuit.py to create inverter.lrs."""

from pathlib import Path

from slew import RoutingPolicy, managed  # pyright: ignore[reportMissingModuleSource]


def main() -> None:
    output = Path(__file__).with_name("inverter.lrs")
    with managed() as ctx, ctx.client.create(output, id_seed="inverter") as project:
        with project.edit(guard={"revision": project.info["revision"]}) as batch:
            circuit = batch.circuit(1)
            source = circuit.add("Pin", (40, 80), label="A")
            gate = circuit.add("NOT Gate", (160, 80))
            sink = circuit.add("Pin", (260, 80), label="Y", output=True, facing="west")
            circuit.route_nets(
                [[source["io"], gate["in0"]], [gate["out"], sink["io"]]],
                policy=RoutingPolicy(tunnel_policy="never"),
            )

        report = project.check()
        if not report["ok"]:
            raise RuntimeError(report["diagnostics"])

        sim = project.simulation
        sim.open()
        for bit in (0, 1):
            sim.set_input(bit, label="A")
            result = sim.state(watch=["Y"])
            assert "watch" in result and result["watch"][0]["number"] == 1 - bit
            print(f"A={bit}, Y={result['watch'][0]['binary']}")
        assert batch.result is not None
        print(project.save(guard={"revision": batch.result["revision"]})["path"])


if __name__ == "__main__":
    main()
"#;

pub fn write(
    service: &Service,
    output: &Path,
    filename: &str,
    text: &str,
    force: bool,
) -> Result<Value> {
    let mut target = service.resolve_path(output)?;
    if target.is_dir() {
        target.push(filename);
    }
    let path = service.output_path(&target, None)?;
    native::check_target(&path, force)?;
    native::write_output(&path, text.as_bytes(), force)
}

pub fn init(service: &Service, dir: &Path, force: bool) -> Result<Value> {
    let typings = dir.join("typings");
    let typings = match &service.root {
        Some(root) => root.resolve_for_creation(&typings)?,
        None => typings,
    };
    fs::create_dir_all(&typings).map_err(io::file_error)?;
    // Preflight every destination (including links and lock sidecars) before
    // publishing any file, so a conflict cannot partially refresh a workspace.
    let targets = [
        ("typings/slew.pyi", STUBS),
        ("pyrightconfig.json", PYRIGHT),
        ("circuit.py", STARTER),
    ];
    let mut files = Vec::new();
    for (name, text) in targets {
        let path = service.output_path(&dir.join(name), None)?;
        native::check_target(&path, force)?;
        files.push((path, text));
    }
    let written = files
        .iter()
        .map(|(path, text)| native::write_output(path, text.as_bytes(), force))
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({"files":written}))
}
