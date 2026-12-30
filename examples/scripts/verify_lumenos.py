"""Run RV32IM diagnostics, boot LumenOS and fork four interactive sessions."""

from __future__ import annotations

import argparse
import json
import tempfile
from pathlib import Path
from time import perf_counter

from build_lumen_soc import BLOCKS, FIRMWARE, PROJECT, ROM_WORDS, build
from common import (
    ASSETS,
    EXAMPLES,
    MANAGED,
    check_project,
    check_sources,
    host,
    open_project,
    rom_runs,
    sdk,
)

DEVICES = {"ansi_tty", "pixel_array", "ext_keyboard", "rtc_clock", "ext_buzzer"}
WORKLOADS = {
    "uname_halt": "uname\nhalt",
    "ramfs_shell": 'echo "hello v070" > /note.txt; grep v070 /note.txt; wc /note.txt; halt',
    "lumenpy_fib": "py /demo/fib.py\nhalt",
    "lumenpy_art": "py /demo/art.py\nhalt",
}
PANEL = ["HEX", "LED", "HALT"]
CYCLES = "CycleCounter/Cycles"


def equal(target: str, value: int) -> sdk.Condition:
    return {"target": target, "op": "eq", "value": value}


def healthy(state: sdk.SimStateResult | sdk.SimRunResult | sdk.CheckpointResult) -> None:
    if state["fault"] or state["limited"] or state["pending_count"] or state.get("diagnostics"):
        raise ValueError(f"Unhealthy simulation: {str(state)[:1200]}")


def start(sim: sdk.Simulation) -> None:
    state = sim.open()
    healthy(state)
    (plugin,) = state.get("plugins", [])
    if (
        plugin.get("id") != "org.slew.lumen-io"
        or plugin.get("status") != "loaded"
        or state["root"]["name"] != "LumenSoC"
    ):
        raise ValueError(f"Expected LumenSoC with Lumen I/O: {plugin}")


def boot(project: sdk.Project, bringup: bool = False) -> None:
    sim = project.simulation
    start(sim)
    expected = [0x4C554D31, 0xFF, 1] if bringup else [0x4C4F5331, 0x7F, 0]
    until: sdk.Condition | None = (
        None if bringup else {"all": [equal("HEX", expected[0]), equal("LED", expected[1])]}
    )
    begin = perf_counter()
    state = sim.run(
        ticks=40000 if bringup else 20000,
        watch=PANEL + [CYCLES, "PC", "PC address", "Running"],
        until=until,
    )
    seconds = perf_counter() - begin
    healthy(state)
    values = [s["number"] for s in state.get("watch", [])]
    if bringup:
        check_stop(state)
    if values[:3] != expected or (not bringup and state["stop_reason"] != "condition_matched"):
        raise ValueError(f"Unexpected boot result: {state}")
    if values[4] is None or values[4] != values[5] or values[6] != 1 - expected[2]:
        raise ValueError(f"Unexpected PC or run indicator: {values}")
    check_panel(project, expected[0], expected[1])
    name = "RV32IM self-test" if bringup else "LumenOS Greeter"
    print(
        f"{name} (Stable): HEX={values[0]:#010x} LED={values[1]:#04x} HALT={values[2]}, "
        f"{values[3]} cycles, {state['ticks']} ticks, {seconds:.3f} s"
    )


def check_panel(project: sdk.Project, word: int, leds: int) -> None:
    """Read both native panel inputs independently of the named bus probes."""
    sheets = project.snapshot(kinds=["Hex Digit Display", "LED Bar"])["circuits"]
    parts = next(c["components"] for c in sheets if c["main"])
    (display,) = (p for p in parts if p["kind"] == "Hex Digit Display")
    (bar,) = (p for p in parts if p["kind"] == "LED Bar")
    if bar["bits"] != 8 or bar.get("bit_order") != "msb_first":
        raise ValueError("Expected a most-significant-bit-first LED bar")
    state = project.simulation.state(
        watch=[{"id": display["id"], "port": "value"}, {"id": bar["id"], "port": "in"}]
    )
    healthy(state)
    if [s["number"] for s in state.get("watch", [])] != [word, leds]:
        raise ValueError("Panel wiring disagrees with the HEX and LED probes")


def check_stop(state: sdk.SimRunResult) -> None:
    healthy(state)
    (hit,) = state["breakpoint_hits"]
    if (
        state["stop_reason"] != "breakpoint" or state["active_breakpoints"] != [hit["component"]]
        or hit["message"] != "LumenOS halted" or hit["label"] != "HALT" or hit["hit_count"] != 1
    ):
        raise ValueError(f"Expected a single HALT stop: {state}")


def halt(project: sdk.Project, keyboard: int) -> None:
    sim = project.simulation
    event = json.dumps({"type": "text", "text": "\nhalt\n"})
    healthy(sim.plugin_action("input", event, id=keyboard)["state"])
    watch = PANEL + ["PC", "PC address", "Running", CYCLES]
    stopped = sim.run(200000, watch=watch)
    check_stop(stopped)
    values = [s["number"] for s in stopped["watch"]]
    pc, cycles = values[3], values[6]
    if pc is None or cycles is None or values[:6] != [0x48414C54, 0xFF, 1, pc, pc, 0]:
        raise ValueError(f"Invalid halt state: {values}")
    check_panel(project, 0x48414C54, 0xFF)
    # Resume the held level. Board clocks must advance while commits stay frozen.
    held = sim.run(500000, watch=watch)
    healthy(held)
    if (
        held["stop_reason"] != "tick_limit" or held["ticks_advanced"] != 500000
        or held["breakpoint_hits"] or held["active_breakpoints"] != stopped["active_breakpoints"]
        or [s["number"] for s in held["watch"]] != [*values[:6], cycles + 250000]
    ):
        raise ValueError(f"HALT did not hold: {held}")
    check_panel(project, 0x48414C54, 0xFF)
    print(f"HALT breakpoint at tick {stopped['ticks']}, PC={pc:#010x} held for 500000 ticks")


def inspect(project: sdk.Project, path: Path) -> int:
    totals = check_project(project)
    check_sources(project, path, ("lumen-io",))
    if totals["wire_crossings"]:
        raise ValueError("Unexpected wire crossings")
    nets = project.netlist()["circuits"]
    (main,) = [c for c in nets if c["is_main"]]
    if (
        {c["name"] for c in nets} != {"LumenSoC", *BLOCKS}
        or len(main["subcircuits"]) != len(BLOCKS)
        or len(main["clocks"]) != 1
    ):
        raise ValueError("Unexpected hierarchy")
    print(
        f"Clean board with {len(nets)} circuits, "
        f"{sum(len(c['nets']) for c in nets)} nets, {len(main['clocks'])} board clock"
    )
    snapshot = project.snapshot()
    (top,) = [c for c in snapshot["circuits"] if c["main"]]
    if top["name"] != "LumenSoC":
        raise ValueError("Expected LumenSoC as main")
    roms = [c for c in top["components"] if c["kind"] == "ROM"]
    expected = rom_runs(FIRMWARE, ROM_WORDS)
    if sorted(c.get("label", "") for c in roms) != ["Data", "Instruction"] or any(
        (c.get("address_bits"), c["bits"], c.get("contents")) != (16, 32, expected) for c in roms
    ):
        raise ValueError("Both 64K × 32 ROMs must contain lumenos.hex")
    plugins = [c for c in top["components"] if "plugin" in c]
    tools = {c["plugin"]["tool"]: c["id"] for c in plugins if "plugin" in c and "tool" in c}
    if len(plugins) != 5 or set(tools) != DEVICES:
        raise ValueError(f"Expected five resolved Lumen I/O tools: {tools}")
    return tools["ext_keyboard"]


def workload(keyboard: int, name: str, command: str) -> sdk.TestCase:
    # An empty login accepts the default username. Submit each command as real text.
    text = f"\n{command}\n"
    event = json.dumps({"type": "text", "text": text})
    return {
        "name": name,
        "steps": [
            {"plugin_action": {"target": keyboard, "action": "input", "argument": event}},
            {"run": {"ticks": 200000, "until": equal("HALT", 1)}},
            {"assert": {"target": "HEX", "op": "eq", "value": 0x48414C54}},
            {"assert": {"target": "LED", "op": "eq", "value": 0xFF}},
            {"assert": {"target": "HALT", "op": "eq", "value": 1}},
        ],
    }


def batch(
    sim: sdk.Simulation, checkpoint: str, cases: list[sdk.TestCase], jobs: int
) -> tuple[float, dict[str, int]]:
    begin = perf_counter()
    report = sim.batch(cases, checkpoint=checkpoint, jobs=jobs, watch=PANEL)
    seconds = perf_counter() - begin
    if not report["passed"] or report["passed_count"] != len(cases):
        raise ValueError([case for case in report["cases"] if not case["passed"]])
    print(f"simulation_batch: jobs={report['jobs']}, {seconds:.3f} s")
    ticks = {}
    for result in report["cases"]:
        if "name" not in result or "ticks" not in result or "watch" not in result:
            raise ValueError(f"Incomplete case: {result}")
        ticks[result["name"]] = result["ticks"]
        word, leds, halt = [s["number"] for s in result["watch"]["signals"]]
        print(
            f"  {result['name']}: {result['ticks']} ticks, HEX={word:#010x} LED={leds:#04x} HALT={halt}"
        )
    return seconds, ticks


def verify(ctx: sdk.Context, jobs: int, compare: bool, path: Path = PROJECT) -> None:
    # Relative module paths cannot cross Windows drive letters.
    temp_root = ctx.root or (EXAMPLES if Path(tempfile.gettempdir()).drive != EXAMPLES.drive else None)
    with open_project(ctx.client, path) as project, tempfile.TemporaryDirectory(dir=temp_root) as tmp:
        keyboard = inspect(project, path)
        sim = project.simulation
        diagnostic = Path(tmp) / "bringup.lrs"
        build(ctx.client, ASSETS / "bringup.hex", diagnostic)
        with open_project(ctx.client, diagnostic) as test:
            boot(test, bringup=True)
        boot(project)
        saved = sim.checkpoint("greeter")
        healthy(saved)
        print(f"simulation_checkpoint: {saved.get('label')}, {saved['bytes']} bytes")
        handle = saved["checkpoint_id"]
        cases = [workload(keyboard, name, command) for name, command in WORKLOADS.items()]
        seconds, ticks = batch(sim, handle, cases, jobs)
        if compare and jobs > 1:
            serial, baseline = batch(sim, handle, cases, 1)
            if baseline != ticks:
                raise ValueError("Forks took different tick counts in the sequential replay")
            print(f"Speedup over one job: {serial / seconds:.2f}x")
        parent = sim.state(watch=PANEL)
        healthy(parent)
        if (
            parent["ticks"] != saved["ticks"]
            or "watch" not in parent
            or parent["watch"][2]["number"] != 0
        ):
            raise ValueError("The parent advanced during batch execution")
        halt(project, keyboard)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--project", type=Path, default=PROJECT)
    if not MANAGED:
        parser.add_argument("--wasm-cache", type=Path)
    parser.add_argument("--compare", action="store_true", help="time a one-job replay too")
    args = parser.parse_args()
    if not 1 <= args.jobs <= 64:
        parser.error("--jobs must be in 1..64")
    with host(None if MANAGED else args.wasm_cache) as ctx:
        verify(ctx, args.jobs, args.compare, args.project)


if __name__ == "__main__":
    main()
