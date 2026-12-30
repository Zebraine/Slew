"""Build the Snake and Ping-Pong boards from the shared G16 library and game ROMs."""

from __future__ import annotations

import argparse
import json
from functools import partial
from pathlib import Path

from common import (
    ASSETS,
    EXAMPLES,
    LIBRARY,
    Trace,
    build_checked,
    golden_option,
    host,
    load_hex,
    open_project,
    plugin_source,
    sdk,
    verify_golden,
)

CPU = "G16 CPU"
IO = "G16 memory and IO"
CORE = LIBRARY / "g16-core.lrs"


def annotate(patch: sdk.PatchBuilder, title: str, controls: str) -> None:
    blue, teal, violet = "#285CA5", "#08746D", "#6751A3"
    for x, y, width, height, label, color in (
        (20, 120, 310, 280, "01    Program ROM", blue),
        (20, 460, 310, 280, "Clock and reset", blue),
        (360, 120, 480, 620, "02    Processor", blue),
        (870, 120, 490, 620, "03    Memory and I/O", teal),
        (1500, 120, 440, 280, "04    Display", teal),
        (1500, 460, 440, 280, "Keyboard", teal),
        (20, 800, 980, 120, "Status", violet),
        (1030, 800, 910, 120, "How to play", violet),
    ):
        patch.add_frame(
            (x, y),
            width=width,
            height=height,
            label=label,
            color=color,
            font={"size": 16, "bold": True},
            fill_alpha=12,
            owner=1,
        )
    patch.add_text((20, 10), f"G16   /   {title}", font={"size": 28, "bold": True}, owner=1)
    patch.add_text((60, 660), "Run the clock at 4096 Hz.", font={"size": 16}, owner=1)
    patch.add_text((1550, 680), "Use Poke to focus the keyboard.", font={"size": 16}, owner=1)
    patch.add_text((1070, 820), controls, font={"size": 18, "bold": True}, owner=1)
    patch.add_text(
        (1070, 870),
        "Space starts or pauses.   Enter restarts.   Esc releases the keyboard.",
        font={"size": 17},
        owner=1,
    )


def tunnel(
    sheet: sdk.CircuitBuilder, label: str, at: sdk.Position, facing: sdk.Facing, bits: int = 1
) -> sdk.PortRef:
    net = sheet.add("Tunnel", at, label=label, bits=bits, facing=facing, props={"font": {"size": 11}})
    return net["io"]


def peripherals(project: sdk.Project, output: Path) -> dict[str, int]:
    # Register portable board-relative Wasm paths before importing the library's dependencies.
    with project.edit() as devices:
        sheet = devices.circuit(1)
        sheet.add_plugin(
            plugin_source("input", output), "keyboard", (1620, 540), props={"trigger": "falling"}
        )
        sheet.add_plugin(plugin_source("display", output), "framebuffer16", (1680, 190))
    parts = project.snapshot(1)["circuits"][0]["components"]
    return {c["plugin"]["tool"]: c["id"] for c in parts if "plugin" in c}


def build_board(project: sdk.Project, *, output: Path, image: Path, title: str, controls: str) -> None:
    devices = peripherals(project, output)
    imported = project.add_library(CORE, circuits=[CPU, IO])
    ids = {c["name"].split("::")[-1]: c["id"] for c in imported["circuits"] if not c["transitive"]}
    with project.edit() as edit:
        sheet = edit.circuit(1)
        annotate(edit.patch, title, controls)
        keyboard = sheet.component(devices["keyboard"])
        display = sheet.component(devices["framebuffer16"])
        cpu = sheet.add_subcircuit(ids[CPU], (470, 200), label=CPU)
        io = sheet.add_subcircuit(ids[IO], (990, 240), label=IO)

        rom = sheet.add(
            "ROM",
            (270, 240),
            label=image.name,
            bits=32,
            props={"address_bits": 16, "select_high": True},
        )
        sheet.write_rom(rom, address=0, mode="replace", words=load_hex(image, capacity=1 << 16))
        sheet.connect(tunnel(sheet, "PC", (100, 240), "east", 16), rom["addr"])
        sheet.connect(sheet.add("Constant", (180, 320), facing="north", value=1)[0], rom["sel"])
        pull = sheet.add("Pull Resistor", (300, 210), props={"pull": "0"})
        sheet.connect_net([rom["data"], cpu["INST"], pull[0]], trunk=sdk.via_y(240))

        for kind, y, label, name in (
            ("Clock", 520, "CPU clock", "CLK"),
            ("Button", 600, "RESET", "RST"),
        ):
            control = sheet.add(kind, (170, y), label=label, props={"label_facing": "west"})
            sheet.connect(control[0], tunnel(sheet, name, (230, y), "west"))
        # Approach RESET from the left, under each symbol title and clear of its descenders.
        for part in (cpu, io):
            sheet.update(part, {"font": {"size": 18, "bold": True}})
            reset = tunnel(sheet, "RST", sdk.place(x=part.x + 20, y=part.y - 50), "east")
            sheet.connect(
                reset,
                part["RESET"],
                route_mode="direct",
                corner="hv",
                waypoints=[sdk.place(x=part.x + 40, y=part.y - 10)],
            )
            clock = tunnel(sheet, "CLK", sdk.place(x=part["CLK"].x - 40, y=700), "east")
            sheet.connect(clock, part["CLK"], route_mode="direct", corner="hv")

        # Keep the forward instruction and memory buses visible. PC and RDATA return upstream.
        sheet.connect(cpu["ADDR"], io["ADDR"])
        sheet.connect(cpu["WDATA"], io["WDATA"])
        sheet.connect(cpu["WR"], io["WR"], waypoints=[sdk.via_x(850)], route_mode="direct")
        sheet.connect(tunnel(sheet, "RDATA", (440, 280), "east", 16), cpu["RDATA"])
        sheet.connect(io["RDATA"], tunnel(sheet, "RDATA", (1280, 260), "west", 16))

        # The keyboard samples on falling edges. Invert the same clock for the display.
        for net, port, name, bits, y, bend in (
            ("KEY_HELD", "held", "HELD", 8, 390, 1830),
            ("KEY", "channel", "KEY", 3, 450, 1850),
            ("KEY_DOWN", "pressed", "DOWN", 1, 510, 1850),
            ("KEY_VALID", "valid", "VALID", 1, 550, 1830),
        ):
            sheet.connect(
                keyboard[port],
                tunnel(sheet, name, (1860, y + 100), "west", bits),
                waypoints=[sdk.via_x(bend)],
                route_mode="direct",
            )
            sheet.connect(tunnel(sheet, name, (950, y), "east", bits), io[net])
        for net, port, name, y in (
            ("KEY_ACK", "read", "ACK", 500),
            ("KEY_CLEAR", "clear", "FLUSH", 540),
        ):
            sheet.connect(io[net], tunnel(sheet, name, (1280, y), "west"))
            sheet.connect(tunnel(sheet, name, (1590, y + 70), "east"), keyboard[port])
        sheet.connect(tunnel(sheet, "CLK", (1590, 530), "east"), keyboard["clock"])
        invert = sheet.add("NOT Gate", (1640, 190))
        sheet.connect(tunnel(sheet, "CLK", (1580, 160), "east"), invert["in0"])
        sheet.connect(invert["out"], display["clock"])
        for lane, port in enumerate(("x", "y", "color", "write", "clear", "present")):
            sheet.connect(
                io[port.upper()],
                display[port],
                waypoints=[sdk.via_x(1380 + 20 * lane)],
                route_mode="direct",
            )

        for part, name, source_x, target_x in (
            (cpu, "PC", 760, 150),
            (io, "DEBUG", 1280, 410),
            (cpu, "HALTED", 760, 680),
            (cpu, "FAULT", 760, 910),
        ):
            if name in ("PC", "DEBUG"):
                bits = 16
                status = sheet.add(
                    "Probe",
                    (target_x, 870),
                    label=name,
                    facing="west",
                    props={"radix": "hex", "label_facing": "north"},
                )
            else:
                bits = 1
                status = sheet.add("LED", (target_x, 870), label=name, props={"label_facing": "north"})
            sheet.connect(
                part[name], tunnel(sheet, name, sdk.place(x=source_x, y=part[name].y), "west", bits)
            )
            sheet.connect(tunnel(sheet, name, (target_x - 40, 870), "east", bits), status[0])


FINGERPRINTS = {
    "game": "b69d6c11dc560fcde4641fd148d0fa8723c11b107077a1dfc8068abf24538505",
    "ping-pong": "25d31613657cc3bad013a51eb562547a756d0797b10d7a602d03ef590b741784",
}


def verify_game(saved: sdk.Project, stem: str) -> None:
    circuits = saved.snapshot()["circuits"]
    parts = next(c["components"] for c in circuits if c["main"])
    keyboard = next(c["id"] for c in parts if "plugin" in c and c["plugin"]["tool"] == "keyboard")
    bus = next(c for c in parts if c.get("label") == IO)
    if "circuit_id" not in bus:
        raise ValueError("Expected the G16 memory and IO instance")
    memory = next(c for c in circuits if c["id"] == bus["circuit_id"])
    (ram,) = (c["id"] for c in memory["components"] if c["kind"] == "RAM")
    trace = Trace(saved, [
        {"kind": "Probe", "label": "PC"},
        {"kind": "Probe", "label": "DEBUG"},
        {"kind": "LED", "label": "HALTED"},
        {"kind": "LED", "label": "FAULT"},
    ])
    trace.pulse("RESET", 2)
    trace.advance(2048)
    for key in ("Space", "ArrowUp"):
        for pressed in (True, False):
            argument = json.dumps({"type": "key", "key": key, "pressed": pressed})
            result = trace.sim.plugin_action("key", argument, id=keyboard)
            if result["fault"] or not result["settled"] or result["state"]["diagnostics"]:
                raise ValueError(f"Failed input {key}")
            trace.advance(64 if pressed else 1024)
    trace.check(stem, FINGERPRINTS[stem], ram, [bus["id"]])


def verify_board(saved: sdk.Project, output: Path, image: Path, golden: Path | None) -> None:
    # build_checked already checks electrical errors and layout across all definitions.
    check = saved.check(scope="hierarchy")
    if check["diagnostics"]:
        raise ValueError(check["diagnostics"])
    layout = saved.metrics("main", labels="measured")["circuits"][0]["layout"]
    for key in ("crossing_points", "label_overlaps", "unrelated_wire_label_collisions"):
        if issues := layout.get(key):
            raise ValueError(f"{output.name} {key} {issues}")
    sources = saved.snapshot("main", fields=["plugin_sources", "libraries"])
    if sources["plugin_sources"] != [plugin_source(name, output) for name in ("input", "display")]:
        raise ValueError(sources["plugin_sources"])
    libraries = sources.get("circuit_libraries", [])
    if [lib["path"] for lib in libraries] != ["library/g16-core.lrs"]:
        raise ValueError(libraries)
    if golden is not None:
        verify_golden(saved, output.stem, directory=golden)
    else:
        verify_game(saved, output.stem)
    # Read the whole image, including instructions the trace never executes.
    words = load_hex(image, capacity=1 << 16)
    for address in range(0, len(words), 4096):
        block = words[address : address + 4096]
        rom = saved.simulation.memory_read(address, len(block), label=image.name)
        if (rom["address_bits"], rom["data_bits"], rom["words"]) != (16, 32, block):
            raise ValueError(f"{output.name} program ROM differs from {image.name} at block {address}")


def build_all(ctx: sdk.Context, check: bool, golden: Path | None) -> None:
    for stem, image, title, controls in (
        (
            "game",
            ASSETS / "snake.hex",
            "Snake",
            "Use the arrow keys to turn. Eat red food and avoid walls and your tail.",
        ),
        (
            "ping-pong",
            ASSETS / "ping-pong.hex",
            "Ping-Pong",
            "Use Up and Down for the left paddle, Z and X for the right. First to 7 wins.",
        ),
    ):
        output = EXAMPLES / f"{stem}.lrs"
        populate = partial(build_board, output=output, image=image, title=title, controls=controls)
        totals = build_checked(ctx.client, output, "main", populate, verify=check)
        print(stem, totals, flush=True)
        if check:
            with open_project(ctx.client, output) as saved:
                verify_board(saved, output, image, golden)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--verify", action="store_true", help="Build twice and simulate both games"
    )
    golden_option(parser)
    args = parser.parse_args()
    with host() as ctx:
        build_all(ctx, args.verify, args.golden_dir)


if __name__ == "__main__":
    main()
