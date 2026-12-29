#!/usr/bin/env python3
"""Verify the native CLI showcase, probe values and explicit legacy round trips."""

import argparse
import hashlib
import os
import shutil
import tempfile
from pathlib import Path

from showcase_sdk import ROOT, host, open_project, sdk

HERE = Path(__file__).resolve().parent
NAMES = ("counter", "adder", "register-file")


def verify(project: sdk.Project, name: str) -> str:
    (circuit,) = project.snapshot()["circuits"]
    sim = project.simulation
    state = sim.open()
    plugins = state.get("plugins", [])
    if name == "register-file" and (not plugins or plugins[0].get("status") != "loaded"):
        raise ValueError("The course module did not load")
    if name == "counter":
        sim.run(6)
        label, expected = "Count", 3
    elif name == "adder":
        sim.set_input(5, label="A")
        sim.set_input(3, label="B")
        label, expected = "Sum", 8
        table = sim.truth_table(strategy="vectors", vectors=[{"A": 5, "B": 3}], max_rows=1)
        if table["rows"][0]["outputs"][label]["number"] != expected:
            raise ValueError(f"Unexpected combinational sum: {table}")
    else:
        sim.set_input(1, label="Write address")
        sim.set_input(1, label="Read address A")
        sim.set_input(0xDEADBEEF, label="W")
        register = next(c for c in circuit["components"] if c.get("label") == "Register File")
        sim.plugin_action("write", "1 DEADBEEF", agent_id=register["agent_id"])
        label, expected = "Read A", 0xDEADBEEF

    state = sim.state()
    probe = next(p for p in state.get("probes", []) if p["label"] == label)
    if (
        not probe["value"]
        or probe["value"]["number"] != expected
        or state["fault"]
        or state["diagnostics"]
    ):
        raise ValueError(f"{name}: {probe}, fault={state['fault']}, diagnostics={state['diagnostics']}")
    return f"{len(circuit['components'])} components, {len(circuit['wires'])} wires, {label}={expected:#x}"


def export_legacy(ctx: sdk.Context, source: Path, destination: Path) -> None:
    # Stage beside the destination so the codec resolves plugin paths against the final directory.
    with tempfile.NamedTemporaryFile(
        dir=destination.parent, suffix=destination.suffix, delete=False
    ) as empty:
        staged = Path(empty.name)
    try:
        with open_project(ctx.client, source) as project:
            result = project.convert(
                staged, guard={"destination_sha256": hashlib.sha256(b"").hexdigest()}, backup=False
            )
        with open_project(ctx.client, staged) as project:
            summary = verify(project, source.stem)
        shutil.copymode(source, staged)
        # Explicit exports are create-only, even if another writer created the target.
        os.link(staged, destination)
        print(f"{destination} ({result['format']}): {summary}")
    finally:
        staged.unlink(missing_ok=True)
        Path(str(staged) + ".lock").unlink(missing_ok=True)


def check_showcase(ctx: sdk.Context) -> None:
    # Recreate the relative directory layout so conversion never adds a host-specific
    # fallback path or leaves lock files beside the originals.
    with tempfile.TemporaryDirectory(prefix="slew-showcase-", dir=ctx.root) as tmp:
        scratch = Path(tmp) / "examples/cli"
        scratch.mkdir(parents=True)
        module = Path("plugins/course/course.wasm")
        (Path(tmp) / module).parent.mkdir(parents=True)
        shutil.copyfile(ROOT / module, Path(tmp) / module)
        for name in NAMES:
            source = HERE / f"{name}.lrs"
            with open_project(ctx.client, source) as project:
                summary = verify(project, name)
            native = scratch / source.name
            legacy = native.with_suffix(".circ")
            rebuilt = scratch / f"{name}.reopened.lrs"
            shutil.copyfile(source, native)
            with open_project(ctx.client, native) as project:
                project.convert(legacy)
            with open_project(ctx.client, legacy) as project:
                if verify(project, name) != summary:
                    raise ValueError(f"Simulation differs for {legacy.name}")
                project.convert(rebuilt)
            if rebuilt.read_bytes() != source.read_bytes():
                raise ValueError(f"Native round trip differs for {source.name}")
            print(f"{name}: native and legacy round trip passed, {summary}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--export-legacy", type=Path, metavar="DIR", help="also export separate .circ copies to DIR"
    )
    args = parser.parse_args()
    directory = args.export_legacy.resolve() if args.export_legacy else None
    if directory:
        if any((directory / f"{name}.circ").exists() for name in NAMES):
            parser.error("Choose a directory without existing showcase .circ files.")
        directory.mkdir(parents=True, exist_ok=True)
    with host() as ctx:
        check_showcase(ctx)
        if directory:
            for name in NAMES:
                export_legacy(ctx, HERE / f"{name}.lrs", directory / f"{name}.circ")


if __name__ == "__main__":
    main()
