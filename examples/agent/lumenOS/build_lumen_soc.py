#!/usr/bin/env python3
"""Build the LumenSoC RV32IM board with JSON patches to logisim-agent."""

import argparse
import hashlib
import itertools
import json
import os
import subprocess
import tempfile
import uuid
from contextlib import contextmanager
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
BINARY = "logisim-agent.exe" if os.name == "nt" else "logisim-agent"
AGENT = ROOT / BINARY if (ROOT / BINARY).is_file() else ROOT / "target/release" / BINARY
MODULE = ROOT / "plugins/lumen-io/lumen-io.wasm"
PROJECT = HERE / "lumen_soc.lrs"


@contextmanager
def agent(cache=None):
    command = [AGENT]
    if cache:
        command.extend(["--wasm-cache", cache.resolve()])
    command.append("cli")
    with subprocess.Popen(
        command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8"
    ) as process:

        def call(tool, **arguments):
            request = {"tool": tool, "arguments": arguments}
            print(json.dumps(request, separators=(",", ":")), file=process.stdin, flush=True)
            line = process.stdout.readline()
            if not line:
                raise RuntimeError(f"Agent exited during {tool}")
            reply = json.loads(line)
            if not reply["ok"]:
                error = reply["error"]
                index = error.get("details", {}).get("op_index")
                op = str(arguments["ops"][index])[:300] if index is not None else ""
                raise ValueError(f"{tool}: {error} {op}")
            return reply["data"]

        yield call
        process.stdin.close()
        if process.wait():
            raise RuntimeError("Agent exited unsuccessfully")


@contextmanager
def session(call, path):
    opened = call("project_open", path=str(path))
    sid = opened["session_id"]
    try:
        if opened["partial"] or opened["warnings"]:
            raise ValueError(f"Incomplete import: {opened}")
        yield lambda tool, **args: call(tool, session=sid, **args)
    finally:
        call("project_close", session=sid)


def check(run):
    result = run("project_check")
    if not result["ok"] or result["summary"]["warnings"]:
        raise ValueError(f"Electrical checks: {str(result)[:3000]}")
    return result["summary"]


def patch(run, ops):
    return run("project_patch", ops=ops, dry_run=False)["changes"]


def component(kind, x, y, **properties):
    return {"op": "add_component", "kind": kind, "position": [x, y], "properties": properties}


class Sheet:
    """Place components first, then route from the Agent's exact terminal positions."""

    def __init__(self, circuit):
        self.circuit = circuit
        self.parts = []
        self.connections = []
        self.routes = []
        self.x = 130

    def part(self, item, sides="", nets=()):
        """One side per terminal in Agent order. None leaves a port for direct wiring or unused."""
        self.parts.append(dict(item, circuit=self.circuit))
        self.connections.append((sides, nets))

    def text(self, x, y, title, size=15):
        self.part(
            component(
                "Text",
                x,
                y,
                text=title,
                font={"size": size, "bold": True},
                halign="center",
                color=[43, 121, 153, 255],
            )
        )

    def column(self, title, pitch=410):
        self.x += pitch
        self.y = 110
        self.text(self.x - 20, 30, title)

    def place(self, above=50, below=60):
        center = self.y + above
        self.y = center + below + 60
        return self.x, center

    def pins(self, name, inputs, outputs):
        self.text(130, 30, name)
        self.column("Outputs", 380)
        for output, pins in [(False, inputs), (True, outputs)]:
            for i, spec in enumerate(pins.split()):
                net, _, bits = spec.partition(":")
                self.part(
                    component(
                        "Pin",
                        self.x - 60 if output else 130,
                        120 + 90 * i,
                        label=net,
                        output=output,
                        bits=int(bits or 1),
                        facing="west" if output else "east",
                        three_state=False,
                    ),
                    "L" if output else "R",
                    [net],
                )

    def wire(self, *points):
        for a, b in itertools.pairwise(points):
            if a != b:
                self.routes.append({"op": "add_wire", "from": a, "to": b})

    def tap(self, x, y, side, net, bits, length=20):
        dx, dy, facing = {
            "L": (-1, 0, "east"),
            "R": (1, 0, "west"),
            "U": (0, -1, "south"),
            "D": (0, 1, "north"),
        }[side]
        u, v = x + dx * length, y + dy * length
        self.wire((x, y), (u, v))
        if isinstance(net, int):
            item = component("Constant", u, v, bits=bits, facing=facing, value=net & ((1 << bits) - 1))
        else:
            item = component("Tunnel", u, v, bits=bits, facing=facing, label=net, font={"size": 10})
        self.routes.append(item)

    def route(self, snapshot):
        for part, (sides, nets) in zip(snapshot["components"], self.connections, strict=True):
            if not sides:
                continue
            # Switched buses have a defined idle level even if deselected.
            if part["kind"] in ("Register", "ROM", "RAM"):
                x, y = part["position"]
                self.wire((x, y), (x + 60, y))
                self.routes.append(component("Pull Resistor", x + 30, y, pull="0"))
                self.tap(x + 60, y, "R", nets[0], part["bits"])
                nets = [None, *nets[1:]]
            rows = {"L": [], "R": []}
            for port, side, net in zip(part["ports"], sides, nets, strict=True):
                if net is None:
                    continue
                x, y = port["position"]
                if side in rows:
                    rows[side].append((x, y, net, port["bits"]))
                else:
                    self.tap(x, y, side, net, port["bits"], 40)
            for side, pins in rows.items():
                first = part["position"][1] if "plugin" in part else None
                # Leave horizontal room for splitter branch numbers.
                gap = 40 if part["kind"] == "Splitter" and side == "R" else 0
                self.fan(side, sorted(pins, key=lambda p: p[1]), first, gap)
        return [dict(op, circuit=self.circuit) for op in self.routes]

    def fan(self, side, pins, first=None, gap=0):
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

    def split(self, src, bits, *fields):
        mapping = [None] * bits
        for i, (_, first, width) in enumerate(fields):
            mapping[first : first + width] = [i] * width
        n = len(fields)
        self.part(
            component("Splitter", *self.place(40 * n, 30 * n), input_bits=bits, fanout=n, mapping=mapping),
            "L" + "R" * n,
            [src] + [name for name, _, _ in fields],
        )

    def join(self, dst, *parts):
        mapping = [i for i, (_, bits) in enumerate(parts) for _ in range(bits)]
        n = len(parts)
        self.part(
            component(
                "Splitter",
                *self.place(30 * n, 40 * n),
                facing="west",
                input_bits=len(mapping),
                fanout=n,
                mapping=mapping,
            ),
            "R" + "L" * n,
            [dst] + [name for name, _ in parts],
        )

    def gate(self, op, dst, *args, bits=1):
        n = len(args)
        pad = 20 * n + 20
        self.part(
            component(
                op + " Gate",
                *self.place(pad, pad),
                bits=bits,
                size="Narrow",
                **({"inputs": n} if n > 1 else {}),
            ),
            "R" + "L" * n,
            [dst, *args],
        )

    def both(self, dst, *args):
        self.gate("AND", dst, *args)

    def either(self, dst, *args):
        self.gate("OR", dst, *args)

    def inv(self, dst, src):
        self.gate("NOT", dst, src)

    def cmp(self, a, b, bits, eq=None, lt=None, gt=None, signed=False):
        self.part(
            component("Comparator", *self.place(), bits=bits, signed=signed), "RLLRR", [eq, a, b, gt, lt]
        )

    def mux(self, dst, select, values, bits=32):
        n = len(values)
        pad = 30 * n + 30
        self.part(
            component(
                "Multiplexer",
                *self.place(pad, pad + 20),
                bits=bits,
                select_bits=n.bit_length() - 1,
                enable=False,
            ),
            "RD" + "L" * n,
            [dst, select, *values],
        )

    def decode(self, select, bits, outputs):
        n = 1 << bits
        self.part(
            component(
                "Decoder",
                *self.place(n * 30 + 10, n * 20 + 40),
                select_bits=bits,
                enable=False,
                three_state=False,
            ),
            "D" + "R" * n,
            [select] + [outputs.get(i) for i in range(n)],
        )

    def negate(self, dst, src):
        self.part(component("Negator", *self.place(), bits=32), "RL", [dst, src])

    def extend(self, dst, src, bits, signed=False):
        self.part(
            component(
                "Bit Extender", *self.place(), in_width=bits, out_width=32, type="sign" if signed else "zero"
            ),
            "RL",
            [dst, src],
        )

    def arithmetic(self, op, dst, a, b, carry=0, high=None):
        self.part(
            component(op, *self.place(160, 160 if high else 70), bits=32), "RLLUD", [dst, a, b, carry, high]
        )

    def shift(self, dst, a, distance, mode):
        shift = {"ll": "logical_left", "lr": "logical_right", "ar": "arithmetic_right"}
        self.part(component("Shifter", *self.place(), bits=32, shift=shift[mode]), "RLL", [dst, a, distance])

    def register(self, q, d, enable, bits=32, label=""):
        x, y = self.place(110, 160)
        self.part(
            component("Register", x, y, bits=bits, trigger="rising", select_high=True, label=label),
            "RLDLLUD",
            [q, d, None, enable, 1, 0, None],
        )
        for dx, side, net in [(-20, "L", "CLK"), (-10, "R", "RST")]:
            self.wire((x + dx, y + 20), (x + dx, y + 130))
            self.tap(x + dx, y + 130, side, net, 1)


def control(c):
    c.column("Instruction fields")
    c.split(
        "IR", 32, ("op", 0, 7), ("dst", 7, 5), ("f", 12, 3), ("src1", 15, 5), ("src2", 20, 5), ("hi", 25, 7)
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


def immediates(c):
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
    for code, name in [(0x23, "st"), (0x63, "br"), (0x37, "lui"), (0x17, "au"), (0x6F, "jal"), (0x33, "reg")]:
        c.cmp("op", code, 7, name)
    c.column("Immediate select")
    c.either("fmt0", "st", "lui", "au", "reg")
    c.either("fmt1", "br", "lui", "au")
    c.either("fmt2", "jal", "reg")
    c.join("fmt", ("fmt0", 1), ("fmt1", 1), ("fmt2", 1))
    c.mux("Imm", "fmt", ["I", "S", "B", "U", "J", 0, 0, 0])


def registers(c):
    c.column("Destination")
    c.decode("rd", 5, {i: f"d{i}" for i in range(1, 32)})
    for i in range(1, 32):
        if i % 8 == 1:
            c.column(f"x{i} – x{min(i + 7, 31)}", 570 if i == 1 else 380)
        c.both(f"we{i}", "WE", f"d{i}")
        c.register(f"x{i}", "WD", f"we{i}")
    c.column("Asynchronous reads", 690)
    for port, select in [("A", "rs1"), ("B", "rs2")]:
        c.mux(port, select, [0] + [f"x{i}" for i in range(1, 32)])


def alu(c):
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


def branch(c):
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


def writeback(c):
    c.column("Register write data")
    c.mux("WB", "WBsel", [0, 0, "Y", "Load", "PC4", "Imm", 0, 0])


DEVICES = ("TTY", "Key", "Cycle", "RTC", "Buzz", "Sys", "Gfx", "VRAM")


def address(c):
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


def ram(c):
    c.column("Little-endian lanes")
    c.split("WDATA", 32, *((f"d{i}", 8 * i, 8) for i in range(4)))
    c.split("BYTE_EN", 4, *((f"be{i}", i, 1) for i in range(4)))
    for i in range(4):
        c.both(f"we{i}", "WE", f"be{i}")
    c.column("64 KiB per lane", 470)
    for i in range(4):
        x, y = c.place(100, 210)
        c.part(
            component(
                "RAM",
                x,
                y,
                bits=8,
                address_bits=16,
                interface="separate",
                simple=False,
                select_high=True,
                label=f"Lane {i}",
            ),
            "RLLDDDD",
            [f"q{i}", "Index", f"d{i}", 1, None, None, 0],
        )
        c.tap(x - 70, y + 40, "D", "CLK", 1, 100)
        c.wire((x - 110, y + 40), (x - 110, y + 100))
        c.tap(x - 110, y + 100, "L", f"we{i}", 1)
    c.column("Read word")
    c.join("RDATA", *((f"q{i}", 8) for i in range(4)))


def lanes(c):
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


def mmio(c):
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


def read_bus(c):
    c.column("Selected read data")
    c.gate("OR", "IO", "Cycle", "RTC", "TTY", "Key", "Pixel", "Buzz", "Sys", bits=32)


def system(c):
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


def counter(c):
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


def panel(c, x, y, width, bus):
    """Eight digits or lamps, MSB on the left. Keep the decimal points dark."""
    pitch = 60 if width == 4 else 40
    c.part(
        component(
            "Splitter",
            x,
            y,
            input_bits=width * 8,
            fanout=8,
            mapping=[7 - i // width for i in range(8 * width)],
        )
    )
    c.tap(x, y, "L", bus, width * 8)
    for i in range(8):
        pin = y - (i + 1) * 10
        lamp = x + 80 + (7 - i) * pitch
        top = y - 140
        if width == 4:
            c.part(
                component(
                    "Hex Digit Display",
                    lamp,
                    top,
                    on_color=[16, 135, 117, 255],
                    off_color=[220, 233, 234, 255],
                )
            )
            c.tap(lamp + 10, top, "D", 0, 1, 10)
        else:
            c.part(component("LED", lamp, top, facing="south", on_color=[28, 189, 148, 255]))
        c.wire((x + 20, pin), (lamp, pin), (lamp, top))


def board(c, definitions, contents, source):
    def device(tool, x, y, sides, nets):
        c.part(
            {"op": "add_plugin", "position": [x, y], "source": source, "tool": tool},
            sides,
            [None if net == "-" else net for net in nets.split()],
        )

    def block(name, x, y, **bindings):
        definition = definitions[name]
        c.part(dict(component("Subcircuit", x, y), circuit_id=definition["id"]))
        height = max(len(pins.split()) for pins in BLOCKS[name][1:])
        c.text(x - 10, y - height * 30 - 40, name)
        rows = {"L": [], "R": []}
        for pin in definition["interface_ports"]:
            dx, dy = pin["offset"]
            net = bindings.pop(pin["label"], pin["label"])
            rows["R" if pin["output"] else "L"].append((x + dx, y + dy, net, pin["bits"]))
        if bindings:
            raise ValueError(f"{name}: unbound pins {bindings}")
        for side, pins in rows.items():
            c.fan(side, pins)

    c.text(430, 20, "LumenOS 1.0     /     RV32IM", 20)
    c.text(1090, 20, "160 × 120     /     RGB332", 16)
    device("ansi_tty", 170, 70, "LLLLLLL", "CLK RST TTY IOWE Off3 WD TxD")
    device("pixel_array", 900, 70, "LLLLLLLLL", "CLK RST Gfx VRAM IOWE BE IOAddr WD PixD")
    device("ext_keyboard", 170, 450, "LLLLRR", "CLK RST Key Sel RxD -")
    device("rtc_clock", 1510, 70, "LLLLR", "CLK RST RTC Sel TimeD")
    device("ext_buzzer", 1510, 320, "LLLLLLR", "CLK RST Buzz IOWE Off2 WD BuzzD")
    c.part(component("Probe", 540, 500, label="Ready", facing="west"))
    c.wire((380, 500), (540, 500))
    c.part(
        component("Clock", 130, 650, label="CLK", label_facing="north", high_ticks=1, low_ticks=1),
        "R",
        ["CLK"],
    )
    c.part(component("Button", 130, 750, label="Reset", label_facing="north"))
    c.part(component("OR Gate", 260, 760, size="Narrow", inputs=2))
    c.wire((130, 750), (230, 750))
    c.tap(230, 770, "L", "REBOOT", 1)
    c.tap(260, 760, "R", "RST", 1)

    panel(c, 440, 800, 4, "HexBus")
    panel(c, 1070, 800, 1, "LedBus")
    c.part(component("LED", 1480, 600, label="HALT"), "L", ["Stopped"])
    for x, label, net, bits in [(890, "HEX", "HexBus", 32), (1160, "LED", "LedBus", 8)]:
        c.part(component("Probe", x, 550, label=label, facing="west", radix="hex"))
        c.tap(x, 550, "L", net, bits)

    block(
        "SysControl",
        1670,
        830,
        EN="Sys",
        WE="IOWE",
        ADDR="Off2",
        WDATA="WD",
        RDATA="SysD",
        HALT="Stopped",
        HEX_OUT="HexBus",
        LED_OUT="LedBus",
    )
    block("CycleCounter", 1670, 1210, EN="Cycle", SEL_HI="Sel", RDATA="TickD")
    block(
        "IORead",
        1670,
        1630,
        Cycle="TickD",
        RTC="TimeD",
        TTY="TxD",
        Key="RxD",
        Pixel="PixD",
        Buzz="BuzzD",
        Sys="SysD",
    )

    c.text(700, 860, "LumenSoC     /     Single-cycle datapath", 18)
    c.x, c.y = 240, 960
    c.register("P", "NextPC", "Run", label="PC")
    c.arithmetic("Adder", "PC4", "P", 4)
    c.split("P", 32, ("Fetch", 2, 16))
    for y, label, data, address in [(1120, "Instruction", "IR", "Fetch"), (1550, "Data", "ROM", "Index")]:
        c.part(
            component(
                "ROM", 670, y, label=label, address_bits=16, bits=32, contents=contents, select_high=True
            ),
            "RLD",
            [data, address, 1],
        )

    block("ControlUnit", 960, 1210)
    block("ImmGen", 960, 1630)
    block("RegFile", 1350, 1240, WD="WB", WE="RegWE")
    block("ALU_RV32IM", 1310, 1680, PC="P")
    block("BranchComp", 220, 2200)
    block("AddressDecode", 600, 2200, PC="P", HALT="Stopped")
    block("DataRAM", 960, 2200, WDATA="WD", BYTE_EN="BE", WE="RamWE", RDATA="RAM")
    block("LoadStoreUnit", 1310, 2200, Store="B", WDATA="WD", BYTE_EN="BE")
    block("MMIODecode", 1670, 2240)
    block("Writeback", 1670, 2760)


def image(path):
    header, *lines = path.read_text(encoding="ascii").splitlines()
    if header != "v2.0 raw" or not 0 < len(lines) <= 65536:
        raise ValueError(f"Expected a 64K-word v2.0 raw image: {path}")
    words = [int(word, 16) for word in lines]
    if len(words) < 65536:
        words.append(0)
    return [[i, w] for i, w in enumerate(words) if i == 0 or w != words[i - 1]]


def migrate(document, path):
    """Ask the Agent's native codec to create a new binary beside its JSON input."""
    with tempfile.NamedTemporaryFile(
        dir=path.parent, suffix=".json", mode="w", encoding="utf-8", delete=False
    ) as file:
        json.dump(document, file, separators=(",", ":"))
    try:
        result = subprocess.run(
            [AGENT, "lrs", "migrate", "--input", file.name, "--output", path],
            check=False,
            stdout=subprocess.PIPE,
            text=True,
            encoding="utf-8",
        )
        if result.returncode:
            raise ValueError(f"lrs migrate: {result.stdout}")
    finally:
        Path(file.name).unlink()


def blank(path):
    # project_open needs a file. Remove this placeholder once the real circuits exist.
    key = "k-" + "0" * 32
    label = {
        "text": "",
        "color": [0, 0, 0],
        "up": "east",
        "font": {"family": "Dialog", "size": 12, "bold": False, "italic": False},
    }
    empty = {
        "display_order": 0,
        "agent_id": key,
        "name": "Empty",
        "label": label,
        "appearance": None,
        "components": [],
        "wires": [],
    }
    migrate(
        {
            "format": "logisim-rs-project",
            "version": 1,
            "main": key,
            "plugin_sources": [],
            "circuits": [empty],
        },
        path,
    )


def canonical_ids(document):
    """Normalize only session-generated identities and their references, by circuit name and item order."""
    names = {}
    circuits = document["circuits"]
    for circuit in circuits:
        name = circuit["name"]
        for group in [[circuit], circuit["components"], circuit["wires"]]:
            for i, item in enumerate(group):
                key = item["agent_id"]
                tag = uuid.uuid5(uuid.NAMESPACE_URL, f"logisim-rs/LumenSoC/{name}/{key[0]}/{i}")
                names[key] = item["agent_id"] = key[:2] + tag.hex
    document["main"] = names[document["main"]]
    for circuit in circuits:
        for part in circuit["components"]:
            kind = part["kind"]
            if isinstance(kind, dict) and "subcircuit" in kind:
                kind["subcircuit"] = names[kind["subcircuit"]]


def construct(run, contents, source):
    names = ["LumenSoC", *BLOCKS]
    empty = run("project_snapshot")["main"]
    changes = patch(run, [{"op": "add_circuit", "name": name} for name in names])
    ids = {change["name"]: change["id"] for change in changes}
    patch(run, [{"op": "set_main_circuit", "id": ids["LumenSoC"]}, {"op": "remove_circuit", "id": empty}])
    sheets = {}
    for name, (builder, inputs, outputs) in BLOCKS.items():
        sheet = sheets[name] = Sheet(ids[name])
        builder(sheet)
        sheet.pins(name, inputs, outputs)
    patch(run, [item for sheet in sheets.values() for item in sheet.parts])
    definitions = {c["name"]: c for c in run("project_snapshot")["circuits"]}
    patch(run, [op for name, sheet in sheets.items() for op in sheet.route(definitions[name])])
    main = Sheet(ids["LumenSoC"])
    board(main, definitions, contents, source)
    patch(run, main.parts)
    top = next(c for c in run("project_snapshot")["circuits"] if c["name"] == "LumenSoC")
    patch(run, main.route(top))
    check(run)
    run("project_save", backup=False)


def build(call, firmware, output):
    # The Agent resolves the parent directory before looking up dependencies.
    output = output.parent.resolve() / output.name
    if output.suffix != ".lrs":
        raise ValueError("Expected a .lrs output path")
    destination = {}
    if output.exists():
        destination["expected_output_sha256"] = hashlib.sha256(output.read_bytes()).hexdigest()
    source = {
        "plugin": "org.logisim-rs.lumen-io",
        "version": "1.0.0",
        "fallback": "",
        "path": Path(os.path.relpath(MODULE, output.parent)).as_posix(),
    }
    # Stage beside the destination to keep the authoritative plugin path relative.
    draft, ready = [output.with_name(f".{uuid.uuid4().hex}.lrs") for _ in range(2)]
    try:
        blank(draft)
        with session(call, draft) as run:
            construct(run, image(firmware), source)
        project = json.loads(subprocess.check_output([AGENT, "lrs", "inspect", "--input", draft]))["data"]
        if project["plugin_sources"] != [source]:
            raise ValueError(f"Non-portable source: {project['plugin_sources']}")
        canonical_ids(project)
        migrate(project, ready)
        with session(call, ready) as run:
            check(run)
            # Use the Agent's locked, hash-checked publication even on a rebuild.
            run("project_convert", output=str(output), backup=False, **destination)
        circuits = project["circuits"]
        parts = sum(len(c["components"]) for c in circuits)
        wires = sum(len(c["wires"]) for c in circuits)
        print(
            f"{output.name}: {len(circuits)} circuits, {parts} components, {wires} wires, "
            f"{output.stat().st_size} bytes, 0 errors, 0 warnings"
        )
    finally:
        for path in (draft, ready):
            path.unlink(missing_ok=True)
            Path(str(path) + ".lock").unlink(missing_ok=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hex", type=Path, default=HERE / "lumenos.hex")
    parser.add_argument("--output", type=Path, default=PROJECT)
    parser.add_argument("--wasm-cache", type=Path)
    args = parser.parse_args()
    with agent(args.wasm_cache) as call:
        build(call, args.hex, args.output)


if __name__ == "__main__":
    main()
