//! Embedded, standalone Python files and managed workspace setup.
use crate::{Error, Result, Service, digest, io, native};
use logisim_preferences::storage::{atomic_replace, lock_target};
use serde_json::{Value, json};
use std::{fs, path::Path};

pub const SDK: &str = include_str!("../python/logisim_cli.py");
pub const STUBS: &str = include_str!("../python/logisim_cli.pyi");

const PYRIGHT: &str = r#"{"stubPath": "typings", "typeCheckingMode": "standard"}
"#;

const STARTER: &str = r#""""Run with logisim-cli run circuit.py to create inverter.lrs."""

from pathlib import Path

from logisim_cli import RoutingPolicy, managed  # pyright: ignore[reportMissingModuleSource]


def main() -> None:
    output = Path(__file__).with_name("inverter.lrs")
    with managed() as ctx, ctx.client.create(output, id_seed="inverter") as project:
        with project.edit() as batch:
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
        sim.open(mode="stable")
        for bit in (0, 1):
            sim.set_input(bit, label="A")
            result = sim.state(watch=["Y"])
            assert "watch" in result and result["watch"][0]["number"] == 1 - bit
            print(f"A={bit}, Y={result['watch'][0]['binary']}")
        print(project.save()["path"])


if __name__ == "__main__":
    main()
"#;

fn check_target(path: &Path, force: bool) -> Result<()> {
    if path.try_exists().map_err(io::file_error)? && (!force || !path.is_file()) {
        return Err(Error::new(
            "conflict",
            format!("Output already exists: {}", path.display()),
        ));
    }
    Ok(())
}

fn publish(path: &Path, text: &str, force: bool) -> Result<Value> {
    let bytes = text.as_bytes();
    if !force {
        return native::write_new(path, bytes);
    }
    let _lock = lock_target(path).map_err(|e| Error::new("io", e))?;
    atomic_replace(path, bytes, None, || Ok(())).map_err(|e| Error::new("io", e))?;
    Ok(json!({"path":path,"sha256":digest::sha256(bytes)}))
}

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
    check_target(&path, force)?;
    publish(&path, text, force)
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
        ("typings/logisim_cli.pyi", STUBS),
        ("pyrightconfig.json", PYRIGHT),
        ("circuit.py", STARTER),
    ];
    let mut files = Vec::new();
    for (name, text) in targets {
        let path = service.output_path(&dir.join(name), None)?;
        check_target(&path, force)?;
        files.push((path, text));
    }
    let written = files
        .iter()
        .map(|(path, text)| publish(path, text, force))
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({"files":written}))
}
