"""Shared paths, deterministic Protocol 2 builds and four-state example checks."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
from collections.abc import Callable, Iterator, Mapping
from collections.abc import Set as AbstractSet
from contextlib import contextmanager
from pathlib import Path
from tempfile import TemporaryDirectory
from typing import TYPE_CHECKING, Any

EXAMPLES = Path(__file__).resolve().parents[1]
ROOT = EXAMPLES.parent
ASSETS = EXAMPLES / "assets"
LIBRARY = EXAMPLES / "library"
GOLDEN = Path("/tmp/slew-examples-golden")
BINARY = "slew-cli.exe" if os.name == "nt" else "slew-cli"
MANAGED = "SLEW_CLI_ADDR" in os.environ


def _cli() -> Path:
    if value := os.getenv("SLEW_CLI"):
        return Path(shutil.which(value) or value).expanduser().resolve()
    for folder in (ROOT / "target/release", ROOT / "target/debug", ROOT):
        if (folder / BINARY).is_file():
            return folder / BINARY
    return Path(shutil.which(BINARY) or BINARY)


CLI = _cli()
_SDK = ROOT / "crates/slew-cli/python"

if TYPE_CHECKING or MANAGED:
    import slew as sdk  # pyright: ignore[reportMissingImports]
else:
    # The release archive ships the matching SDK embedded in the CLI.
    with TemporaryDirectory() as directory:
        if not (_SDK / "slew.py").is_file():
            subprocess.run(
                [CLI, "python", "sdk", "--output", directory], check=True, stdout=subprocess.DEVNULL
            )
            _SDK = Path(directory)
        sys.path.insert(0, str(_SDK))
        try:
            import slew as sdk  # pyright: ignore[reportMissingImports]
        finally:
            sys.path.pop(0)


def golden_option(parser: argparse.ArgumentParser) -> None:
    parser.add_argument(
        "--golden-dir", type=Path, default=GOLDEN if GOLDEN.is_dir() else None,
        help=f"Replay reference traces (automatically used when {GOLDEN} exists)",
    )


def plugin_path(name: str) -> Path:
    path = ROOT / "plugins" / name / f"{name}.wasm"
    if not path.is_file():
        raise FileNotFoundError(f"{path} missing. Run {CLI} library sync --lockfile plugins.lock.json")
    return path


def plugin_source(name: str, output: Path) -> sdk.PluginSourceInfo:
    """Record a portable module path relative to the destination project."""
    path = Path(os.path.relpath(plugin_path(name), output.resolve().parent))
    return {"plugin": f"org.slew.{name}", "version": "1.0.0", "path": path.as_posix(), "fallback": ""}


def load_hex(path: Path, *, bits: int = 32, capacity: int = 1 << 20) -> list[int]:
    """Expand v2.0 raw words, comments and decimal repeat*hex runs for write_rom."""
    if not 1 <= bits <= 32 or capacity <= 0:
        raise ValueError("Invalid ROM width or capacity")
    lines = path.read_text(encoding="ascii").splitlines()
    if not lines or lines[0].strip() != "v2.0 raw":
        raise ValueError(f"{path} needs a v2.0 raw header")
    words: list[int] = []
    for line in lines[1:]:
        for token in line.partition("#")[0].split():
            count, _, literal = token.rpartition("*")
            repeat = int(count) if count else 1
            word = int(literal, 16)
            if (
                token.startswith("*")
                or repeat < 1
                or len(words) + repeat > capacity
                or not 0 <= word < 1 << bits
            ):
                raise ValueError(f"Invalid run {token!r} at word {len(words)} of {path}")
            words.extend([word] * repeat)
    if not words:
        raise ValueError(f"Empty image {path}")
    return words


def host(wasm_cache: Path | None = None) -> sdk.Context:
    """Use as 'with host() as ctx' in standalone Python and 'slew-cli run'."""
    if MANAGED:
        return sdk.managed()
    return sdk.Context(sdk.Client(CLI, wasm_cache=wasm_cache.resolve() if wasm_cache else None), None)


@contextmanager
def open_project(client: sdk.Client, path: Path) -> Iterator[sdk.Project]:
    with client.open(path.resolve()) as project:
        if project.info.get("partial") or project.info.get("warnings"):
            raise ValueError(f"Incomplete import of {path} {project.info}")
        missing = [d for d in project.dependencies() if d["status"] != "loaded"]
        if missing:
            raise ValueError(f"Unresolved dependencies in {path} {missing}")
        yield project


def check_project(project: sdk.Project) -> sdk.MetricsTotals:
    """Check every definition and the hierarchy reachable from main."""
    for result in (project.check(), project.check(scope="hierarchy")):
        if not result["ok"]:
            raise ValueError([d for d in result["diagnostics"] if d["severity"] == "error"])
    totals = project.metrics()["totals"]
    if totals["dangling_wire_ends"] or totals["overlapping_components"] or totals["wire_body_collisions"]:
        raise ValueError(f"Layout defects {totals}")
    return totals


def build_checked(
    client: sdk.Client,
    output: Path,
    main: str,
    build: Callable[[sdk.Project], None],
    *,
    verify: bool = False,
    seed: str | None = None,
) -> sdk.MetricsTotals:
    """Populate a fresh project, save with a guard, reopen and optionally rebuild."""
    output = output.resolve()
    if output.suffix != ".lrs":
        raise ValueError(f"Expected an .lrs destination, got {output}")
    previous = hashlib.sha256(output.read_bytes()).hexdigest() if output.exists() else None
    first: bytes | None = None
    for _ in range(2 if verify else 1):
        with client.create(output, main=main, id_seed=seed or f"slew/examples/{output.stem}/v1") as project:
            build(project)
            guard: sdk.Guard | None = {"destination_sha256": previous} if previous else None
            previous = project.save(guard=guard, backup=False)["source_sha256"]
        data = output.read_bytes()
        if first is not None and data != first:
            raise ValueError(f"Non-deterministic rebuild of {output}")
        first = data
    with open_project(client, output) as saved:
        if verify:
            sources = saved.snapshot(fields=["libraries", "plugin_sources"])
            for plugin in sources["plugin_sources"]:
                name = plugin["plugin"].removeprefix("org.slew.")
                if plugin != plugin_source(name, output):
                    raise ValueError(f"Unexpected module hint in {output} {plugin}")
            for library in sources.get("circuit_libraries", []):
                if library["fallback"] or library["path"] != f"library/{library['id']}.lrs":
                    raise ValueError(f"Non-portable circuit library in {output} {library}")
            for item in saved.check_library_updates()["libraries"]:
                if item["status"] != "synced" or item.get("tier") != "project":
                    raise ValueError(f"Could not resolve {item['id']} relative to {output}")
        return check_project(saved)


def _resolve(
    snapshot: sdk.ProjectSnapshot,
    signals: list[dict[str, Any]],
    targets: Mapping[int, sdk.SignalTarget],
) -> list[sdk.SignalTarget]:
    """Resolve duplicate labels in occurrence order or use an explicit rebuilt component."""
    root = next(c for c in snapshot["circuits"] if c["main"])
    circuits = {c["id"]: c for c in snapshot["circuits"]}
    resolved: dict[int, sdk.SignalTarget] = {}
    watch: list[sdk.SignalTarget] = []
    for signal in signals:
        key = signal["id"]
        target: sdk.SignalTarget
        if key in targets:
            target = targets[key]
        else:
            sheet = root
            path: list[sdk.Selector] = []
            for parent in signal["path"]:
                instance = resolved[parent].get("id")
                if instance is None:
                    raise ValueError(f"Need the rebuilt instance ID for {parent}")
                path.append(instance)
                part = next(c for c in sheet["components"] if c["id"] == instance)
                if "circuit_id" not in part:
                    raise ValueError(f"Expected a child instance at {instance}")
                sheet = circuits[part["circuit_id"]]
            matches = [
                c
                for c in sheet["components"]
                if c["kind"] == signal["kind"]
                and c.get("label", "") == signal["label"]
                and (not signal["tool"] or ("plugin" in c and c["plugin"]["tool"] == signal["tool"]))
            ]
            if signal["index"] >= len(matches):
                raise ValueError(f"No rebuilt target for {signal}. Supply an explicit target.")
            target = {"id": matches[signal["index"]]["id"], "path": path}
        if not signal["path"]:
            resolved[key] = target
        watch.append({"port": signal["port"], **target})
    return watch


def verify_golden(
    project: sdk.Project,
    stem: str,
    *,
    targets: Mapping[int, sdk.SignalTarget] | None = None,
    kinds: AbstractSet[str] | None = None,
    directory: Path,
) -> None:
    """Replay a baseline on a freshly opened project. Keys in targets are original IDs.

    By default compare all signals. Select kinds for redesigned internals. Input
    stimuli still run, and the full top-level Pin contract is always checked.
    """
    trace = json.loads((directory / f"{stem}.json").read_text(encoding="utf-8"))
    snapshot = project.snapshot()
    main = next(c for c in snapshot["circuits"] if c["main"])

    def pins(ports: list[sdk.InterfacePort]) -> list[tuple[str, int, bool]]:
        return sorted((p["label"], p["bits"], p["output"]) for p in ports)

    if pins(main["interface_ports"]) != pins(trace["main"]["interface_ports"]):
        raise ValueError(f"Changed top-level Pins in {stem}")
    signals = trace["signals"]
    columns = [i for i, s in enumerate(signals) if kinds is None or s["kind"] in kinds]
    if not columns:
        raise ValueError("No signals selected")
    selected = {s["id"] for s in trace["steps"] if "id" in s}
    selected.update(parent for i in columns for parent in signals[i]["path"])
    needed = sorted(set(columns) | {i for i, s in enumerate(signals) if s["id"] in selected})
    resolved = dict(zip(needed, _resolve(snapshot, [signals[i] for i in needed], targets or {}), strict=True))
    controls = {
        signals[i]["id"]: t["id"] for i, t in resolved.items() if not signals[i]["path"] and "id" in t
    }
    watch = [resolved[i] for i in columns]
    sim = project.simulation
    start = sim.open()
    if start["ticks"] or start["fault"] or start["diagnostics"] or not start["settled"]:
        raise ValueError(f"Expected a clean initial simulation for {stem}")
    elapsed = 0
    for step in trace["steps"]:
        if "id" in step:
            key = controls[step["id"]]
            if "action" in step:
                control = sim.plugin_action(step["action"], step["argument"], id=key)
            else:
                control = sim.set_input(step["value"], id=key)
            if control["fault"] or not control["settled"] or control["state"]["diagnostics"]:
                raise ValueError(f"Failed stimulus at tick {elapsed} {step}")
        left = step["ticks"]
        while left:
            count = min(left, 256)
            run = sim.run(count, watch=watch, sample_every=1)
            rows = run.get("trace", [])
            if run["fault"] or run["diagnostics"] or run["ticks_advanced"] != count or len(rows) != count:
                raise ValueError(f"Failed simulation at tick {elapsed} in {stem}")
            for row in rows:
                if row["tick"] != elapsed + 1 or not row["settled"]:
                    raise ValueError(f"Invalid sample after tick {elapsed}")
                for i, actual in zip(columns, row["values"], strict=True):
                    expected = trace["rows"][elapsed][i]
                    if expected != actual:
                        raise ValueError(
                            f"{stem} tick {elapsed + 1} {signals[i]} expected {expected}, got {actual}"
                        )
                elapsed += 1
            left -= count
    if elapsed != len(trace["rows"]):
        raise ValueError(f"Incomplete replay of {stem}")
    for ram in trace["ram"]:
        if ram["signal"] not in columns:
            continue
        target = resolved[ram["signal"]]
        if "id" not in target:
            raise ValueError("RAM comparisons require a numeric ID")
        key, path = target["id"], target.get("path")
        if sim.memory_read(id=key, path=path)["nonzero"] != ram["nonzero"]:
            raise ValueError(f"Changed RAM extent in {stem}")
        for address, words in ram["blocks"]:
            if sim.memory_read(address, len(words), id=key, path=path)["words"] != words:
                raise ValueError(f"Changed RAM at {address} in {stem}")
    print(f"{stem} matched {elapsed} ticks × {len(columns)} signals")


class Trace:
    """Check the original four-state output rows and final RAM without external recordings."""

    def __init__(self, project: sdk.Project, watch: list[sdk.SignalTarget]):
        self.sim = project.simulation
        self.watch = watch
        self.digest = hashlib.sha256()
        start = self.sim.open()
        if start["ticks"] or start["fault"] or start["diagnostics"] or not start["settled"]:
            raise ValueError("Initial simulation failed")

    def advance(self, ticks: int) -> None:
        while ticks:
            count = min(ticks, 256)
            result = self.sim.run(count, watch=self.watch, sample_every=1)
            rows = result.get("trace", [])
            if result["fault"] or result["diagnostics"] or len(rows) != count:
                raise ValueError("Incomplete simulation trace")
            for row in rows:
                if not row["settled"]:
                    raise ValueError("Unsettled simulation")
                self.digest.update("".join(row["values"]).encode("ascii"))
            ticks -= count

    def pulse(self, label: str, ticks: int = 4) -> None:
        for value in (1, 0):
            result = self.sim.set_input(value, label=label, kind="Button")
            if result["fault"] or not result["settled"] or result["state"]["diagnostics"]:
                raise ValueError(f"Failed input {label}")
            self.advance(ticks)

    def check(self, stem: str, expected: str, ram: int, path: list[int] | None = None) -> None:
        extent = self.sim.memory_read(id=ram, path=path)["nonzero"]
        blocks = []
        first, end = extent["start"], extent["end_exclusive"]
        if first is not None and end is not None:
            blocks.append([first, self.sim.memory_read(first, end - first, id=ram, path=path)["words"]])
        self.digest.update(json.dumps([extent, blocks], sort_keys=True).encode("ascii"))
        if self.digest.hexdigest() != expected:
            raise ValueError(f"Changed trace or RAM in {stem}")
        print(f"{stem} matched the {len(self.watch)}-signal fingerprint and RAM")
