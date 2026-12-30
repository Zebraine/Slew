"""Build four single-cycle RISC-V course boards with the Slew Python SDK.

Run with --verify to rebuild twice, replay the course workloads and check the
single-cycle benchmark. External traces enable detailed signal comparisons.
"""

from __future__ import annotations

import argparse
from collections import defaultdict
from collections.abc import Callable
from functools import partial
from pathlib import Path
from typing import cast

import common
from common import sdk

BOARDS = {
    "single-cycle": "◇单周期RISC-V",
    "instruction-coverage": "◇综合指令覆盖测试",
    "single-interrupt": "◇单周期+单级中断",
    "nested-interrupt": "◇单周期+多级中断",
}
OUTPUTS = {"PC": 32, "IR": 32, "RegWrite": 1, "RDin": 32, "MemWrite": 1, "MDin": 32, "LedData": 32}
CORE = common.LIBRARY / "course-core.lrs"


class Logic:
    """Wire a private block by signal name, with matching west/east symbol ports."""

    def __init__(
        self, edit: sdk.EditBatch, name: str, inputs: dict[str, int], outputs: dict[str, int], span: int = 0
    ):
        self.c = edit.add_circuit(name)
        self.c.set_visibility("private")
        self.nets: dict[str, list[sdk.PortRef]] = defaultdict(list)
        ports = []
        for output, fields in ((False, inputs), (True, outputs)):
            for i, (label, width) in enumerate(fields.items(), 1):
                pin = self.c.add(
                    "Pin",
                    ((span - 120 if output else 150), 50 + i * 100) if span else (0, 0),
                    label=label,
                    bits=width,
                    output=output,
                    facing="west" if output else "east",
                    props={"three_state": output},
                )
                self.nets[label].append(pin[0])
                ports.append(sdk.AppearancePort(pin, "east" if output else "west", 40 * i))
        self.c.set_appearance(
            width=220,
            height=40 * (max(len(inputs), len(outputs)) + 1),
            title=name,
            ports=ports,
            pin_labels=True,
            fill=(242, 250, 248),
            stroke=(25, 83, 79),
        )

    def bind(self, part: sdk.ComponentRef, **signals: str) -> None:
        for port, net in signals.items():
            self.nets[net].append(part[port])

    def part(self, kind: str, signals: dict[str, str], **props: object) -> None:
        self.bind(self.c.add(kind, (0, 0), props=cast(sdk.DocumentProperties, props)), **signals)

    def const(self, value: int, bits: int = 1) -> str:
        net = f"k{len(self.nets)}"
        self.nets[net].append(self.c.add("Constant", (0, 0), value=value, bits=bits)[0])
        return net

    def gate(self, op: str, out: str, *args: str, mask: int = 0, bits: int = 1) -> None:
        props = {} if op == "NOT" else {"inputs": len(args), "negation_mask": mask}
        signals = {f"in{i}": net for i, net in enumerate(args)}
        self.part(op + " Gate", {**signals, "out": out}, bits=bits, size="Narrow", **props)

    def compare(self, out: str, a: str, value: int, bits: int, predicate: str = "eq") -> None:
        self.part(
            "Comparator", {predicate: out, "a": a, "b": self.const(value, bits)}, bits=bits, signed=False
        )

    def mux(self, out: str, sel: str, low: str, high: str, bits: int = 32) -> None:
        self.part(
            "Multiplexer",
            {"out": out, "sel": sel, "in0": low, "in1": high},
            bits=bits,
            select_bits=1,
            enable=False,
        )

    def add(self, out: str, a: str, b: str, bits: int = 32) -> None:
        self.part("Adder", {"out": out, "a": a, "b": b, "cin": self.const(0)}, bits=bits)

    def field(self, out: str, *indices: int, bus: str = "IR") -> None:
        if indices == tuple(range(indices[0], indices[-1] + 1)):
            part = self.c.add_bit_slice((0, 0), input_bits=32, bits=len(indices), lsb=indices[0])
            self.bind(part, **{"in": bus, "out": out})
            return
        # Discontiguous fields still need a splitter to pack bits in increasing order.
        self.part(
            "Splitter",
            {"combined": bus, "split0": out},
            input_bits=32,
            fanout=1,
            mapping=[0 if i in indices else None for i in range(32)],
        )

    def pack(self, out: str, *fields: tuple[str, int]) -> None:
        slices = []
        offset = 0
        for name, width in fields:
            slices.append(sdk.BusSlice(offset, width, name))
            offset += width
        split = self.c.pack_bus((0, 0), width=offset, slices=slices)
        self.nets[out].append(split.combined)
        for name, _ in fields:
            self.nets[name].append(split.branches[name])

    def sign(self, out: str, src: str, bits: int) -> None:
        self.part("Bit Extender", {"out": out, "in": src}, in_width=bits, out_width=32, type="sign")

    def reg(
        self, q: str, d: str, enable: str, bits: int = 1, clock: str = "CLK", clear: str = "Reset"
    ) -> None:
        self.part(
            "Register",
            {
                "q": q,
                "d": d,
                "clk": clock,
                "clr": clear,
                "en": enable,
                "sel": self.const(1),
                "pre": self.const(0),
            },
            bits=bits,
            label=q,
            trigger="rising",
            select_high=True,
        )
        self.part("Pull Resistor", {"io": q}, pull="0")

    def route(self) -> None:
        nets = []
        for name, ends in self.nets.items():
            if len(ends) < 2:
                raise ValueError(f"Unbound signal {name}")
            nets.append(sdk.NetSpec(ends, style="wire", allow_reverse=True))
        self.c.layout(
            nets,
            config=sdk.LayoutConfig(
                column_gap=160,
                row_gap=70,
                connectivity="explicit",
                avoid_labels="estimated",
                single_fanout="nearby_or_flow",
            ),
        )
        self.c.route_nets(nets, order="optimized", avoid_labels="estimated")


def fields(edit: sdk.EditBatch) -> Logic:
    s = Logic(
        edit,
        "Instruction fields",
        {"IR": 32},
        {"Bit21": 1, "OP": 5, "Funct": 5, "rs1": 5, "rs2": 5, "rd": 5, "LUI": 1, "BGE": 1, "LH": 1},
    )
    s.field("Bit21", 21)
    s.field("OP", *range(2, 7))
    s.field("Funct", 12, 13, 14, 25, 30)
    for name, start in (("rs1", 15), ("rs2", 20), ("rd", 7)):
        s.field(name, *range(start, start + 5))
    s.field("opcode", *range(7))
    s.field("funct3", 12, 13, 14)
    s.compare("LUI", "opcode", 0x37, 7)
    s.compare("branch", "opcode", 0x63, 7)
    s.compare("ge", "funct3", 5, 3)
    s.gate("AND", "BGE", "branch", "ge")
    s.compare("LH", "funct3", 1, 3)
    return s


def immediate(edit: sdk.EditBatch) -> Logic:
    s = Logic(
        edit, "Immediate generator", {"IR": 32, "Store": 1, "JAL": 1}, {"Imm": 32, "Upper": 32, "Offset": 32}
    )
    s.field("I", *range(20, 32))
    s.field("S", *range(7, 12), *range(25, 32))
    s.mux("operand", "Store", "I", "S", 12)
    s.sign("Imm", "operand", 12)
    s.gate("AND", "Upper", "IR", s.const(0xFFFFF000, 32), bits=32)
    # Reassemble the two PC-relative formats low to high, including the
    # implicit zero bit, before sign extension.
    s.field("sign", 31)
    s.field("B10", *range(8, 12), *range(25, 31))
    s.field("B11", 7)
    s.pack("B", (s.const(0), 1), ("B10", 10), ("B11", 1), ("sign", 1))
    s.field("J10", *range(21, 31))
    s.field("J11", 20)
    s.field("J19", *range(12, 20))
    s.pack("J", (s.const(0), 1), ("J10", 10), ("J11", 1), ("J19", 8), ("sign", 1))
    s.sign("branch", "B", 13)
    s.sign("jump", "J", 21)
    s.mux("Offset", "JAL", "branch", "jump")
    return s


def branch(edit: sdk.EditBatch) -> Logic:
    s = Logic(
        edit,
        "Branch and jump",
        {
            "PC": 32,
            "Offset": 32,
            "ALU": 32,
            "EQ": 1,
            "GE": 1,
            "BEQ": 1,
            "BNE": 1,
            "BGE": 1,
            "JAL": 1,
            "JALR": 1,
        },
        {"PC4": 32, "Link": 1, "Next": 32},
    )
    s.gate("AND", "takeEQ", "BEQ", "EQ")
    s.gate("AND", "takeNE", "BNE", "EQ", mask=2)
    s.gate("AND", "takeGE", "BGE", "GE")
    s.gate("OR", "relative", "takeEQ", "takeNE", "takeGE", "JAL")
    s.gate("OR", "Link", "JAL", "JALR")
    s.add("PC4", "PC", s.const(4, 32))
    s.add("target", "PC", "Offset")
    s.gate("AND", "indirect", "ALU", s.const(0xFFFFFFFE, 32), bits=32)
    s.mux("direct", "relative", "PC4", "target")
    s.mux("Next", "JALR", "direct", "indirect")
    return s


def load_unit(edit: sdk.EditBatch) -> Logic:
    s = Logic(edit, "Load data", {"Word": 32, "Address": 32, "LH": 1}, {"Data": 32})
    s.field("high", 1, bus="Address")
    s.field("lo", *range(16), bus="Word")
    s.field("hi", *range(16, 32), bus="Word")
    s.mux("half", "high", "lo", "hi", 16)
    s.sign("signed", "half", 16)
    s.mux("Data", "LH", "Word", "signed")
    return s


def request_latch(edit: sdk.EditBatch, nested: bool) -> Logic:
    """Capture even a short request between clock edges, then sample it on CLK."""
    s = Logic(
        edit, "Request latch", {"Request": 1, "Ack": 1, "CLK": 1, "Reset": 1}, {"Lamp": 1, "Pending": 1}
    )
    if nested:
        # Keep the capture through URET and clear it during the following cycle.
        s.reg("AckPulse", "Ack", s.const(1))
    s.gate("OR", "clear", "Reset", "AckPulse" if nested else "Ack")
    s.reg("Capture", s.const(1), s.const(1), clock="Request", clear="clear")
    s.gate("OR", "Lamp", "Capture", "Pending")
    s.gate("AND", "hold", "Lamp", "Ack", mask=2)
    s.reg("Pending", "hold", s.const(1))
    return s


def priority(edit: sdk.EditBatch, nested: bool) -> Logic:
    """Rank waiting sources, masking priorities at or below an active handler."""
    inputs = {"P1": 1, "P2": 1, "P3": 1}
    if nested:
        inputs["Active"] = 2
    s = Logic(edit, "Priority encoder", inputs, {"Ready": 1, "Selected": 2, "Vector": 32})
    eligible = []
    for i in range(1, 4):
        if nested:
            s.compare(f"below{i}", "Active", i, 2, "lt")
            s.gate("AND", f"allow{i}", f"P{i}", f"below{i}")
        eligible.append(f"allow{i}" if nested else f"P{i}")
    s.gate("OR", "Ready", *eligible)
    # Fixed handler addresses are part of the ROM calling convention.
    # The nested firmware includes extra mask operations in its handlers.
    vectors = (0x30AC, 0x3158, 0x3204) if nested else (0x30AC, 0x3150, 0x31F4)
    for name, values, width in (("Vector", vectors, 32), ("Selected", (1, 2, 3), 2)):
        a, b, c = (s.const(value, width) for value in values)
        s.mux(name + "12", eligible[1], a, b, width)
        s.mux(name, eligible[2], name + "12", c, width)
    return s


def mask_control(edit: sdk.EditBatch, nested: bool) -> Logic:
    inputs = {"IR": 32, "System": 1, "UretOp": 1, "Ready": 1, "Run": 1, "CLK": 1, "Reset": 1}
    if nested:
        inputs["Depth"] = 2
    s = Logic(edit, "Interrupt mask", inputs, {"IE": 1, "Accept": 1, "Pop": 1, "ECALL": 1})
    # The course decoder distinguishes the two SYSTEM families by bit 21.
    # Only these exact instructions print/stop or return from an interrupt.
    s.compare("call", "IR", 0x73, 32)
    s.compare("uret", "IR", 0x00200073, 32)
    s.gate("AND", "ECALL", "System", "call")
    s.gate("AND", "Pop", "UretOp", "uret", "busy")
    if nested:
        s.compare("open", "IR", 0x0040E073, 32)
        s.compare("close", "IR", 0x0040F073, 32)
        s.bind(s.c.add_reduction_gate((0, 0), bits=2, op="or"), **{"in": "Depth", "out": "busy"})
        s.bind(s.c.add_reduction_gate((0, 0), bits=2, op="nand"), **{"in": "Depth", "out": "space"})
        s.gate("AND", "Accept", "Ready", "IE", "Run", "space", "Pop", "close", mask=0b110000)
        s.gate("OR", "mask", "Disabled", "Accept", "close")
        s.gate("AND", "nextMask", "mask", "Pop", "open", mask=0b110)
        s.reg("Disabled", "nextMask", "Run")
        s.gate("NOT", "IE", "Disabled")
    else:
        s.gate("NOT", "IE", "busy")
        s.gate("AND", "Accept", "Ready", "IE", "Run")
        s.gate("OR", "entered", "busy", "Accept")
        s.gate("AND", "stay", "entered", "Pop", mask=2)
        s.reg("busy", "stay", "Run")
    return s


# Long routes use named buses at frame edges. Local wiring stays visible, in
# particular the field, operand, load, writeback and interrupt signal paths.
WIDTH = {
    "Active": 2,
    "Depth": 2,
    "Selected": 2,
    "Vector": 32,
    "EPC": 32,
    "EPC2": 32,
    "EPC3": 32,
    "Prev1": 2,
    "Prev2": 2,
    "Prev3": 2,
    **OUTPUTS,
    "Next": 32,
    "Resume": 32,
    "Imm": 32,
    "Upper": 32,
    "Offset": 32,
    "R1": 32,
    "ALU": 32,
    "PC4": 32,
    "ALUop": 4,
    "rs1": 5,
    "rs2": 5,
    "rd": 5,
}


class Board:
    def __init__(self, edit: sdk.EditBatch, ids: dict[str, int], sheet: sdk.CircuitBuilder | None = None):
        self.edit = edit
        self.c = sheet or edit.circuit(1)
        self.ids = ids
        self.wires: list[sdk.NetSpec] = []
        self.clearance: list[sdk.KeepoutRect] = []

    def route(self) -> None:
        self.c.route_nets(self.wires, order="optimized", avoid_labels="estimated", keepouts=self.clearance)

    def frame(self, x: int, y: int, w: int, h: int, name: str, color: str) -> None:
        self.edit.patch.add_frame(
            (x, y),
            width=w,
            height=h,
            label=name,
            color=color,
            fill_alpha=13,
            font={"bold": True, "size": 20},
            owner=self.c.selector,
        )

    def note(self, x: int, y: int, text: str) -> None:
        self.edit.patch.add_text(
            (x, y), text, color=(64, 91, 118), font={"size": 15, "bold": True}, owner=self.c.selector
        )

    def unit(self, name: str, x: int, y: int) -> sdk.ComponentRef:
        return self.c.add_subcircuit(self.ids[name], (x, y))

    def wire(self, *ports: sdk.PortRef) -> None:
        self.wires.append(sdk.NetSpec(ports, style="wire", allow_reverse=True))

    def bus(self, name: str, x: int, y: int, facing: sdk.Facing = "east") -> sdk.PortRef:
        return self.c.add("Tunnel", (x, y), bits=WIDTH.get(name, 1), label=name, facing=facing)[0]

    def send(self, out: sdk.PortRef, name: str, x: int, y: int, *other: sdk.PortRef) -> None:
        self.wire(out, self.bus(name, x, y, "west"), *other)

    def const(self, x: int, y: int, value: int, bits: int = 1, facing: sdk.Facing = "east") -> sdk.PortRef:
        return self.c.add("Constant", (x, y), bits=bits, value=value, facing=facing)[0]

    def pull(self, x: int, y: int) -> sdk.PortRef:
        return self.c.add("Pull Resistor", (x, y), facing="west", props={"pull": "0"})[0]

    def mux(self, x: int, y: int, select: str, a: sdk.PortRef, b: sdk.PortRef, bits: int = 32) -> sdk.PortRef:
        part = self.c.add("Multiplexer", (x, y), bits=bits, props={"select_bits": 1, "enable": False})
        self.wire(a, part["in0"])
        self.wire(b, part["in1"])
        self.wire(self.bus(select, x - 20, y + 60), part["sel"])
        return part["out"]

    def register(
        self, x: int, y: int, label: str, enable: str, data: sdk.PortRef, bits: int = 32
    ) -> sdk.ComponentRef:
        r = self.c.add(
            "Register", (x, y), bits=bits, label=label, props={"trigger": "rising", "select_high": True}
        )
        self.wire(data, r["d"])
        self.wire(self.const(x - 80, y - 40, 1), r["sel"])
        self.wire(self.const(x + 60, y - 60, 0, facing="west"), r["pre"])
        self.wire(self.bus(enable, x - 90, y + 50), r["en"])
        self.wire(self.bus("CLK", x - 40, y + 100), r["clk"])
        self.wire(self.bus("Reset", x + 30, y + 100, "west"), r["clr"])
        return r

    def address(self, x: int, y: int, bus: str) -> sdk.PortRef:
        # 1K words, addressed by byte address bits 11..2.
        part = self.c.add_bit_slice((x + 20, y), input_bits=32, bits=10, lsb=2)
        self.wire(self.bus(bus, x - 50, y), part["in"])
        return part["out"]


def panel(
    edit: sdk.EditBatch,
    ids: dict[str, int],
    name: str,
    inputs: dict[str, int],
    outputs: dict[str, int],
    span: int,
) -> Board:
    """Place the interface pins in two banks flanking a manually arranged sheet."""
    unit = Logic(edit, name, inputs, outputs, span)
    b = Board(edit, ids, unit.c)
    for i, net in enumerate(inputs):
        b.send(unit.nets[net][0], net, 220, 150 + 100 * i)
    for i, net in enumerate(outputs):
        b.wire(b.bus(net, span - 180, 150 + 100 * i), unit.nets[net][0])
    return b


def trap_stack(edit: sdk.EditBatch) -> Board:
    """Three nested handlers. EPC and the interrupted priority move together."""
    b = panel(
        edit,
        {},
        "Return stack",
        {"Resume": 32, "Selected": 2, "Push": 1, "Pop": 1, "CLK": 1, "Reset": 1},
        {"EPC": 32, "Active": 2, "Depth": 2},
        1950,
    )
    b.frame(360, 60, 640, 1100, "Return addresses and depth", "#2865AF")
    b.frame(1040, 60, 580, 1100, "Current and saved priorities", "#7655B0")
    change = b.c.add("OR Gate", (550, 180), props={"inputs": 2, "size": "Narrow"})
    b.wire(b.bus("Push", 460, 160), change["in0"])
    b.wire(b.bus("Pop", 460, 200), change["in1"])
    b.send(change["out"], "Shift", 640, 180)
    delta = b.mux(520, 320, "Push", b.const(450, 300, 3, 2), b.const(450, 340, 1, 2), 2)
    add = b.c.add("Adder", (670, 310), bits=2)
    b.wire(b.bus("Depth", 590, 260), add["a"])
    b.wire(delta, add["b"])
    b.wire(b.const(650, 260, 0, facing="south"), add["cin"])
    depth = b.register(810, 310, "Depth", "Shift", add["out"], 2)
    b.send(depth["q"], "Depth", 880, 310, b.pull(860, 360))

    for x, first, width, incoming, lanes in (
        (560, 550, 32, "Resume", ("EPC", "EPC2", "EPC3")),
        (1240, 330, 2, "Selected", ("Active", "Prev1", "Prev2", "Prev3")),
    ):
        for i, name in enumerate(lanes):
            y = first + i * 220
            pop = (
                b.bus(lanes[i + 1], x - 80, y - 30)
                if i + 1 < len(lanes)
                else b.const(x - 80, y - 30, 0, width)
            )
            data = b.mux(x, y, "Push", pop, b.bus(incoming, x - 80, y + 20), width)
            reg = b.register(x + 220, y, name, "Shift", data, width)
            b.send(reg["q"], name, x + 300, y, b.pull(x + 260, y + 50))
            incoming = name
    return b


def interrupt_control(edit: sdk.EditBatch, ids: dict[str, int], nested: bool) -> Board:
    status = {"IE": 1, "Active": 2, "EPC": 32, "Accept": 1}
    if nested:
        status["Depth"] = 2
    b = panel(
        edit,
        ids,
        "Interrupt control",
        {
            "IR1": 1,
            "IR2": 1,
            "IR3": 1,
            "CLK": 1,
            "Reset": 1,
            "Run": 1,
            "IR": 32,
            "System": 1,
            "UretOp": 1,
            "Resume": 32,
        },
        {"W1": 1, "W2": 1, "W3": 1, **status, "ECALL": 1, "Next": 32},
        2680,
    )
    b.frame(360, 60, 790, 1070, "Request capture and acknowledgement", "#2865AF")
    b.frame(1190, 60, 540, 1070, "Priority and interrupt enable", "#097C75")
    b.frame(1770, 60, 600, 1070, "Context and return path", "#7655B0")
    for i in range(1, 4):
        y = 180 + (i - 1) * 320
        match = b.c.add("Comparator", (570, y + 70), bits=2, props={"signed": False})
        b.wire(b.bus("Active", 490, y + 60), match["a"])
        b.wire(b.const(490, y + 110, i, 2), match["b"])
        ack = b.c.add("AND Gate", (670, y + 80), props={"inputs": 2, "size": "Narrow"})
        b.wire(match["eq"], ack["in0"])
        b.wire(b.bus("Pop", 610, y + 150), ack["in1"])
        latch = b.c.add_subcircuit(ids["Request latch"], (780, y), label=f"Source {i}")
        b.wire(b.bus(f"IR{i}", 730, y + 40), latch["Request"])
        b.wire(ack["out"], latch["Ack"])
        b.wire(b.bus("CLK", 750, y + 120), latch["CLK"])
        b.wire(b.bus("Reset", 730, y + 160), latch["Reset"])
        b.send(latch["Lamp"], f"W{i}", 1060, y + 40)
        b.send(latch["Pending"], f"P{i}", 1060, y + 80)

    def unit(title: str, x: int, y: int, inputs: list[str], outputs: list[str]) -> None:
        part = b.unit(title, x, y)
        for i, name in enumerate(inputs, 1):
            source = "Accept" if name == "Push" else name
            b.wire(b.bus(source, x - 50, y + i * 40), part[name])
        for i, name in enumerate(outputs, 1):
            b.send(part[name], name, x + 260, y + i * 40)

    unit(
        "Priority encoder",
        1350,
        200,
        ["P1", "P2", "P3"] + (["Active"] if nested else []),
        ["Ready", "Selected", "Vector"],
    )
    unit(
        "Interrupt mask",
        1350,
        610,
        ["IR", "System", "UretOp", "Ready", "Run", "CLK", "Reset"] + (["Depth"] if nested else []),
        ["IE", "Accept", "Pop", "ECALL"],
    )
    if nested:
        unit(
            "Return stack",
            1950,
            240,
            ["Resume", "Selected", "Push", "Pop", "CLK", "Reset"],
            ["EPC", "Active", "Depth"],
        )
    else:
        for y, signal, src, width in ((200, "Active", "Selected", 2), (460, "EPC", "Resume", 32)):
            reg = b.register(2090, y, signal, "Accept", b.bus(src, 1930, y), width)
            b.send(reg["q"], signal, 2180, y, b.pull(2140, y + 50))

    ret = b.mux(2030, 810, "Pop", b.bus("Resume", 1950, 780), b.bus("EPC", 1950, 840))
    npc = b.mux(2200, 910, "Accept", ret, b.bus("Vector", 2080, 940))
    b.send(npc, "Next", 2260, 910)
    return b


def fetch(b: Board, rom_path: Path, probe: sdk.ComponentRef) -> None:
    b.frame(40, 60, 420, 980, "01   Fetch", "#2865AF")
    pc = b.register(250, 190, "PC", "Run", b.bus("Next", 150, 190))
    b.send(pc["q"], "PC", 340, 190, b.pull(290, 240))
    rom = b.c.add(
        "ROM", (380, 420), bits=32, label="Program", props={"address_bits": 10, "select_high": True}
    )
    b.c.write_rom(rom, address=0, hex_path=rom_path, mode="replace")
    b.wire(b.address(170, 420, "PC"), rom["addr"])
    b.wire(b.const(290, 510, 1, facing="north"), rom["sel"])
    b.send(rom["data"], "IR", 370, 520, b.pull(370, 570), probe["instruction"])
    b.c.add_callout((120, 350), dx=50, dy=50, label="Word address", color="#2865AF")
    b.note(250, 730, "Clock and run controls")
    for y, label, name in ((800, "", "CLK"), (890, "复位", "Reset"), (980, "继续运行", "Go")):
        control = b.c.add(
            "Button" if label else "Clock", (180, y), label=label, props={"label_facing": "north"}
        )
        b.send(control[0], name, 300, y)


def decode(b: Board, interrupts: bool, controller: sdk.CircuitSnapshot) -> None:
    b.frame(500, 60, 860, 980, "02   Decode and registers", "#097C75")
    fields = b.unit("Instruction fields", 600, 120)
    b.wire(b.bus("IR", 570, 160), fields["IR"])
    ctrl = b.unit("◆单周期硬布线控制器", 960, 120)
    # Port 6 on the course package is the unlabeled IR[21] input.
    for source, port, width in (("Bit21", 6, 1), ("OP", 8, 5), ("Funct", 11, 5)):
        b.wire(fields[source], ctrl.bind_port(controller, index=port, direction="input", width=width))
    for i, name in enumerate(("rs1", "rs2", "rd", "LUI", "BGE", "LH")):
        b.send(fields[name], name, 860, 280 + i * 40)
    for i, (port, name) in enumerate(
        (
            (0, "System" if interrupts else "ECALL"),
            (1, "Load"),
            (2, "ALUop"),
            (3, "JALR"),
            (4, "UseImm"),
            (5, "JAL"),
            (7, "Store"),
            (9, "RegWrite"),
            (10, "BEQ"),
            (12, "BNE"),
            (13, "MemWrite"),
        )
    ):
        b.send(ctrl[port], name, 1260, 160 + i * 40)
    if interrupts:
        b.send(ctrl[14], "UretOp", 1260, 600)

    imm = b.unit("Immediate generator", 630, 580)
    for i, (src, dst) in enumerate(zip(("IR", "Store", "JAL"), ("Imm", "Upper", "Offset"), strict=True)):
        y = 620 + i * 40
        b.wire(b.bus(src, 600, y), imm[src])
        b.send(imm[dst], dst, 880, y)

    # ECALL uses a7 (service number) and a0 (display data).
    regs = b.unit("◆Regifile", 980, 730)
    for port, name, number, y in ((0, "rs1", 17, 800), (6, "rs2", 10, 940)):
        addr = b.mux(800, y, "ECALL", b.bus(name, 700, y - 30), b.const(700, y + 30, number, 5), 5)
        b.wire(addr, regs[port])
    b.wire(b.bus("RDin", 930, 810), regs[2])
    b.wire(b.bus("rd", 930, 850), regs[3])
    b.wire(b.bus("RegWrite", 1110, 690), regs[5])
    b.wire(b.bus("CLK", 1110, 990), regs[7])
    b.send(regs[1], "R1", 1270, 770)
    b.send(regs[4], "MDin", 1270, 810)


def execute(b: Board, interrupts: bool) -> None:
    b.frame(1400, 60, 600, 980, "03   Execute", "#7655B0")
    alu = b.unit("◆ALU", 1620, 160)
    lhs = b.mux(1570, 170, "LUI", b.bus("R1", 1510, 140), b.const(1510, 190, 0, 32))
    rhs = b.mux(1550, 320, "UseImm", b.bus("MDin", 1480, 300), b.bus("Imm", 1480, 340))
    b.wire(lhs, alu[4])
    b.wire(rhs, alu[6])
    b.wire(b.bus("ALUop", 1750, 120), alu[7])
    for port, name, y in ((1, "GE", 240), (2, "ALU", 280), (5, "EQ", 360)):
        b.send(alu[port], name, 1920, y)

    b.note(1700, 460, "Branch conditions and next PC")
    branch = b.unit("Branch and jump", 1570, 520)
    for i, net in enumerate(("PC", "Offset", "ALU", "EQ", "GE", "BEQ", "BNE", "BGE", "JAL", "JALR")):
        b.wire(b.bus(net, 1510, 560 + i * 40), branch[net])
    b.send(branch["PC4"], "PC4", 1850, 560)
    b.send(branch["Link"], "Link", 1850, 600)
    b.send(branch["Next"], "Resume" if interrupts else "Next", 1850, 640)


def memory(b: Board) -> None:
    b.frame(2040, 60, 530, 980, "04   Memory and writeback", "#A35A18")
    ram = b.c.add(
        "RAM",
        (2410, 190),
        bits=32,
        props={
            "address_bits": 10,
            "interface": "separate",
            "select_high": True,
            "simple": False,
        },
    )
    b.wire(b.address(2200, 190, "ALU"), ram["addr"])
    b.wire(b.bus("MDin", 2150, 240), ram["in"])
    b.wire(b.bus("MemWrite", 2250, 310), ram["str"])
    b.wire(b.const(2320, 290, 1, facing="north"), ram["sel"])
    b.wire(b.bus("CLK", 2370, 310, "west"), ram["clk"])
    b.wire(b.const(2450, 260, 0, facing="west"), ram["clr"])

    load = b.unit("Load data", 2220, 420)
    b.wire(ram["data"], b.pull(2450, 190), load["Word"])
    b.wire(b.bus("ALU", 2160, 500), load["Address"])
    b.wire(b.bus("LH", 2160, 540), load["LH"])
    b.note(2200, 650, "ALU result   /   load   /   link")
    exe = b.mux(2240, 740, "LUI", b.bus("ALU", 2160, 720), b.bus("Upper", 2160, 760))
    wb = b.mux(2360, 820, "Load", exe, load["Data"])
    write = b.mux(2470, 900, "Link", wb, b.bus("PC4", 2280, 930))
    b.send(write, "RDin", 2500, 900)


def outputs(b: Board) -> None:
    b.frame(2610, 60, 320, 980, "05   Outputs", "#285A83")
    for i, (name, width) in enumerate(OUTPUTS.items()):
        y = 180 + i * 130
        pin = b.c.add(
            "Pin",
            (2760, y),
            bits=width,
            label=name,
            output=True,
            facing="west",
            props={"label_facing": "north", "three_state": True},
        )
        b.wire(b.bus(name, 2720, y), pin[0])


def counters(b: Board) -> None:
    b.frame(40, 1090, 660, 540, "Execution counters", "#2865AF")
    add = b.c.add("Adder", (240, 1240), bits=16)
    cycles = b.register(440, 1240, "执行周期", "Run", add["out"], 16)
    # Let the preset wire turn outside the cycle register caption.
    b.clearance.append(((390, 1190), (460, 1210)))
    b.wire(b.const(220, 1180, 0, facing="south"), add["cin"])
    b.wire(b.const(160, 1250, 1, 16), add["b"])
    total = b.c.add("Probe", (550, 1240), facing="west", label="Cycles", props={"radix": "unsigned"})
    b.wire(cycles["q"], b.pull(470, 1290), add["a"], total[0])

    # The laboratory clock monitor counts raw rising edges up to the limit.
    # It is independent of the processor's Run and Reset signals.
    counter = b.c.add(
        "Counter",
        (250, 1490),
        bits=13,
        props={
            "counter_max": 8191,
            "counter_overflow": "stay",
            "counter_old": True,
            "trigger": "rising",
        },
    )
    b.wire(b.bus("CLK", 170, 1560), counter["clk"])
    b.wire(b.const(160, 1480, 0), counter["load"])
    b.wire(b.const(160, 1440, 0, 13), counter["d"])
    b.wire(b.const(240, 1410, 0, facing="south"), counter["pre"])
    b.wire(b.const(240, 1570, 0, facing="north"), counter["clr"])
    limit = b.c.add("Comparator", (440, 1500), bits=13, props={"signed": False})
    b.wire(counter["q"], limit["a"])
    b.wire(limit["lt"], counter["count"])
    probe = b.c.add("Probe", (550, 1550), facing="west", label="Limit", props={"radix": "unsigned"})
    b.wire(b.const(330, 1550, 12, 13), limit["b"], probe[0])


def display(b: Board, interrupts: bool) -> None:
    b.frame(
        1980 if interrupts else 1440,
        1090,
        950 if interrupts else 1490,
        540,
        "ECALL and LED display",
        "#097C75",
    )
    x = 2020 if interrupts else 1690
    # Service 34 displays a0. Other calls hold the PC until Continue.
    service = b.c.add("Comparator", (x + 180, 1240), bits=32, props={"signed": False})
    b.wire(b.bus("R1", x + 80, 1220), service["a"])
    b.wire(b.const(x + 80, 1280, 34, 32), service["b"])
    show = b.c.add("AND Gate", (x + 360, 1240), props={"inputs": 2, "size": "Narrow"})
    run = b.c.add("OR Gate", (x + 360, 1470), props={"inputs": 3, "size": "Narrow", "negation_mask": 2})
    b.wire(service["eq"], show["in0"], run["in0"])
    b.wire(b.bus("ECALL", x + 100, 1360), show["in1"], run["in1"])
    b.wire(b.bus("Go", x + 100, 1510), run["in2"])
    b.send(run["out"], "Run", x + 400, 1470)
    b.send(show["out"], "Show", x + 400, 1240)
    b.note(x + 220, 1580, "a7 = 34 displays a0. Other calls wait for Go.")

    reg = b.register(2690, 1240, "LED锁存", "Show", b.bus("MDin", 2590, 1240))
    b.send(reg["q"], "LedData", 2790, 1240, b.pull(2730, 1290))
    display = b.c.add_hex_display((2600, 1450), digits=8, show_dp=False)
    b.wire(b.bus("LedData", 2600, 1500, "north"), display["value"])
    b.c.add_callout((2760, 1570), dx=0, dy=-80, label="Latched a0", color="#097C75")


def requests(b: Board, interrupts: bool) -> None:
    b.frame(
        740,
        1090,
        1200 if interrupts else 660,
        540,
        "Interrupt controller" if interrupts else "External requests",
        "#7655B0",
    )
    for i in range(1, 4):
        y = 1110 + i * 140
        pin = b.c.add(
            "Pin",
            (860, y - 30),
            label=f"IR{i}",
            facing="east",
            props={"label_facing": "west", "three_state": False},
        )
        button = b.c.add("Button", (860, y + 30), label=str(i), props={"label_facing": "center"})
        gate = b.c.add("OR Gate", (980, y), props={"inputs": 2, "size": "Narrow"})
        b.wire(pin[0], gate["in0"])
        b.wire(button[0], gate["in1"])
        led = b.c.add("LED", (1160 if interrupts else 1250, y), facing="west", label=f"IR{i}")
        if interrupts:
            b.send(gate["out"], f"IR{i}", 1020, y)
            b.wire(b.bus(f"W{i}", 1130, y), led[0])
        else:
            b.wire(gate["out"], led[0])
    if not interrupts:
        b.note(1070, 1160, "Input monitor only")
        return

    nested = "Return stack" in b.ids
    b.note(1740, 1170, "Nested priority   3 > 2 > 1" if nested else "Single level   3 > 2 > 1")
    ctrl = b.unit("Interrupt control", 1330, 1150)
    for i, name in enumerate(
        ("IR1", "IR2", "IR3", "CLK", "Reset", "Run", "IR", "System", "UretOp", "Resume")
    ):
        b.wire(b.bus(name, 1290, 1190 + 40 * i), ctrl[name])
    for i in range(1, 4):
        b.send(ctrl[f"W{i}"], f"W{i}", 1590, 1150 + i * 40)
    status = ["IE", "Active", "EPC", "Accept"]
    if nested:
        status.append("Depth")
    for i, name in enumerate(status):
        probe = b.c.add(
            "Probe",
            (1750, 1260 + i * 80),
            label=f"IRQ.{name}",
            facing="west",
            props={"radix": "hex" if name == "EPC" else "unsigned"},
        )
        b.wire(ctrl[name], probe[0])
    b.send(ctrl["ECALL"], "ECALL", 1590, 1310 + 40 * len(status))
    b.send(ctrl["Next"], "Next", 1590, 1350 + 40 * len(status))


def populate(project: sdk.Project, output: Path) -> None:
    stem = output.stem
    interrupts = stem.endswith("-interrupt")
    ids = common.import_library(project, CORE)
    (controller,) = project.snapshot(ids["◆单周期硬布线控制器"], fields=["interface_ports"])["circuits"]
    policy = common.local_policy()
    blocks: list[Callable[[sdk.EditBatch], Logic | Board]] = [fields, immediate, branch, load_unit]
    if interrupts:
        nested = stem == "nested-interrupt"
        blocks.extend(partial(fn, nested=nested) for fn in (request_latch, priority, mask_control))
        if nested:
            blocks.append(trap_stack)
        blocks.append(partial(interrupt_control, ids=ids, nested=nested))
    for build in blocks:
        with project.edit(policy=policy) as edit:
            logic = build(edit)
            logic.route()
        added = edit.change(logic.c)
        if added["op"] != "add_circuit":
            raise ValueError(added)
        ids[added["name"]] = added["id"]

    # Keep devices in a separate batch to preserve existing seeded component IDs.
    with project.edit() as devices:
        probe = devices.circuit(1).add_plugin(
            common.plugin_source(project.client, "course", output), "riscv-probe", (250, 630)
        )
    created = devices.change(probe)
    if created["op"] != "add_plugin":
        raise ValueError(created)
    with project.edit(policy=policy) as edit:
        b = Board(edit, ids)
        fetch(b, common.ASSETS / f"course/{stem}.hex", b.c.component(created["id"]))
        decode(b, interrupts, controller)
        execute(b, interrupts)
        memory(b)
        outputs(b)
        counters(b)
        requests(b, interrupts)
        display(b, interrupts)
        b.route()


def benchmark(project: sdk.Project) -> None:
    """Match slew-bench's CPU trace after a reset pulse with no clock edge."""
    sim = project.simulation
    sim.open()
    for value in (1, 0):
        pulse = sim.set_input(value, kind="Button", label="复位")
        if not pulse["settled"] or pulse["fault"] or pulse["state"]["diagnostics"]:
            raise ValueError("Failed benchmark reset")
    watch: list[sdk.SignalTarget] = [{"kind": "Pin", "label": name} for name in OUTPUTS]
    run = sim.run(128, watch=watch, sample_every=1)
    rows = run.get("trace", [])
    if run["fault"] or run["diagnostics"] or len(rows) != 128 or not all(row["settled"] for row in rows):
        raise ValueError("Incomplete benchmark trace")
    # FNV-1a over width and then one byte per four-state bit, LSB first.
    digest = 0xCBF29CE484222325
    for row in rows:
        for value in row["values"]:
            for byte in (len(value), *("01XE".index(bit) for bit in reversed(value))):
                digest = ((digest ^ byte) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    if digest != 0x73171884C0465AAD:
        raise ValueError(f"Changed single-cycle benchmark digest {digest:016x}")
    print(f"single-cycle matched 128-tick benchmark {digest:016x}")


# Original request lamps and probes (limit, cycles). Resolve IDs after reopening.
BASE_PANEL = ((313, 386, 352), (60, 100))
PANELS = {
    "single-interrupt": ((29, 60, 69), (16, 24)),
    "nested-interrupt": ((48, 22, 53), (61, 18)),
}


def targets(project: sdk.Project, stem: str) -> dict[int, sdk.SignalTarget]:
    circuits = project.snapshot()["circuits"]
    main = next(c for c in circuits if c["main"])
    leds, probes = PANELS.get(stem, BASE_PANEL)
    mapping: dict[int, sdk.SignalTarget] = {}

    def find(sheet: sdk.CircuitSnapshot, kind: str, label: str) -> int:
        (part,) = (c for c in sheet["components"] if c["kind"] == kind and c.get("label") == label)
        return part["id"]

    for i, old in enumerate(leds, 1):
        mapping[old] = {"id": find(main, "LED", f"IR{i}")}
    for old, label in zip(probes, ("Limit", "Cycles"), strict=True):
        mapping[old] = {"id": find(main, "Probe", label)}
    if stem in PANELS:
        # Original controller state was on the main sheet. Follow the new
        # instance path to compare every register, including the saved contexts.
        nested = stem == "nested-interrupt"
        by_name = {c["name"]: c for c in circuits}
        irq = by_name["Interrupt control"]
        latch = by_name["Request latch"]
        (controller,) = (c["id"] for c in main["components"] if c.get("circuit_id") == irq["id"])
        captures = (
            ((476, 489, 509), (527, 540, 560), (578, 591, 611))
            if nested
            else ((447, 467), (489, 509), (531, 551))
        )
        names = ("AckPulse", "Capture", "Pending") if nested else ("Capture", "Pending")
        for i, source in enumerate(captures, 1):
            request = find(irq, "Subcircuit", f"Source {i}")
            for old, label in zip(source, names, strict=True):
                mapping[old] = {"id": find(latch, "Register", label), "path": [controller, request]}
        mask = by_name["Interrupt mask"]
        (mask_id,) = (c["id"] for c in irq["components"] if c.get("circuit_id") == mask["id"])
        old, label = (696, "Disabled") if nested else (588, "busy")
        mapping[old] = {"id": find(mask, "Register", label), "path": [controller, mask_id]}
        registers = {} if nested else {629: "Active", 638: "EPC"}
        for old, label in registers.items():
            mapping[old] = {"id": find(irq, "Register", label), "path": [controller]}
        if nested:
            stack = by_name["Return stack"]
            (instance,) = (c["id"] for c in irq["components"] if c.get("circuit_id") == stack["id"])
            for old, label in {
                746: "Active",
                761: "EPC",
                775: "Prev1",
                789: "EPC2",
                803: "Prev2",
                817: "EPC3",
                831: "Prev3",
                854: "Depth",
            }.items():
                mapping[old] = {"id": find(stack, "Register", label), "path": [controller, instance]}
    return mapping


FINGERPRINTS = {
    "single-cycle": "6c3dd4a9c150adff230561bbd002342296cbbec159a5c809b086a8a3d7093127",
    "instruction-coverage": "6ef6a9cf1e4f401d2c43b931eab7d531b5e81c314dc8782d8c6426da16195bbb",
    "single-interrupt": "1e3eaf19339d1ef5952a22dbfdc95e01228e90c3e064c9149263707a99b2a770",
    "nested-interrupt": "cfdcfefc16b8d0c734e90c76465fd4d53a759cd20eda3c15c4c3d21017a365ce",
}


def verify_fingerprint(project: sdk.Project, stem: str) -> None:
    # Match the full recording: sorted main channels, then the anonymous
    # lamps, probes and controller registers in their original ID order.
    main = next(c for c in project.snapshot()["circuits"] if c["main"])
    anonymous = targets(project, stem)
    mapped = {t["id"] for t in anonymous.values() if not t.get("path")}
    kinds = {
        "Button", "Clock", "Counter", "Hex Digit Display", "Pin", "Plugin component", "Probe", "RAM", "Register"
    }
    watch: list[sdk.SignalTarget] = []
    for c in sorted(main["components"], key=lambda p: (p["kind"], p.get("label", ""))):
        if c["kind"] in kinds and c["id"] not in mapped:
            watch.extend({"id": c["id"], "port": i} for i in range(7 if c["kind"] == "RAM" else 1))
    watch.extend({**target, "port": 0} for _, target in sorted(anonymous.items()))
    trace = common.Trace(project, watch)
    trace.pulse("复位", 0)
    trace.advance(1024)
    if stem in PANELS:
        trace.pulse("继续运行")
        for button in ("1", "2", "3"):
            trace.pulse(button)
            trace.advance(140)
        trace.advance(1024)
    (ram,) = (c["id"] for c in main["components"] if c["kind"] == "RAM")
    trace.check(stem, FINGERPRINTS[stem], ram)


def verify(client: sdk.Client, output: Path, golden: Path | None) -> None:
    with common.open_project(client, output) as project:
        if golden is not None:
            common.verify_golden(project, output.stem, targets=targets(project, output.stem), directory=golden)
        else:
            verify_fingerprint(project, output.stem)
        common.check_course_digits(project)
    if output.stem == "single-cycle":
        with common.open_project(client, output) as project:
            benchmark(project)


def build_all(ctx: sdk.Context, check: bool, golden: Path | None) -> None:
    for stem, title in BOARDS.items():
        output = common.EXAMPLES / f"{stem}.lrs"
        totals = common.build_checked(
            ctx.client,
            output,
            title,
            partial(populate, output=output),
            verify=check,
            modules=("course",),
            libraries=(CORE.name,),
            display="LedData",
        )
        print(f"{output.name}  {totals['circuits']} circuits, {totals['components']} components")
        if check:
            verify(ctx.client, output, golden)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--verify", action="store_true", help="Compare two builds and replay the course workloads"
    )
    common.golden_option(parser)
    args = parser.parse_args()
    with common.host() as ctx:
        build_all(ctx, args.verify, args.golden_dir)


if __name__ == "__main__":
    main()
