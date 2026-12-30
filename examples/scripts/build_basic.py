"""Build the three starter boards and a native instrument panel."""

from __future__ import annotations

import argparse
from functools import partial
from itertools import pairwise
from pathlib import Path

from common import (
    EXAMPLES,
    build_checked,
    golden_option,
    host,
    open_project,
    plugin_source,
    samples,
    sdk,
    verify_golden,
)


def wire(sheet: sdk.CircuitBuilder, *points: sdk.Point) -> None:
    for start, end in pairwise(points):
        sheet.add_raw_wire(start, end)


def adder(project: sdk.Project) -> None:
    with project.edit() as batch:
        c = batch.circuit(1)
        c.add("Pin", (100, 100), bits=4, label="A", props={"three_state": False})
        c.add("Pin", (100, 200), bits=4, label="B", props={"three_state": False})
        c.add("Adder", (250, 150), bits=4)
        c.add("Probe", (340, 150), label="Sum", facing="west", props={"radix": "hex"})
        c.add("Ground", (230, 80), facing="north")
        c.add("LED", (340, 230), label="Carry", props={"label_facing": "east"})
        wire(c, (100, 100), (160, 100), (160, 140), (210, 140))
        wire(c, (100, 200), (160, 200), (160, 160), (210, 160))
        wire(c, (230, 80), (230, 130))
        wire(c, (250, 150), (340, 150))
        wire(c, (230, 170), (230, 230), (340, 230))


def counter(project: sdk.Project) -> None:
    with project.edit() as batch:
        c = batch.circuit(1)
        # Preserve the Clock, Count register and Count probe selectors 1, 2, 3.
        c.add(
            "Clock", (120, 270), label="Clock", props={"high_ticks": 1, "low_ticks": 1}
        )
        c.add(
            "Counter",
            (280, 160),
            bits=4,
            label="Count",
            props={"trigger": "rising", "counter_max": 15, "counter_overflow": "wrap"},
        )
        c.add("Probe", (390, 160), label="Count", facing="west", props={"radix": "hex"})
        c.add("LED", (390, 230), label="Limit", props={"label_facing": "east"})
        c.add("Power", (200, 80))
        c.add("Ground", (330, 80), facing="north")
        c.add("Ground", (330, 270), facing="east")
        c.add("Constant", (120, 160), bits=4, value=0)
        c.add("Constant", (120, 110), value=0)
        c.add("Constant", (120, 210), value=0)
        wire(c, (120, 270), (260, 270), (260, 180))
        wire(c, (280, 160), (390, 160))
        wire(c, (280, 170), (360, 170), (360, 230), (390, 230))
        wire(c, (200, 80), (200, 140), (260, 140))
        wire(c, (330, 80), (330, 140), (270, 140))
        wire(c, (330, 270), (270, 270), (270, 180))
        wire(c, (120, 160), (250, 160))
        wire(c, (120, 110), (170, 110), (170, 150), (250, 150))
        wire(c, (120, 210), (170, 210), (170, 170), (250, 170))


def instruments(project: sdk.Project) -> None:
    with project.edit() as batch:
        c = batch.circuit(1)
        for x, y, w, h, title, color in (
            (40, 60, 510, 310, "16-bit counter", "#2865AF"),
            (570, 60, 340, 310, "Low byte", "#097C75"),
            (40, 400, 870, 130, "Power-on reset", "#87499B"),
        ):
            c.add_frame(
                (x, y),
                width=w,
                height=h,
                label=title,
                color=color,
                fill_alpha=14,
                font={"size": 17, "bold": True},
            )

        c.add("Clock", (130, 330), label="Clock", props={"high_ticks": 1, "low_ticks": 1})
        c.add("Counter", (280, 230), bits=16, props={"trigger": "rising", "counter_max": 65535})
        c.add("Power", (210, 130))
        c.add("Ground", (310, 130), facing="north")
        wire(c, (210, 130), (210, 180), (260, 180), (260, 210))
        wire(c, (310, 130), (310, 180), (270, 180), (270, 210))
        wire(c, (130, 330), (260, 330), (260, 250))
        for y, bits, dy in [(170, 1, -10), (230, 16, 0), (290, 1, 10)]:
            c.add("Constant", (130, y), bits=bits, value=0)
            if dy:
                wire(c, (130, y), (180, y), (180, 230 + dy), (250, 230 + dy))
            else:
                wire(c, (130, y), (250, y))

        c.add_hex_display((370, 180), digits=4, show_dp=False)
        c.add_bit_slice((660, 230), input_bits=16, bits=8, lsb=0)
        c.add_led_bar((770, 230), bits=8, bit_order="msb_first", on_color=(28, 189, 148, 255))
        c.add_reduction_gate((790, 310), bits=8, op="nor")
        c.add("LED", (840, 310), label="Zero", props={"on_color": [28, 189, 148, 255]})
        wire(c, (280, 230), (370, 230), (620, 230))
        wire(c, (370, 230), (370, 180))
        wire(c, (660, 230), (710, 230), (770, 230))
        wire(c, (710, 230), (710, 310), (750, 310))
        wire(c, (790, 310), (840, 310))
        c.add_callout((730, 140), dx=-90, dy=70, elbow="hv", label="Take bits 7 to 0", color="#097C75")

        c.add_reset_pulse((130, 470), ticks=2, label="Boot", label_facing="north")
        c.add_breakpoint(
            (430, 470), active_high=False, label="Ready", label_facing="north", message="Reset released"
        )
        wire(c, (130, 470), (270, 470), (430, 470))
        wire(c, (270, 470), (270, 250))
        c.add_callout((650, 470), dx=-180, label="Pause on release at tick 2", color="#87499B")


def register_file(project: sdk.Project) -> None:
    source = plugin_source(project.client, "course", EXAMPLES / "register-file.lrs")
    with project.edit() as batch:
        c = batch.circuit(1)
        c.add_plugin(
            source,
            "register-file",
            (410, 170),
            label="Register File",
            props={"trigger": "rising"},
        )
        for y, bits, label in [
            (160, 32, "W"),
            (340, 5, "Write address"),
            (430, 5, "Read address A"),
        ]:
            c.add("Pin", (150, y), label=label, bits=bits, props={"three_state": False})
        c.add(
            "Probe", (510, 120), label="Read A", facing="west", props={"radix": "hex"}
        )
        c.add("Constant", (240, 290), value=1)
        c.add(
            "Clock", (150, 250), label="Clock", props={"high_ticks": 1, "low_ticks": 1}
        )
        c.add(
            "Probe", (510, 220), label="Read B", facing="west", props={"radix": "hex"}
        )
        wire(c, (150, 160), (250, 160))
        wire(c, (150, 250), (250, 250))
        wire(c, (240, 290), (290, 290), (290, 260))
        wire(c, (150, 340), (320, 340), (320, 260))
        wire(c, (150, 430), (360, 430), (360, 260))
        wire(c, (410, 120), (510, 120))
        wire(c, (410, 220), (510, 220))

        # The second read was originally unselected (XXXXX). A display decoder
        # holds its outputs at X until enabled, then latches the letter b. Its
        # top segment is low, passing the slider address. The middle segment
        # lights the ready indicator even after the button is released.
        c.add(
            "Slider",
            (570, 330),
            bits=5,
            label="Read address B",
            facing="west",
            props={"slider_value": 1},
        )
        c.add(
            "Bit Selector", (480, 330), bits=5, facing="west", props={"group_bits": 5}
        )
        c.add("7-Segment Display Decoder", (540, 450), facing="west")
        c.add(
            "Button",
            (640, 390),
            label="Enable B",
            facing="west",
            props={"label_facing": "east"},
        )
        c.add("Constant", (640, 450), bits=4, value=0xB, facing="west")
        c.add("Constant", (640, 510), value=1, facing="west")
        c.add(
            "LED",
            (450, 480),
            facing="east",
            label="B ready",
            props={"label_facing": "west"},
        )
        wire(c, (480, 330), (380, 330), (380, 260))
        wire(c, (570, 330), (510, 330))
        wire(c, (490, 340), (490, 420), (540, 420))
        wire(c, (540, 480), (450, 480))
        wire(c, (640, 390), (560, 390), (560, 410))
        wire(c, (640, 450), (580, 450))
        wire(c, (640, 510), (570, 510), (560, 510), (550, 510))
        for x in (550, 560, 570):
            wire(c, (x, 510), (x, 490))


def verify_adder(project: sdk.Project) -> None:
    sim = project.simulation
    rows = sim.truth_table()["rows"]
    sums = {
        (int(r["inputs"]["A"]), int(r["inputs"]["B"])): r["outputs"]["Sum"]["number"]
        for r in rows
    }
    if sums != {(a, b): (a + b) % 16 for a in range(16) for b in range(16)}:
        raise ValueError("Incorrect four-bit adder truth table")
    sim.open()
    sim.set_input(15, label="A")
    for b in (0, 1):
        sim.set_input(b, label="B")
        state = sim.state(watch=["Carry"])
        if [s["number"] for s in state.get("watch", [])] != [b]:
            raise ValueError(f"Incorrect carry for 15 + {b}")
    print("Adder passed all 256 binary input pairs")


def verify_counter(project: sdk.Project) -> None:
    sim = project.simulation
    sim.open()
    run = sim.run(64, watch=[1, {"id": 2, "port": 0}, 3, "Limit"], sample_every=1)
    for tick, row in zip(range(1, 65), run.get("trace", []), strict=True):
        word = f"{(tick + 1) // 2 % 16:04b}"
        limit = "1" if word == "1111" else "0"
        if not row["settled"] or row["values"] != [str(tick % 2), word, word, limit]:
            raise ValueError(f"Unexpected counter sample at tick {tick}: {row}")
    print("Counter passed two full modulo-16 cycles")


def verify_instruments(project: sdk.Project) -> None:
    (sheet,) = project.snapshot()["circuits"]
    ids = {part["kind"]: part["id"] for part in sheet["components"]}
    watch: list[sdk.SignalTarget] = [
        {"id": ids["Hex Digit Display"], "port": "value"},
        {"id": ids["LED Bar"], "port": "in"},
        {"label": "Zero"},
    ]
    sim = project.simulation
    sim.open()
    for hit_count in (1, 2):
        result = sim.run(20, watch=watch)
        (hit,) = result["breakpoint_hits"]
        if (
            result["stop_reason"] != "breakpoint"
            or result["ticks_advanced"] != 2
            or result["fault"]
            or result["diagnostics"]
            or hit["hit_count"] != hit_count
            or hit["label"] != "Ready"
            or hit["message"] != "Reset released"
            or result["active_breakpoints"] != [hit["component"]]
            or [value["number"] for value in result["watch"]] != [0, 0, 1]
        ):
            raise ValueError(f"Unexpected release {result}")
        # A held trigger must let the next 256 rising edges through, including byte wrap.
        for tick, row in enumerate(samples(sim, watch, 512), 1):
            count = (tick + 1) // 2
            byte = count & 255
            if row["values"] != [f"{count:016b}", f"{byte:08b}", str(int(byte == 0))]:
                raise ValueError(f"Unexpected instruments at {row}")
        if hit_count == 1:
            pulse = sim.trigger_reset_pulse("Boot")
            if (
                not pulse["settled"]
                or pulse["fault"]
                or pulse["state"]["active_breakpoints"]
                or pulse["state"]["reset_pulse_remaining"][str(ids["Reset Pulse"])] != 2
            ):
                raise ValueError(f"Reset did not re-arm the breakpoint {pulse}")
    print("Instruments paused twice on reset release and counted through both low-byte wraps")


def verify_register_file(project: sdk.Project, *, golden: Path | None) -> None:
    if golden is not None:
        verify_golden(project, "register-file", directory=golden)

    # Reproduce slew-bench's width-prefixed, least-significant-bit-first FNV-1a
    # digest even in a release archive without the original golden recording.
    sim = project.simulation
    if not sim.open()["created"]:
        sim.reset()
    sim.set_input(1, label="Write address")
    sim.set_input(1, label="Read address A")
    digest = 0xCBF29CE484222325
    for i in range(512):
        sim.set_input(0x5A000000 + i, label="W")
        run = sim.run(1, watch=["Read A", "Read B"], sample_every=1)
        (sample,) = run.get("trace", [])
        a, b = sample["values"]
        if run["fault"] or run["diagnostics"] or not sample["settled"] or b != "X" * 32:
            raise ValueError(f"Unexpected register file state at tick {i + 1}")
        for byte in [len(a), *("01XE".index(bit) for bit in reversed(a))]:
            digest = ((digest ^ byte) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    if digest != 0xA2689CFFB70FF825:
        raise ValueError(f"Unexpected register file digest {digest:016x}")
    sim.set_input(1, label="Enable B")
    sim.set_input(0, label="Enable B")
    sim.plugin_action("write", "1 DEADBEEF", id=1)
    state = sim.state(watch=["Read A", "Read B", "B ready"])
    if [s["number"] for s in state.get("watch", [])] != [0xDEADBEEF, 0xDEADBEEF, 1]:
        raise ValueError("Both ports should read register 1 after the write action")
    print(f"Register file passed 512 ticks ({digest:016x}) and dual readback")


def build_all(ctx: sdk.Context, check: bool, golden: Path | None) -> None:
    for stem, name, populate, test in [
        ("adder", "Adder", adder, verify_adder),
        ("counter", "Counter", counter, verify_counter),
        ("instruments", "Instruments", instruments, verify_instruments),
        ("register-file", "RegisterFile", register_file, partial(verify_register_file, golden=golden)),
    ]:
        output = EXAMPLES / f"{stem}.lrs"
        totals = build_checked(
            ctx.client, output, name, populate, verify=check,
            modules=("course",) if stem == "register-file" else (),
        )
        if totals["wire_crossings"] or totals.get("wire_label_collisions"):
            raise ValueError(f"Obstructed wiring in {output}")
        print(
            f"{output.name}: {totals['components']} components, {totals['wires']} wires"
        )
        if check:
            with open_project(ctx.client, output) as saved:
                test(saved)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--verify",
        action="store_true",
        help="rebuild twice and simulate the saved boards",
    )
    golden_option(parser)
    args = parser.parse_args()
    with host() as ctx:
        build_all(ctx, args.verify, args.golden_dir)


if __name__ == "__main__":
    main()
