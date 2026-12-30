"""Shared paths, deterministic Protocol 2 builds and four-state example checks."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
from collections.abc import Callable, Iterator, Mapping, Sequence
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
        "--golden-dir", type=Path,
        default=GOLDEN if (ROOT / "Cargo.toml").is_file() and GOLDEN.is_dir() else None,
        help=f"Replay reference traces (source checkouts also use {GOLDEN} when present)",
    )


def plugin_path(name: str) -> Path:
    path = ROOT / "plugins" / name / f"{name}.wasm"
    if not path.is_file():
        raise FileNotFoundError(f"{path} missing. Run {CLI} library sync --lockfile plugins.lock.json")
    return path


def plugin_source(client: sdk.Client, name: str, output: Path) -> sdk.PluginSourceInfo:
    """Record a portable module path relative to the destination project."""
    module = plugin_path(name)
    meta = client.plugin_catalog(module)
    path = Path(os.path.relpath(module, output.resolve().parent))
    return {"plugin": meta["id"], "version": meta["version"], "path": path.as_posix(), "fallback": ""}


def import_library(project: sdk.Project, path: Path, circuits: Sequence[str] = ()) -> dict[str, int]:
    """Look up exports by upstream identity, independent of the local namespace."""
    with open_project(project.client, path) as source:
        exports = {
            c["agent_id"]: c["name"]
            for c in source.snapshot(fields=["libraries"])["circuits"]
            if c.get("visibility") == "public"
        }
    added = project.add_library(path, circuits=circuits)
    library = added["library"]
    if library is None:
        raise ValueError(f"Expected circuit library {path}")
    ids = added["import_ids"][library["id"]]
    return {name: ids[key] for key, name in exports.items() if not circuits or name in circuits}


def split_fields(
    sheet: sdk.CircuitBuilder,
    nets: dict[str, list[sdk.PortRef]],
    bus: str,
    fields: Sequence[tuple[str | None, int]],
    at: sdk.Point = (0, 0),
) -> None:
    """Wire low field first, skipping unnamed gaps and allowing repeated nets."""
    names = []
    mapping: list[int | None] = []
    for name, width in fields:
        mapping.extend([len(names) if name else None] * width)
        if name:
            names.append(name)
    # Omit the default east facing to preserve the original seeded component IDs.
    split = sheet.add(
        "Splitter", at, props={"input_bits": len(mapping), "fanout": len(names), "mapping": mapping}
    )
    nets[bus].append(split["combined"])
    for i, name in enumerate(names):
        nets[name].append(split[f"split{i}"])


def local_policy() -> sdk.RoutingPolicy:
    return sdk.RoutingPolicy(preset="low_crossing", avoid_labels="estimated", forbid_dangling=True)


def load_hex(path: Path, *, bits: int = 32, capacity: int = 1 << 20) -> list[int]:
    """Independently expand v2.0 raw words and decimal repeat*hex runs for verification."""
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


def rom_runs(path: Path, capacity: int) -> list[list[int]]:
    """Snapshot boundaries include the return to zero after the last loaded word."""
    words = load_hex(path, capacity=capacity)
    if len(words) < capacity:
        words.append(0)
    return [[i, w] for i, w in enumerate(words) if w != (words[i - 1] if i else 0)]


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


def check_sources(
    project: sdk.Project, output: Path, modules: Sequence[str], libraries: Sequence[str] = ()
) -> None:
    """Reject extra dependencies, absolute fallbacks and non-project resolution."""
    sources = project.snapshot(fields=["libraries", "plugin_sources"])
    expected = [plugin_source(project.client, name, output) for name in modules]
    if sources["plugin_sources"] != expected:
        raise ValueError(f"Unexpected Wasm sources in {output} {sources['plugin_sources']}")
    hints = sources.get("circuit_libraries", [])
    if sorted(lib["path"] for lib in hints) != sorted(f"library/{name}" for name in libraries) or any(
        lib["fallback"] for lib in hints
    ):
        raise ValueError(f"Unexpected circuit libraries in {output} {hints}")
    for item in project.check_library_updates()["libraries"]:
        if item["status"] != "synced" or item.get("tier") != "project":
            raise ValueError(f"Could not resolve {item['id']} relative to {output}")


def check_display(project: sdk.Project, main: sdk.CircuitMetrics, source: str) -> None:
    """Require one dot-free eight-digit display directly on the named 32-bit net."""
    (sheet,) = project.snapshot(main["id"], kinds=["Hex Digit Display"])["circuits"]
    (display,) = sheet["components"]
    (port,) = display["ports"]
    if display.get("digits") != 8 or display.get("show_dp") or port["name"] != "value":
        raise ValueError(f"Unexpected display in {main['name']}")
    (board,) = project.netlist(main["id"])["circuits"]
    (net,) = (
        n for n in board["nets"] if any(e["component_id"] == display["id"] for e in n["endpoints"])
    )
    lane = next(n for n in main["nets"] if n["id"] == net["net_id"])
    if (
        net["bits"] != 32
        or lane["crossings"]
        or lane["wire_length"] > 1100
        or lane["bends"] > 5
        or not any(e["label"] == source for e in net["endpoints"])
    ):
        raise ValueError(f"Expected a clear {source} bus in {main['name']}: {lane}")


def check_course_digits(project: sdk.Project) -> None:
    main = next(c for c in project.snapshot(kinds=["Hex Digit Display"])["circuits"] if c["main"])
    (display,) = main["components"]
    state = project.simulation.state(
        watch=[{"kind": "Pin", "label": "LedData"}, {"id": display["id"], "port": "value"}]
    )
    word, shown = [item["binary"] for item in state["watch"]]
    if state["fault"] or state["diagnostics"] or shown != word:
        raise ValueError(f"Display disagrees with LedData in {main['name']}")


def check_warnings(project: sdk.Project, result: sdk.CheckResult) -> None:
    """Allow only the ideal pipeline's unpulled tri-state bus."""
    if not result["diagnostics"]:
        return
    main = next(
        c for c in project.snapshot(kinds=["Controlled Buffer"])["circuits"] if c["main"]
    )
    devices = {c["id"]: c["kind"] for c in main["components"]}
    for issue in result["diagnostics"]:
        if len(issue["components"]) != 1:
            raise ValueError(issue)
        part = issue["components"][0]
        if (
            issue["circuit_id"] == main["id"]
            and issue["code"] == "unpulled_tri_state"
            and main["name"] == "◇理想流水线"
            and devices.get(part) == "Controlled Buffer"
        ):
            continue
        raise ValueError(f"Unexpected circuit warning {issue}")


def check_project(
    project: sdk.Project, *, measured: bool = True, display: str | None = None
) -> sdk.MetricsTotals:
    """Check every definition and the hierarchy reachable from main."""
    for result in (project.check(), project.check(scope="hierarchy")):
        if not result["ok"]:
            raise ValueError([d for d in result["diagnostics"] if d["severity"] == "error"])
        check_warnings(project, result)
    options = sdk.MetricsOptions()
    if measured:
        options = sdk.MetricsOptions(quality=True, labels="measured", text_scope="static")
    report = project.metrics(**options)
    totals = report["totals"]
    if totals["dangling_wire_ends"] or totals["overlapping_components"] or totals["wire_body_collisions"]:
        raise ValueError(f"Layout defects {totals}")
    if measured:
        for sheet in report["circuits"]:
            if display and sheet["is_main"]:
                check_display(project, sheet, display)
            layout = sheet["layout"]
            if layout["label_overlaps"]:
                raise ValueError(f"Overlapping static labels in {sheet['name']}: {layout['label_overlaps']}")
            if missing := layout["labels"].get("incomplete_kinds"):
                raise ValueError(f"Incomplete labels in {sheet['name']} {missing}")
            for hit in layout["wire_label_collisions"]:
                if hit["relation"] == "unrelated" and hit["owner"]["object_kind"] == "width_caption":
                    raise ValueError(f"Obstructed width in {sheet['name']} {hit}")
    return totals


def build_checked(
    client: sdk.Client,
    output: Path,
    main: str,
    build: Callable[[sdk.Project], None],
    *,
    verify: bool = False,
    seed: str | None = None,
    modules: Sequence[str] = (),
    libraries: Sequence[str] = (),
    display: str | None = None,
) -> sdk.MetricsTotals:
    """Check fresh candidates before publishing once under the original destination guard."""
    output = output.resolve()
    if output.suffix != ".lrs":
        raise ValueError(f"Expected an .lrs destination, got {output}")
    guard: sdk.Guard = {}
    if output.exists():
        guard["destination_sha256"] = hashlib.sha256(output.read_bytes()).hexdigest()
    with TemporaryDirectory(dir=output.parent) as temp:
        first = None
        for attempt in range(2 if verify else 1):
            with client.create(
                output, main=main, id_seed=seed or f"slew/examples/{output.stem}/v1"
            ) as project:
                build(project)
                check_sources(project, output, modules, libraries)
                check_project(project, measured=verify, display=display)
                if verify:
                    copy = Path(temp) / f"{attempt}.lrs"
                    project.convert(copy, backup=False)
                    if first is None:
                        first = copy.read_bytes()
                        continue
                    if copy.read_bytes() != first:
                        raise ValueError(f"Non-deterministic rebuild of {output}")
                project.save(guard=guard, backup=False)
    with open_project(client, output) as saved:
        check_sources(saved, output, modules, libraries)
        return check_project(saved, measured=verify, display=display)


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


def samples(sim: sdk.Simulation, watch: list[sdk.SignalTarget], ticks: int) -> Iterator[sdk.TraceSample]:
    """Bound each trace request and reject missing or unsettled ticks in either replay mode."""
    while ticks:
        count = min(ticks, 256)
        run = sim.run(count, watch=watch, sample_every=1)
        rows = run.get("trace", [])
        if run["fault"] or run["diagnostics"] or run["ticks_advanced"] != count or len(rows) != count:
            raise ValueError(f"Incomplete simulation trace at tick {run['ticks']}")
        for row in rows:
            if not row["settled"]:
                raise ValueError(f"Unsettled simulation at tick {row['tick']}")
            yield row
        ticks -= count


def ram_words(
    sim: sdk.Simulation, ram: int, path: Sequence[sdk.Selector] | None, start: int, size: int
) -> list[int]:
    words = []
    for offset in range(0, size, 4096):
        page = sim.memory_read(start + offset, min(4096, size - offset), id=ram, path=path)
        words.extend(page["words"])
    return words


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
    # Combine the eight historical inputs left to right. Retain the original
    # column indices for RAM and stimuli, skipping the retired decimal points.
    panel = [i for i in columns if signals[i]["kind"] == "Hex Digit Display"]
    if panel:
        digits = sorted((i for i in panel if signals[i]["port"] == 0), key=lambda i: signals[i]["position"][0])
        if len(digits) != 8 or len({signals[i]["position"][0] for i in digits}) != 8:
            raise ValueError(f"Expected eight recorded nibbles for {stem}")
        first = digits[0]
        columns = [i for i in columns if i not in panel or i == first]
        signals[first] = {**signals[first], "index": 0, "port": "value"}
        for row in trace["rows"]:
            row[first] = "".join(row[i] for i in digits)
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
        for row in samples(sim, watch, step["ticks"]):
            if row["tick"] != elapsed + 1:
                raise ValueError(f"Invalid sample after tick {elapsed}")
            for i, actual in zip(columns, row["values"], strict=True):
                expected = trace["rows"][elapsed][i]
                if expected != actual:
                    raise ValueError(
                        f"{stem} tick {elapsed + 1} {signals[i]} expected {expected}, got {actual}"
                    )
            elapsed += 1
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
            if ram_words(sim, key, path, address, len(words)) != words:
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
        for row in samples(self.sim, self.watch, ticks):
            self.digest.update("".join(row["values"]).encode("ascii"))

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
            blocks.append([first, ram_words(self.sim, ram, path, first, end - first)])
        self.digest.update(json.dumps([extent, blocks], sort_keys=True).encode("ascii"))
        if self.digest.hexdigest() != expected:
            raise ValueError(f"Changed trace or RAM in {stem}")
        print(f"{stem} matched the {len(self.watch)}-signal fingerprint and RAM")
