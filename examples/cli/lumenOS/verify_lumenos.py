#!/usr/bin/env python3
"""Run RV32IM diagnostics, boot LumenOS and fork four interactive sessions."""

import argparse
import json
import tempfile
from pathlib import Path
from time import perf_counter

from build_lumen_soc import BLOCKS, HERE, PROJECT, agent, build, check, image, session

DEVICES = {"ansi_tty", "pixel_array", "ext_keyboard", "rtc_clock", "ext_buzzer"}
WORKLOADS = {
    "uname_halt": "uname\nhalt",
    "ramfs_shell": 'echo "hello v070" > /note.txt; grep v070 /note.txt; wc /note.txt; halt',
    "lumenpy_fib": "py /demo/fib.py\nhalt",
    "lumenpy_art": "py /demo/art.py\nhalt",
}
PANEL = ["HEX", "LED", "HALT"]
CYCLES = "CycleCounter/Cycles"


def equal(target, value):
    return {"target": target, "op": "eq", "value": value}


def healthy(state):
    if (
        state["engine"] != "stable"
        or state["fallback_reason"]
        or state.get("error")
        or state.get("failure")
        or state["limited"]
        or state["pending_count"]
        or state.get("diagnostics")
    ):
        raise ValueError(f"Unhealthy simulation: {str(state)[:1200]}")


def start(run):
    state = run("simulation_open", mode="stable")
    healthy(state)
    (plugin,) = state["plugins"]
    if (
        state["wasm_engine"] != "wasmtime"
        or plugin["id"] != "org.logisim-rs.lumen-io"
        or plugin["status"] != "loaded"
        or state["root"]["name"] != "LumenSoC"
    ):
        raise ValueError(f"Expected LumenSoC with Lumen I/O: {plugin}")


def boot(run, bringup=False):
    start(run)
    expected = [0x4C554D31, 0xFF, 1] if bringup else [0x4C4F5331, 0x7F, 0]
    until = equal("HALT", 1) if bringup else {"all": [equal("HEX", expected[0]), equal("LED", expected[1])]}
    begin = perf_counter()
    state = run(
        "simulation_run", ticks=40000 if bringup else 20000, watch=PANEL + [CYCLES, "PC"], until=until
    )
    seconds = perf_counter() - begin
    healthy(state)
    values = [s["number"] for s in state["watch"]]
    if state["stop_reason"] != "condition_matched" or values[:3] != expected:
        raise ValueError(f"Unexpected boot result: {state}")
    name = "RV32IM self-test" if bringup else "LumenOS Greeter"
    print(
        f"{name} (Stable): HEX={values[0]:#010x} LED={values[1]:#04x} HALT={values[2]}, "
        f"{values[3]} cycles, {state['ticks']} ticks, {seconds:.3f} s"
    )


def inspect(run):
    summary = check(run)
    nets = run("project_netlist")["circuits"]
    (main,) = [c for c in nets if c["is_main"]]
    if {c["name"] for c in nets} != {"LumenSoC", *BLOCKS} or len(main["subcircuits"]) != len(BLOCKS):
        raise ValueError("Unexpected hierarchy")
    print(
        f"project_check: {summary}, project_netlist: {len(nets)} circuits, "
        f"{sum(len(c['nets']) for c in nets)} nets, {len(main['clocks'])} board clock"
    )
    (top,) = [c for c in run("project_snapshot")["circuits"] if c["name"] == "LumenSoC"]
    roms = [c for c in top["components"] if c["kind"] == "ROM"]
    expected = image(HERE / "lumenos.hex")
    if sorted(c["label"] for c in roms) != ["Data", "Instruction"] or any(
        (c["address_bits"], c["bits"], c["contents"]) != (16, 32, expected) for c in roms
    ):
        raise ValueError("Both 64K × 32 ROMs must contain lumenos.hex")
    plugins = [c for c in top["components"] if "plugin" in c]
    tools = {c["plugin"]["tool"]: c["id"] for c in plugins if "tool" in c}
    if len(plugins) != 5 or set(tools) != DEVICES:
        raise ValueError(f"Expected five resolved Lumen I/O tools: {tools}")
    return tools["ext_keyboard"]


def workload(keyboard, name, command):
    # An empty login accepts the default username. Submit each command as real text.
    text = f"\n{command}\n"
    event = json.dumps({"type": "text", "text": text})
    return {
        "name": name,
        "steps": [
            {"plugin_action": {"target": keyboard, "action": "input", "argument": event}},
            {"run": {"ticks": 200000, "until": equal("HALT", 1)}},
            {"assert": equal("HEX", 0x48414C54)},
            {"assert": equal("LED", 0xFF)},
            {"assert": equal("HALT", 1)},
        ],
    }


def batch(run, checkpoint, cases, jobs):
    begin = perf_counter()
    report = run("simulation_batch", checkpoint=checkpoint, jobs=jobs, watch=PANEL, cases=cases)
    seconds = perf_counter() - begin
    if not report["passed"] or report["passed_count"] != len(cases):
        raise ValueError([case for case in report["cases"] if not case["passed"]])
    print(f"simulation_batch: jobs={report['jobs']}, {seconds:.3f} s")
    ticks = {}
    for result in report["cases"]:
        ticks[result["name"]] = result["ticks"]
        word, leds, halt = [s["number"] for s in result["watch"]["signals"]]
        print(f"  {result['name']}: {result['ticks']} ticks, HEX={word:#010x} LED={leds:#04x} HALT={halt}")
    return seconds, ticks


def verify(call, jobs, compare):
    # Relative module paths cannot cross Windows drive letters.
    temp_root = HERE if Path(tempfile.gettempdir()).drive != HERE.drive else None
    with session(call, PROJECT) as run, tempfile.TemporaryDirectory(dir=temp_root) as tmp:
        keyboard = inspect(run)
        diagnostic = Path(tmp) / "bringup.lrs"
        build(call, HERE / "bringup.hex", diagnostic)
        with session(call, diagnostic) as test:
            boot(test, bringup=True)
        boot(run)
        saved = run("simulation_checkpoint", label="greeter")
        healthy(saved)
        print(f"simulation_checkpoint: {saved['label']}, {saved['bytes']} bytes")
        handle = saved["checkpoint_id"]
        cases = [workload(keyboard, name, command) for name, command in WORKLOADS.items()]
        seconds, ticks = batch(run, handle, cases, jobs)
        if compare and jobs > 1:
            serial, baseline = batch(run, handle, cases, 1)
            if baseline != ticks:
                raise ValueError("Forks took different tick counts in the sequential replay")
            print(f"Speedup over one job: {serial / seconds:.2f}x")
        parent = run("simulation_state", watch=PANEL)
        healthy(parent)
        if parent["ticks"] != saved["ticks"] or parent["watch"][2]["number"] != 0:
            raise ValueError("The parent advanced during batch execution")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--wasm-cache", type=Path)
    parser.add_argument("--compare", action="store_true", help="time a one-job replay too")
    args = parser.parse_args()
    if not 1 <= args.jobs <= 64:
        parser.error("--jobs must be in 1..64")
    with agent(args.wasm_cache) as call:
        verify(call, args.jobs, args.compare)


if __name__ == "__main__":
    main()
