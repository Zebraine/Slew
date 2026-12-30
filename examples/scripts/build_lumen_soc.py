"""Build LumenSoC, a single-cycle RV32IM board with a live LumenOS console."""

from __future__ import annotations

import argparse
import itertools
from collections.abc import Sequence
from functools import partial
from pathlib import Path
from typing import cast

from common import (
    ASSETS,
    EXAMPLES,
    MANAGED,
    build_checked,
    host,
    plugin_source,
    sdk,
)

PROJECT = EXAMPLES / "lumen_soc.lrs"
FIRMWARE = ASSETS / "lumenos.hex"
ROM_WORDS = 1 << 16
PACKAGE_WIDTH = 200

Net = str | int
Pin = tuple[int, int, Net, int]


class Sheet:
    """Place components now and defer wiring until the host reports exact terminal positions."""

    def __init__(self, patch: sdk.PatchBuilder, circuit: sdk.Owner):
        # Generated component aliases affect persistent IDs. Place unaliased parts with PatchBuilder.
        self.patch = patch
        self.circuit = circuit
        self.connections: list[tuple[str, Sequence[Net | None]]] = []
        self.routes = sdk.PatchBuilder()
        self.x = 130

    def part(
        self,
        kind: sdk.BuiltinKind | str,
        at: sdk.Point,
        sides: str = "",
        nets: Sequence[Net | None] = (),
        **props: object,
    ) -> None:
        """One side per terminal in CLI order. None leaves a port for direct wiring or unused."""
        self.patch.add_component(
            kind, at, owner=self.circuit, properties=cast(sdk.DocumentProperties, props)
        )
        self.connections.append((sides, nets))

    def text(self, x: int, y: int, title: str, size: int = 15) -> None:
        self.part(
            "Text",
            (x, y),
            text=title,
            font={"size": size, "bold": True},
            halign="center",
            color=[43, 121, 153, 255],
        )

    def column(self, title: str, pitch: int = 410) -> None:
        self.x += pitch
        self.y = 110
        self.text(self.x - 20, 30, title)

    def place(self, above: int = 50, below: int = 60) -> tuple[int, int]:
        center = self.y + above
        self.y = center + below + 60
        return self.x, center

    def pins(self, name: str, inputs: str, outputs: str) -> None:
        # Space the package terminals at the same pitch as the board's named buses.
        ports: list[sdk.Binding] = []
        self.text(130, 30, name)
        self.column("Outputs", 380)
        for output, pins in [(False, inputs), (True, outputs)]:
            for i, spec in enumerate(pins.split()):
                net, _, bits = spec.partition(":")
                ports.append(
                    {"pin": {"label": net}, "side": "east" if output else "west", "offset": 40 * (i + 1)}
                )
                self.part(
                    "Pin",
                    (self.x - 60 if output else 130, 120 + 90 * i),
                    "L" if output else "R",
                    [net],
                    label=net,
                    output=output,
                    bits=int(bits or 1),
                    facing="west" if output else "east",
                    three_state=False,
                )

        rows = max(len(inputs.split()), len(outputs.split()))
        self.patch.set_appearance(
            self.circuit,
            width=PACKAGE_WIDTH,
            height=40 * (1 + max(rows, 2)),
            title=TITLES[name],
            ports=ports,
            pin_labels=True,
        )

    def frame(self, x: int, y: int, w: int, h: int, title: str, color: str) -> None:
        self.patch.add_frame(
            (x, y),
            width=w,
            height=h,
            label=title,
            color=color,
            fill_alpha=15,
            font={"size": 19, "bold": True},
            owner=self.circuit,
        )
        self.connections.append(("", ()))

    def wire(self, *points: sdk.Point) -> None:
        for a, b in itertools.pairwise(points):
            if a != b:
                self.routes.add_raw_wire(a, b)

    def tap(self, x: int, y: int, side: str, net: Net, bits: int, length: int = 20) -> None:
        exits: dict[str, tuple[int, int, sdk.Facing]] = {
            "L": (-1, 0, "east"),
            "R": (1, 0, "west"),
            "U": (0, -1, "south"),
            "D": (0, 1, "north"),
        }
        dx, dy, facing = exits[side]
        u, v = x + dx * length, y + dy * length
        self.wire((x, y), (u, v))
        if isinstance(net, int):
            self.routes.add_component(
                "Constant",
                (u, v),
                properties={"bits": bits, "facing": facing, "value": net & ((1 << bits) - 1)},
            )
        else:
            self.routes.add_component(
                "Tunnel",
                (u, v),
                properties={"bits": bits, "facing": facing, "label": net, "font": {"size": 10}},
            )

    def route(self, snapshot: sdk.CircuitSnapshot, patch: sdk.PatchBuilder) -> None:
        for part, (sides, nets) in zip(snapshot["components"], self.connections, strict=True):
            if not sides:
                continue
            # Switched buses have a defined idle level even if deselected.
            if part["kind"] in ("Register", "ROM", "RAM"):
                x, y = part["position"]
                self.wire((x + 50, y), (x + 50, y - 30))
                self.routes.add_component("Pull Resistor", (x + 50, y - 30), properties={"pull": "0"})
                if nets[0] is not None:
                    self.wire((x, y), (x + 50, y))
                    self.tap(x + 50, y, "R", nets[0], part["bits"], 40)
                nets = [None, *nets[1:]]
            rows: dict[str, list[Pin]] = {"L": [], "R": []}
            for port, side, net in zip(part["ports"], sides, nets, strict=True):
                if net is None:
                    continue
                if port["bits"] is None:
                    raise ValueError(f"Unknown width for {port}")
                x, y = port["position"]
                if side in rows:
                    rows[side].append((x, y, net, port["bits"]))
                else:
                    self.tap(x, y, side, net, port["bits"], 40)
            for side, pins in rows.items():
                first = part["position"][1] if "plugin" in part else None
                # Leave room for splitter branch numbers and register width captions.
                gap = 40 if part["kind"] == "Splitter" and side == "R" else 0
                if part["kind"] == "Register" and side == "L":
                    gap = 20
                self.fan(side, sorted(pins, key=lambda p: p[1]), first, gap)
        # Placement aliases expire after the first batch. Bind the queued routes to the resolved ID.
        for op in self.routes.ops:
            if "circuit" not in op:
                raise ValueError(f"Expected a local routing operation: {op}")
            resolved = op.copy()
            resolved["circuit"] = snapshot["id"]
            patch.append(resolved)

    def fan(self, side: str, pins: list[Pin], first: int | None = None, gap: int = 0) -> None:
        """Expand dense rows, leaving room for the width annotation below each bus."""
        if not pins:
            return
        offsets = [0]
        for _, _, _, width in pins[:-1]:
            offsets.append(offsets[-1] + (60 if width > 1 else 40))
        if first is None:
            first = (pins[0][1] + pins[-1][1] - offsets[-1]) // 20 * 10
        sign = 1 if side == "R" else -1
        for i, (x, y, net, bits) in enumerate(pins):
            target = first + offsets[i]
            # Outer wires must bend first, so inner wires never cross them.
            rank = i if target < y else len(pins) - 1 - i
            bend = x + sign * (gap + 10 + rank * 10)
            end = x + sign * (gap + 40 + len(pins) * 10)
            self.wire((x, y), (bend, y), (bend, target))
            self.tap(bend, target, side, net, bits, abs(end - bend))

    def split(self, src: Net, bits: int, *fields: tuple[str, int, int]) -> None:
        if len(fields) == 1:
            ((name, first, width),) = fields
            self.patch.add_bit_slice(self.place(40, 30), input_bits=bits, lsb=first, bits=width, owner=self.circuit)
            self.connections.append(("LR", [src, name]))
            return
        mapping: list[int | None] = [None] * bits
        for i, (_, first, width) in enumerate(fields):
            mapping[first : first + width] = [i] * width
        n = len(fields)
        self.part(
            "Splitter",
            self.place(40 * n, 30 * n),
            "L" + "R" * n,
            [src] + [name for name, _, _ in fields],
            input_bits=bits,
            fanout=n,
            mapping=mapping,
        )

    def join(self, dst: str, *parts: tuple[Net, int]) -> None:
        mapping = [i for i, (_, bits) in enumerate(parts) for _ in range(bits)]
        n = len(parts)
        self.part(
            "Splitter",
            self.place(30 * n, 40 * n),
            "R" + "L" * n,
            [dst] + [name for name, _ in parts],
            facing="west",
            input_bits=len(mapping),
            fanout=n,
            mapping=mapping,
        )

    def gate(self, op: str, dst: str, *args: Net, bits: int = 1) -> None:
        n = len(args)
        pad = 20 * n + 20
        self.part(
            op + " Gate",
            self.place(pad, pad),
            "R" + "L" * n,
            [dst, *args],
            bits=bits,
            size="Narrow",
            **{"inputs": n} if n > 1 else {},
        )

    def both(self, dst: str, *args: Net) -> None:
        self.gate("AND", dst, *args)

    def either(self, dst: str, *args: Net) -> None:
        self.gate("OR", dst, *args)

    def inv(self, dst: str, src: Net) -> None:
        self.gate("NOT", dst, src)

    def cmp(
        self,
        a: Net,
        b: Net,
        bits: int,
        eq: str | None = None,
        lt: str | None = None,
        gt: str | None = None,
        signed: bool = False,
    ) -> None:
        if b == 0 and not signed and lt is None and (eq is None) != (gt is None):
            self.patch.add_reduction_gate(self.place(), bits=bits, op="nor" if eq else "or", owner=self.circuit)
            self.connections.append(("LR", [a, eq or gt]))
            return
        self.part("Comparator", self.place(), "RLLRR", [eq, a, b, gt, lt], bits=bits, signed=signed)

    def mux(self, dst: str, select: Net, values: Sequence[Net], bits: int = 32) -> None:
        n = len(values)
        pad = 30 * n + 30
        self.part(
            "Multiplexer",
            self.place(pad, pad + 20),
            "RD" + "L" * n,
            [dst, select, *values],
            bits=bits,
            select_bits=n.bit_length() - 1,
            enable=False,
        )

    def decode(self, select: Net, bits: int, outputs: dict[int, str]) -> None:
        n = 1 << bits
        self.part(
            "Decoder",
            self.place(n * 30 + 10, n * 20 + 40),
            "D" + "R" * n,
            [select] + [outputs.get(i) for i in range(n)],
            select_bits=bits,
            enable=False,
            three_state=False,
        )

    def negate(self, dst: str, src: Net) -> None:
        self.part("Negator", self.place(), "RL", [dst, src], bits=32)

    def extend(self, dst: str, src: Net, bits: int, signed: bool = False) -> None:
        self.part(
            "Bit Extender",
            self.place(),
            "RL",
            [dst, src],
            in_width=bits,
            out_width=32,
            type="sign" if signed else "zero",
        )

    def arithmetic(
        self, op: sdk.BuiltinKind, dst: str, a: Net, b: Net, carry: Net = 0, high: str | None = None
    ) -> None:
        self.part(op, self.place(160, 160 if high else 70), "RLLUD", [dst, a, b, carry, high], bits=32)

    def shift(self, dst: str, a: Net, distance: Net, mode: str) -> None:
        shift = {"ll": "logical_left", "lr": "logical_right", "ar": "arithmetic_right"}
        self.part("Shifter", self.place(), "RLL", [dst, a, distance], bits=32, shift=shift[mode])

    def register(self, q: str | None, d: Net, enable: Net, bits: int = 32, label: str = "") -> None:
        x, y = self.place(110, 160)
        self.part(
            "Register",
            (x, y),
            "RLDLLUD",
            [q, d, None, enable, 1, None, None],
            bits=bits,
            trigger="rising",
            select_high=True,
            label=label,
        )
        # Keep preset clear of the register name and bus-width caption.
        if label:
            self.wire((x - 10, y - 20), (x + 20, y - 20))
            self.tap(x + 20, y - 20, "U", 0, 1, 60)
        else:
            self.tap(x - 10, y - 20, "U", 0, 1, 60)
        for dx, side, net in [(-20, "L", "CLK"), (-10, "R", "RST")]:
            self.wire((x + dx, y + 20), (x + dx, y + 130))
            self.tap(x + dx, y + 130, side, net, 1)


def control(c: Sheet) -> None:
    c.column("Instruction fields")
    c.split(
        "IR",
        32,
        ("op", 0, 7),
        ("dst", 7, 5),
        ("f", 12, 3),
        ("src1", 15, 5),
        ("src2", 20, 5),
        ("hi", 25, 7),
    )
    for code, name in [
        (0x33, "R"),
        (0x13, "I"),
        (3, "LD"),
        (0x23, "ST"),
        (0x63, "BR"),
        (0x6F, "J"),
        (0x67, "JR"),
        (0x37, "U"),
        (0x17, "AU"),
        (15, "F"),
    ]:
        c.cmp("op", code, 7, name)

    c.column("Function checks")
    c.decode("f", 3, {i: f"f{i}" for i in range(6)})
    c.cmp("hi", 0, 7, "base")
    c.cmp("hi", 1, 7, "ext")
    c.cmp("hi", 32, 7, "alt")
    c.either("small", "f0", "f1", "f2")
    c.either("loadFn", "small", "f4", "f5")
    c.either("badBr", "f2", "f3")
    c.inv("brFn", "badBr")
    c.either("shift", "f1", "f5")
    c.inv("plainI", "shift")

    c.column("Legal operations")
    c.both("load", "LD", "loadFn")
    c.both("store", "ST", "small")
    c.both("cond", "BR", "brFn")
    c.both("jalr", "JR", "f0")
    c.both("fence", "F", "f0")
    c.both("M", "R", "ext")
    c.both("sub", "R", "f0")
    c.either("subSra", "sub", "f5")
    c.either("arith", "R", "I")
    c.both("special", "arith", "alt", "subSra")
    c.both("normal", "arith", "base")
    c.both("literal", "I", "plainI")

    c.column("Operands & ALU")
    c.either("readB", "R", "ST", "BR")
    c.either("readA", "readB", "I", "LD", "JR")
    c.mux("rs1", "readA", [0, "src1"], 5)
    c.mux("rs2", "readB", [0, "src2"], 5)
    c.either("pcSrc", "cond", "J", "AU")
    c.either("immSrc", "pcSrc", "jalr", "I", "load", "store")
    c.mux("fn", "arith", [0, "f"], 3)
    c.join("ALUop", ("fn", 3), ("special", 1), ("M", 1), ("immSrc", 1), ("pcSrc", 1))

    c.column("Branch & memory")
    c.mux("brFn4", "cond", [15, "brCode"], 4)
    c.join("brCode", ("f", 3), (0, 1))
    c.mux("jump", "jalr", [8, 9], 4)
    c.either("link", "J", "jalr")
    c.mux("Branch", "link", ["brFn4", "jump"], 4)
    c.either("access", "load", "store")
    c.mux("size", "access", [0, "f"], 3)
    c.join("Mem", ("size", 3), ("load", 1), ("store", 1))

    # 0 illegal, 1 no destination, 2 result, 3 load, 4 link, 5 LUI.
    c.column("Commit selector")
    c.either("result", "normal", "literal", "special", "M", "AU")
    c.either("wb0", "store", "fence", "cond", "load", "U")
    c.either("wb1", "result", "load")
    c.either("wb2", "link", "U")
    c.join("WBsel", ("wb0", 1), ("wb1", 1), ("wb2", 1))
    c.either("writes", "wb1", "wb2")
    c.mux("rd", "writes", [0, "dst"], 5)


def immediates(c: Sheet) -> None:
    c.column("Instruction slices")
    c.split(
        "IR",
        32,
        ("op", 0, 7),
        ("b11", 7, 1),
        ("b4", 8, 4),
        ("j19", 12, 8),
        ("j11", 20, 1),
        ("j10", 21, 10),
        ("sign", 31, 1),
    )
    c.split("IR", 32, ("s4", 7, 5), ("upper", 12, 20))
    c.split("IR", 32, ("i12", 20, 12))
    c.split("IR", 32, ("s11", 25, 7))
    c.split("IR", 32, ("b10", 25, 6))
    c.column("Low bit first")
    c.join("s12", ("s4", 5), ("s11", 7))
    c.join("b13", (0, 1), ("b4", 4), ("b10", 6), ("b11", 1), ("sign", 1))
    c.join("j21", (0, 1), ("j10", 10), ("j11", 1), ("j19", 8), ("sign", 1))
    c.join("U", (0, 12), ("upper", 20))
    c.column("Sign extension")
    for name, size in [("I", 12), ("S", 12), ("B", 13), ("J", 21)]:
        c.extend(name, name.lower() + str(size), size, signed=True)
    c.column("Format")
    for code, name in [
        (0x23, "st"),
        (0x63, "br"),
        (0x37, "lui"),
        (0x17, "au"),
        (0x6F, "jal"),
        (0x33, "reg"),
    ]:
        c.cmp("op", code, 7, name)
    c.column("Immediate select")
    c.either("fmt0", "st", "lui", "au", "reg")
    c.either("fmt1", "br", "lui", "au")
    c.either("fmt2", "jal", "reg")
    c.join("fmt", ("fmt0", 1), ("fmt1", 1), ("fmt2", 1))
    c.mux("Imm", "fmt", ["I", "S", "B", "U", "J", 0, 0, 0])


def registers(c: Sheet) -> None:
    c.column("Destination")
    c.decode("rd", 5, {i: f"d{i}" for i in range(1, 32)})
    for i in range(1, 32):
        if i % 8 == 1:
            c.column(f"x{i} – x{min(i + 7, 31)}", 620 if i == 1 else 380)
        c.both(f"we{i}", "WE", f"d{i}")
        c.register(f"x{i}", "WD", f"we{i}")
    c.column("Asynchronous reads", 690)
    for port, select in [("A", "rs1"), ("B", "rs2")]:
        c.mux(port, select, [0] + [f"x{i}" for i in range(1, 32)])


def alu(c: Sheet) -> None:
    c.column("Operands")
    c.split("ALUop", 7, ("fn", 0, 3), ("alt", 3, 1), ("M", 4, 1), ("useI", 5, 1), ("useP", 6, 1))
    c.mux("lhs", "useP", ["A", "PC"])
    c.mux("rhs", "useI", ["B", "Imm"])
    c.split("rhs", 32, ("dist", 0, 5))
    c.cmp("lhs", "rhs", 32, lt="lt", signed=True)
    c.cmp("lhs", "rhs", 32, lt="ltu")
    c.extend("slt", "lt", 1)
    c.extend("sltu", "ltu", 1)

    c.column("Integer operations")
    c.arithmetic("Adder", "sum", "lhs", "rhs")
    c.arithmetic("Subtractor", "diff", "lhs", "rhs")
    for name, mode in [("sll", "ll"), ("srl", "lr"), ("sra", "ar")]:
        c.shift(name, "lhs", "dist", mode)
    for op in ("XOR", "OR", "AND"):
        c.gate(op, op.lower(), "lhs", "rhs", bits=32)
    c.mux("addSub", "alt", ["sum", "diff"])
    c.mux("right", "alt", ["srl", "sra"])

    # Isolate the long-delay multiplier/divider inputs on non-M instructions.
    # The unsigned multiplier zero-extends both input words. Correct the
    # upper word by subtracting the other operand for each signed negative.
    c.column("High product")
    c.mux("aM", "M", [0, "lhs"])
    c.mux("bM", "M", [0, "rhs"])
    c.split("aM", 32, ("negA", 31, 1))
    c.split("bM", 32, ("negB", 31, 1))
    c.arithmetic("Multiplier", "mul", "aM", "bM", high="mulhu")
    c.mux("fixA", "negA", [0, "bM"])
    c.mux("fixB", "negB", [0, "aM"])
    c.arithmetic("Subtractor", "mulhsu", "mulhu", "fixA")
    c.arithmetic("Subtractor", "mulh", "mulhsu", "fixB")

    # Divide magnitudes with upper dividend zero. The quotient truncates
    # toward zero and INT_MIN / -1 wraps naturally in a 32-bit word.
    c.column("Division magnitudes")
    c.split("fn", 3, ("uns", 0, 1))
    c.inv("signed", "uns")
    for side in "AB":
        c.both("flip" + side, "signed", "neg" + side)
        src = side.lower() + "M"
        c.negate("minus" + side, src)
        c.mux("abs" + side, "flip" + side, [src, "minus" + side])
    c.cmp("absB", 0, 32, "zero")
    c.mux("divisor", "zero", ["absB", 1])

    c.column("Quotient & remainder")
    c.arithmetic("Divider", "q", "absA", "divisor", high="r")
    c.gate("XOR", "flipQ", "flipA", "flipB")
    c.negate("minusQ", "q")
    c.negate("minusR", "r")
    c.mux("quot", "flipQ", ["q", "minusQ"])
    c.mux("rem", "flipA", ["r", "minusR"])
    c.mux("division", "zero", ["quot", -1])
    c.mux("residue", "zero", ["rem", "aM"])

    c.column("Result")
    c.mux("base", "fn", ["addSub", "sll", "slt", "sltu", "xor", "right", "or", "and"])
    c.mux("ext", "fn", ["mul", "mulh", "mulhsu", "mulhu", "division", "division", "residue", "residue"])
    c.mux("Y", "M", ["base", "ext"])


def branch(c: Sheet) -> None:
    c.column("Predicates")
    c.cmp("A", "B", 32, eq="eq", lt="lt", signed=True)
    c.cmp("A", "B", 32, lt="ltu")
    c.inv("ne", "eq")
    c.inv("ge", "lt")
    c.inv("geu", "ltu")
    c.column("Branch / jump", 480)
    c.mux("take", "Branch", ["eq", "ne", 0, 0, "lt", "ge", "ltu", "geu", 1, 1] + [0] * 6, 1)
    c.column("Target")
    c.cmp("Branch", 9, 4, "jalr")
    c.gate("AND", "even", "Y", -2, bits=32)
    c.mux("target", "jalr", ["Y", "even"])
    c.mux("NextPC", "take", ["PC4", "target"])


def writeback(c: Sheet) -> None:
    c.column("Register write data")
    c.mux("WB", "WBsel", [0, 0, "Y", "Load", "PC4", "Imm", 0, 0])


DEVICES = ("TTY", "Key", "Cycle", "RTC", "Buzz", "Sys", "Gfx", "VRAM")


def address(c: Sheet) -> None:
    c.column("Execution checks")
    c.gate("AND", "badPC", "PC", 0xFFFC0003, bits=32)
    c.cmp("badPC", 0, 32, "fetch")
    c.split("NextPC", 32, ("target", 0, 2))
    c.cmp("target", 0, 2, "aligned")
    c.cmp("WBsel", 0, 3, gt="valid")
    c.cmp("WBsel", 1, 3, gt="writes")
    c.inv("active", "HALT")
    c.inv("ready", "RST")
    c.both("issue", "fetch", "aligned", "valid", "active", "ready")

    c.column("Address & alignment")
    c.split("Mem", 5, ("size", 0, 2), ("wr", 4, 1))
    c.cmp("Mem", 0, 5, "idle", gt="access")
    c.inv("rd", "wr")
    c.split("Y", 32, ("lo", 0, 2), ("word", 2, 16), ("page", 18, 14))
    c.split("lo", 2, ("odd", 0, 1))
    c.inv("half", "odd")
    c.cmp("lo", 0, 2, "full")
    c.mux("natural", "size", [1, "half", "full", 0], 1)
    for bank, name in enumerate(["rom", "ram", "io", "VRAM"]):
        c.cmp("page", bank << 10, 14, name)

    c.column("Banks & word index")
    c.both("romRead", "rom", "rd")
    c.either("local", "romRead", "ram")
    c.both("indexEn", "issue", "access", "local")
    c.mux("Index", "indexEn", [0, "word"], 16)
    c.both("probe", "io", "access")
    c.split("Y", 32, ("offset", 0, 18))
    # The unused offset must not alias any register (including TTY TX).
    c.mux("reg", "probe", [-1, "offset"], 18)

    # Exact byte addresses, including the low two bits, for register MMIO.
    # Each device has separate read and write permissions. VRAM accepts both.
    permissions = [
        ((4,), (0, 16)),
        ((8, 12), ()),
        ((0x100, 0x104), ()),
        ((0x108, 0x10C), ()),
        ((0x20C,), (0x200, 0x204, 0x208)),
        ((0x30C,), (0x300, 0x304, 0x308)),
        ((0x400, 0x404, 0x418), (0x408, 0x40C, 0x410, 0x414)),
    ]
    for i, (name, ports) in enumerate(zip(DEVICES[:-1], permissions, strict=True)):
        if i in (0, 4, 6):
            c.column({0: "Console & time", 4: "Sound & system", 6: "Graphics"}[i])
        signals = []
        for mode, offsets in zip(("rd", "wr"), ports, strict=True):
            if not offsets:
                continue
            matches = []
            for off in offsets:
                match = f"p{off:03X}"
                c.cmp("reg", off, 18, match)
                matches.append(match)
            if len(matches) > 1:
                c.either(name + mode, *matches)
                matches = [name + mode]
            sig = name if not all(ports) else mode + name
            c.both(sig, mode, matches[0])
            signals.append(sig)
        if len(signals) == 2:
            c.either(name, *signals)

    c.column("Commit permissions")
    c.either("deviceOK", *DEVICES)
    c.either("mapped", "deviceOK", "local")
    c.both("memOK", "mapped", "natural")
    c.either("allowed", "idle", "memOK")
    c.both("Run", "allowed", "issue")
    c.both("RegWE", "Run", "writes")
    c.both("RamWE", "Run", "ram", "wr")
    c.both("mmio", "Run", "access", "deviceOK")
    c.both("IOWE", "mmio", "wr")
    c.mux("IOAddr", "mmio", [0, "Y"])

    c.column("Device number")
    for i in range(3):
        c.either(f"id{i}", *(d for j, d in enumerate(DEVICES, 1) if j & (1 << i)))
    c.join("id", ("id0", 1), ("id1", 1), ("id2", 1), ("VRAM", 1))
    c.mux("Device", "mmio", [0, "id"], 4)


def ram(c: Sheet) -> None:
    c.column("Little-endian lanes")
    c.split("WDATA", 32, *((f"d{i}", 8 * i, 8) for i in range(4)))
    c.split("BYTE_EN", 4, *((f"be{i}", i, 1) for i in range(4)))
    for i in range(4):
        c.both(f"we{i}", "WE", f"be{i}")
    c.column("64 KiB per lane", 470)
    for i in range(4):
        x, y = c.place(100, 210)
        c.part(
            "RAM",
            (x, y),
            "RLLDDDD",
            [f"q{i}", "Index", f"d{i}", 1, None, None, 0],
            bits=8,
            address_bits=16,
            interface="separate",
            simple=False,
            select_high=True,
            label=f"Lane {i}",
        )
        c.tap(x - 70, y + 40, "D", "CLK", 1, 100)
        c.wire((x - 110, y + 40), (x - 110, y + 100))
        c.tap(x - 110, y + 100, "L", f"we{i}", 1)
    c.column("Read word")
    c.join("RDATA", *((f"q{i}", 8) for i in range(4)))


def lanes(c: Sheet) -> None:
    c.column("Access type")
    c.split("Mem", 5, ("fn", 0, 3), ("rd", 3, 1), ("wr", 4, 1))
    c.split("fn", 3, ("size", 0, 2))
    c.split("Y", 32, ("lane", 0, 2), ("bank", 28, 4))
    c.join("distance", (0, 3), ("lane", 2))
    c.cmp("bank", 0, 4, "rom")
    c.cmp("bank", 1, 4, "ram")
    c.column("Write mask")
    for size, mask in enumerate((1, 3, 15)):
        c.mux(f"be{size}", "lane", [(mask << i) & 15 for i in range(4)], 4)
    c.mux("enabled", "size", ["be0", "be1", "be2", 0], 4)
    c.mux("BYTE_EN", "wr", [0, "enabled"], 4)
    c.column("Store data")
    c.mux("mask", "size", [255, 65535, -1, 0])
    c.gate("AND", "masked", "Store", "mask", bits=32)
    c.mux("word", "wr", [0, "masked"])
    c.shift("WDATA", "word", "distance", "ll")
    c.column("Read data")
    c.mux("other", "ram", ["IO", "RAM"])
    c.mux("source", "rom", ["other", "ROM"])
    c.mux("read", "rd", [0, "source"])
    c.shift("raw", "read", "distance", "lr")
    c.split("raw", 32, ("byte", 0, 8))
    c.split("raw", 32, ("half", 0, 16))
    c.column("Sign / zero extension")
    for n, size in [("byte", 8), ("half", 16)]:
        c.extend(n + "S", n, size, signed=True)
        c.extend(n + "U", n, size)
    c.mux("Load", "fn", ["byteS", "halfS", "raw", 0, "byteU", "halfU", 0, 0])


def mmio(c: Sheet) -> None:
    c.column("Peripheral select")
    c.decode("Device", 4, dict(enumerate(DEVICES, 1)))
    c.column("Word offsets")
    c.split("IOAddr", 32, ("word", 2, 3))
    c.split("word", 3, ("low", 0, 2))
    c.split("word", 3, ("lsb", 0, 1))
    c.column("Offset enables")
    c.mux("Off3", "TTY", [0, "word"], 3)
    c.either("pair", "Buzz", "Sys")
    c.mux("Off2", "pair", [0, "low"], 2)
    c.either("single", "Key", "Cycle", "RTC")
    c.both("Sel", "single", "lsb")


def read_bus(c: Sheet) -> None:
    c.column("Selected read data")
    c.gate("OR", "IO", "Cycle", "RTC", "TTY", "Key", "Pixel", "Buzz", "Sys", bits=32)


def system(c: Sheet) -> None:
    c.column("System registers")
    c.decode("ADDR", 2, dict(enumerate(["ctrl", "hex", "led", "features"])))
    c.both("write", "EN", "WE")
    c.both("command", "write", "ctrl")
    c.inv("read", "WE")
    c.inv("active", "RST")
    c.both("query", "EN", "active", "read", "features")
    c.mux("RDATA", "query", [0, 0x1F])
    c.column("Command decode")
    c.cmp("WDATA", 1, 32, "stop")
    c.cmp("WDATA", 2, 32, "restart")
    c.both("haltEn", "command", "stop")
    c.both("bootEn", "command", "restart")
    c.both("hexEn", "write", "hex")
    c.both("ledEn", "write", "led")
    c.split("WDATA", 32, ("low", 0, 8))
    c.column("Panel & reset pulse")
    c.register("HALT", 1, "haltEn", 1)
    # The rising edge sets Q once. The board OR returns Q to asynchronous
    # clear, producing one reset pulse.
    c.register("REBOOT", 1, "bootEn", 1)
    c.register("HEX_OUT", "WDATA", "hexEn")
    c.register("LED_OUT", "low", "ledEn", 8)


def counter(c: Sheet) -> None:
    c.column("64-bit increment")
    c.arithmetic("Adder", "nextLo", "lo", 1, high="carry")
    c.arithmetic("Adder", "nextHi", "hi", 0, carry="carry")
    c.column("Rising edge")
    c.register("lo", "nextLo", 1, label="Cycles")
    c.register("hi", "nextHi", 1)
    c.column("MMIO read")
    c.mux("word", "SEL_HI", ["lo", "hi"])
    c.mux("RDATA", "EN", [0, "word"])


# Each entry declares the schematic builder and its ordered input and output Pins.
BLOCKS = {
    "ControlUnit": (control, "IR:32", "rs1:5 rs2:5 rd:5 ALUop:7 Branch:4 Mem:5 WBsel:3"),
    "ImmGen": (immediates, "IR:32", "Imm:32"),
    "RegFile": (registers, "rs1:5 rs2:5 rd:5 WD:32 WE CLK RST", "A:32 B:32"),
    "ALU_RV32IM": (alu, "A:32 B:32 PC:32 Imm:32 ALUop:7", "Y:32"),
    "BranchComp": (branch, "A:32 B:32 Branch:4 Y:32 PC4:32", "NextPC:32"),
    "Writeback": (writeback, "Y:32 Load:32 PC4:32 Imm:32 WBsel:3", "WB:32"),
    "AddressDecode": (
        address,
        "Y:32 Mem:5 PC:32 NextPC:32 WBsel:3 HALT RST",
        "Run RegWE RamWE Index:16 IOAddr:32 Device:4 IOWE",
    ),
    "DataRAM": (ram, "Index:16 WDATA:32 BYTE_EN:4 WE CLK", "RDATA:32"),
    "LoadStoreUnit": (lanes, "Y:32 Store:32 Mem:5 ROM:32 RAM:32 IO:32", "WDATA:32 BYTE_EN:4 Load:32"),
    "MMIODecode": (mmio, "Device:4 IOAddr:32", "TTY Key Cycle RTC Buzz Sys Gfx VRAM Off3:3 Off2:2 Sel"),
    "IORead": (read_bus, "Cycle:32 RTC:32 TTY:32 Key:32 Pixel:32 Buzz:32 Sys:32", "IO:32"),
    "SysControl": (system, "CLK RST EN WE ADDR:2 WDATA:32", "RDATA:32 HALT REBOOT HEX_OUT:32 LED_OUT:8"),
    "CycleCounter": (counter, "CLK RST EN SEL_HI", "RDATA:32"),
}


def panel(c: Sheet, color: str) -> None:
    """Show full bus values and preserve the HEX, LED and HALT watch selectors."""
    c.frame(1840, 1290, 820, 580, "Status  /  System outputs", color)
    c.patch.add_hex_display(
        (2230, 1450), digits=8, show_dp=False, owner=c.circuit,
        background=(23, 39, 56, 255), on_color=(64, 240, 190, 255), off_color=(49, 73, 86, 255),
    )
    c.connections.append(("", ()))
    c.patch.add_led_bar(
        (2230, 1620), bits=8, bit_order="msb_first", on_color=(28, 189, 148, 255), owner=c.circuit
    )
    c.connections.append(("", ()))
    for y, label, net, bits in [(1500, "HEX", "HexBus", 32), (1620, "LED", "LedBus", 8)]:
        c.tap(1990, y, "L", net, bits, 40)
        c.wire((1990, y), (2050, y), (2230, y))
        c.wire((2050, y), (2050, y - 60), (2090, y - 60))
        c.part("Probe", (2090, y - 60), label=label, facing="west", radix="hex")
    c.wire((2230, 1500), (2230, 1450))
    c.patch.add_breakpoint(
        (2230, 1730), label="HALT", message="LumenOS halted", label_facing="north", owner=c.circuit
    )
    c.connections.append(("", ()))
    c.tap(2230, 1730, "L", "Stopped", 1, 280)
    c.patch.add_callout((2450, 1730), dx=-180, label="Pause on halt", color=color, owner=c.circuit)
    c.connections.append(("", ()))
    c.part("Probe", (2230, 1820), label="PC address", facing="west", label_facing="east", radix="hex")
    c.tap(2230, 1820, "L", "P", 32, 280)


TITLES = {
    "ControlUnit": "Decode",
    "ImmGen": "Immediate",
    "RegFile": "Registers",
    "ALU_RV32IM": "RV32IM ALU",
    "BranchComp": "Branch",
    "Writeback": "Writeback",
    "AddressDecode": "Address",
    "DataRAM": "RAM",
    "LoadStoreUnit": "Load / store",
    "MMIODecode": "MMIO",
    "IORead": "Read bus",
    "SysControl": "System",
    "CycleCounter": "Cycles",
}


def board(
    c: Sheet,
    definitions: dict[str, sdk.CircuitSnapshot],
    firmware: Path,
    source: sdk.PluginSourceInfo,
) -> None:
    def device(tool: str, x: int, y: int, sides: str, nets: str) -> None:
        c.patch.add_plugin(tool, (x, y), source=source, owner=c.circuit)
        c.connections.append((sides, [None if net == "-" else net for net in nets.split()]))

    def block(name: str, x: int, y: int, **bindings: str | None) -> None:
        """Use the package's Pin offsets. None reserves a port for a direct bus."""
        definition = definitions[name]
        c.patch.add_component(
            "Subcircuit", (x, y), properties={}, owner=c.circuit, child=definition["id"]
        )
        c.connections.append(("", ()))
        for pin in definition["interface_ports"]:
            dx, dy = pin["offset"]
            net = bindings.pop(pin["label"], pin["label"])
            if net is not None:
                c.tap(x + dx, y + dy, "R" if pin["output"] else "L", net, pin["bits"], 30)
        if bindings:
            raise ValueError(f"{name}: unbound pins {bindings}")

    def rom(label: str, x: int, y: int, data: str | None, address: str | None) -> None:
        c.part(
            "ROM",
            (x, y),
            "RLD",
            [data, address, 1],
            label=label,
            address_bits=16,
            bits=32,
            select_high=True,
        )
        c.patch.write_rom({"label": label}, owner=c.circuit, address=0, mode="replace", hex_path=firmware)

    cpu = "#2B639F"
    bus = "#6951A6"
    display = "#107965"
    c.frame(40, 60, 860, 700, "RV32IM  /  Fetch and decode", cpu)
    c.x, c.y = 250, 130
    c.register(None, "NextPC", "Run", label="PC")
    # Fetch the aligned 32-bit instruction at PC[17:2].
    c.patch.add_bit_slice((510, 240), input_bits=32, bits=16, lsb=2, owner=c.circuit)
    c.connections.append(("", ()))
    c.patch.add_callout((490, 140), dx=0, dy=80, label="Word address", color=cpu, owner=c.circuit)
    c.connections.append(("", ()))
    c.wire((250, 240), (300, 240), (370, 240), (470, 240))
    c.wire((370, 240), (370, 310))
    c.tap(370, 310, "R", "P", 32)
    c.wire((510, 240), (570, 240))
    rom("Instruction", 710, 240, "IR", None)
    block("ControlUnit", 170, 410, rs1=None, rs2=None, rd=None)
    block("RegFile", 590, 410, rs1=None, rs2=None, rd=None, WD="WB", WE="RegWE")
    for y in (450, 490, 530):
        c.wire((370, y), (590, y))

    c.frame(40, 820, 860, 580, "Execute  /  Next PC", cpu)
    block("ImmGen", 170, 910)
    c.x, c.y = 710, 810
    c.arithmetic("Adder", "PC4", "P", 4)
    block("ALU_RV32IM", 170, 1110, PC="P")
    block("BranchComp", 590, 1110)

    c.frame(40, 1460, 860, 410, "Writeback and clock control", cpu)
    block("Writeback", 170, 1550)
    c.part(
        "Clock", (550, 1570), "R", ["CLK"], label="CLK", label_facing="north", high_ticks=1, low_ticks=1
    )
    c.part("Button", (550, 1670), label="Reset", label_facing="north")
    c.part("OR Gate", (730, 1680), size="Narrow", inputs=2)
    c.wire((550, 1670), (700, 1670))
    c.wire((700, 1690), (680, 1690), (680, 1730))
    c.tap(680, 1730, "L", "REBOOT", 1)
    c.tap(730, 1680, "R", "RST", 1)
    c.part("LED", (790, 1570), "L", ["Run"], label="Running", on_color=[28, 189, 148, 255])

    c.frame(940, 60, 860, 700, "Memory  /  Address and byte lanes", bus)
    block("AddressDecode", 1070, 120, PC="P", HALT="Stopped")
    block("DataRAM", 1490, 120, WDATA="WD", BYTE_EN="BE", WE="RamWE", RDATA="RAM")
    rom("Data", 1290, 590, None, "Index")
    c.wire((1290, 590), (1340, 590), (1490, 590))
    block("LoadStoreUnit", 1490, 430, Store="B", WDATA="WD", BYTE_EN="BE", ROM=None)

    c.frame(940, 820, 860, 1050, "Peripheral bus  /  Memory-mapped I/O", bus)
    block("MMIODecode", 1070, 890)
    block(
        "IORead",
        1050,
        1460,
        Cycle="TickD",
        RTC="TimeD",
        TTY="TxD",
        Key="RxD",
        Pixel="PixD",
        Buzz="BuzzD",
        Sys="SysD",
    )
    block(
        "SysControl",
        1490,
        890,
        EN="Sys",
        WE="IOWE",
        ADDR="Off2",
        WDATA="WD",
        RDATA="SysD",
        HALT="Stopped",
        HEX_OUT="HexBus",
        LED_OUT="LedBus",
    )
    block("CycleCounter", 1490, 1200, EN="Cycle", SEL_HI="Sel", RDATA="TickD")
    device("rtc_clock", 1460, 1440, "LLLLR", "CLK RST RTC Sel TimeD")
    device("ext_buzzer", 1460, 1600, "LLLLLLR", "CLK RST Buzz IOWE Off2 WD BuzzD")

    c.frame(1840, 60, 820, 620, "LumenOS 1.0  /  Terminal and keyboard", display)
    device("ansi_tty", 2050, 120, "LLLLLLL", "CLK RST TTY IOWE Off3 WD TxD")
    device("ext_keyboard", 2050, 490, "LLLLRR", "CLK RST Key Sel RxD -")
    c.part("Probe", (2440, 540), label="Ready", facing="west", label_facing="east", radix="hex")
    c.wire((2260, 540), (2440, 540))
    c.text(2320, 640, "Click the keyboard and press Enter to sign in as lumen.")

    c.frame(1840, 740, 820, 490, "Graphics  /  160 × 120 RGB332", display)
    device("pixel_array", 2140, 800, "LLLLLLLLL", "CLK RST Gfx VRAM IOWE BE IOAddr WD PixD")

    c.text(2370, 1130, "Draw a sunset with py /demo/art.py")

    panel(c, display)


def construct(project: sdk.Project, firmware: Path, source: sdk.PluginSourceInfo) -> None:
    sheets = {}
    with project.edit() as batch:
        for name, (builder, inputs, outputs) in BLOCKS.items():
            child = batch.add_circuit(name, alias=name)
            sheet = Sheet(batch.patch, child.selector)
            builder(sheet)
            sheet.pins(name, inputs, outputs)
            sheets[name] = sheet
    definitions = {c["name"]: c for c in project.snapshot()["circuits"]}
    with project.edit() as batch:
        for name, sheet in sheets.items():
            sheet.route(definitions[name], batch.patch)
    with project.edit() as batch:
        main = Sheet(batch.patch, definitions["LumenSoC"]["id"])
        board(main, definitions, firmware, source)
    top = next(c for c in project.snapshot()["circuits"] if c["main"])
    with project.edit() as batch:
        main.route(top, batch.patch)


def build(client: sdk.Client, firmware: Path, output: Path, *, verify: bool = False) -> None:
    source = plugin_source(client, "lumen-io", output)
    populate = partial(construct, firmware=firmware, source=source)
    totals = build_checked(
        client, output, "LumenSoC", populate, verify=verify, modules=("lumen-io",), display="HEX"
    )
    print(
        f"{output.name}: {totals['circuits']} circuits, {totals['components']} components, "
        f"{totals['wires']} wires, {totals['wire_crossings']} crossings"
    )


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hex", type=Path, default=FIRMWARE)
    parser.add_argument("--output", type=Path, default=PROJECT)
    parser.add_argument("--verify", action="store_true", help="rebuild twice and run the LumenOS suite")
    if not MANAGED:
        parser.add_argument("--wasm-cache", type=Path)
    args = parser.parse_args()
    if args.verify and args.hex.resolve() != FIRMWARE.resolve():
        parser.error("--verify runs the LumenOS firmware and builds the diagnostic image separately")
    with host(None if MANAGED else args.wasm_cache) as ctx:
        build(ctx.client, args.hex, args.output, verify=args.verify)
        if args.verify:
            from verify_lumenos import verify

            verify(ctx, jobs=4, compare=False, path=args.output)


if __name__ == "__main__":
    main()
