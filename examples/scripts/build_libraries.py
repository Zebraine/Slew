"""Build the reusable course and G16 libraries with Slew's Protocol 2 SDK."""

from __future__ import annotations

import argparse
import hashlib
import json
import shlex
from collections import defaultdict
from collections.abc import Sequence
from functools import partial
from pathlib import Path
from random import Random
from typing import cast

from common import (
    ASSETS,
    EXAMPLES,
    LIBRARY,
    build_checked,
    host,
    load_hex,
    open_project,
    plugin_source,
    sdk,
)

REGS = "◆Regifile"
ALU = "◆ALU"
DECODE = "◆单周期硬布线控制器"
OPERATIONS = "◇运算控制器自动生成"
CONTROL = "◇控制信号自动生成"
STAGES = ("◆IF/ID", "◆ID/EX", "◆EX/MEM", "◆MEM/WB")
BANK = "G16 registers"
G_ALU = "G16 ALU"
CPU = "G16 CPU"
IO = "G16 memory and IO"
PANEL = "G16 peripheral bench"
VALIDATOR = "G16 instruction decode"
ENABLE = "EN(低电平有效)"
FLUSH = "气泡"
STROBES = {16: "LD", 17: "ST", 18: "BZ", 19: "BNZ", 20: "JMP", 21: "JAL", 22: "JR", 31: "HALT"}
FLAGS = ("RegWrite", "MemToReg", "MemWrite", "ALuSrc", "rs2Fwd", "rs1Fwd", "PredictJump")

# Declare Pins in interface order. A leading > marks an output, :N a bus.
# Both unqualified IR outputs of IF/ID present the same register Q.
PINS = {
    REGS: "R1#:5 >R1:32 Din:32 W#:5 >R2:32 WE R2#:5 Clk",
    ALU: '>"Result 2":32 >≥ >Result:32 >< X:32 >Equal Y:32 AluOP:4',
    DECODE: '>ecall >MemToReg >ALU_OP:4 >Jalr >ALU_SRC >JAL "" >S_type OP:5 >RegWrite >Beq Funct:5 >Bne >MemWrite >uret',
    OPERATIONS: ">S1 OP3 >S2 OP5 F12 OP6 >S0 F30 OP4 >S3 F25 OP2 F13 F14",
    CONTROL: "OP6 >BNE F13 >RegWrite >S_Type F14 OP5 F25 >JALR OP2 >ecall >ALU_SRC >MemToReg >MemWrite OP4 F12 F30 >BEQ OP3 >JAL",
    STAGES[0]: "PredictJump >PC:32 EN(低电平有效) >IR:32 >PredictJump 气泡 PC:32 IR:32 CLK >IR:32",
    STAGES[1]: (
        ">rs2Fwd:2 >PredictJump ALUOP:4 >Reserved1:32 >PC:32 >ALUOP:4 >MemWrite ALuSrc CLK "
        ">Imm32:32 RegWrite 气泡 >RS1:32 RS2:32 >指令译码信号:10 >IR:32 PC:32 >RS2:32 IR:32 "
        ">rs1Fwd:2 MemToReg >MemToReg >WriteReg#:5 MemWrite 指令译码信号:10 Reserved1:32 "
        "rs2Fwd:2 RS1:32 >RegWrite rs1Fwd:2 >ALuSrc WriteReg#:5 >Reserved2:32 EN(低电平有效) "
        "Imm32:32 PredictJump Reserved2:32"
    ),
    STAGES[2]: (
        "PC:32 RegWrite 指令译码信号:10 WriteReg#:5 Reserved1:32 >WriteReg#:5 >指令译码信号:10 "
        "MemToReg IR:32 >WriteData:32 >IR:32 气泡 >PC:32 WriteData:32 Reserved2:32 >Reserved2:32 "
        ">MemWrite >MemToReg >RegWrite AluResult:32 >Reserved1:32 MemWrite CLK EN(低电平有效) >AluResult:32"
    ),
    STAGES[3]: (
        "MemData:32 IR:32 CLK >Reserved2:32 WriteReg#:5 >PC:32 >MemData:32 气泡 RegWrite "
        "Reserved2:32 MemToReg AluResult:32 Reserved1:32 >AluResult:32 >MemToReg EN(低电平有效) "
        ">IR:32 >指令译码信号:10 >WriteReg#:5 指令译码信号:10 >RegWrite PC:32 >Reserved1:32"
    ),
    VALIDATOR: "ir:32 >valid >writes >LD >ST >BZ >BNZ >JMP >JAL >JR >HALT",
    PANEL: "CLK RESET ADDR:16 WDATA:16 WR >RDATA:16 >DEBUG:16",
    BANK: "CLK RESET WE DEST:3 RA:3 RB:3 WDATA:16 >A:16 >B:16",
    G_ALU: "OP:5 A:16 B:16 IMM:16 >RESULT:16",
    CPU: "CLK RESET INST:32 RDATA:16 >PC:16 >ADDR:16 >WDATA:16 >RD >WR >HALTED >FAULT >EXEC",
    IO: (
        "CLK RESET ADDR:16 WDATA:16 WR KEY_HELD:8 KEY:3 KEY_DOWN KEY_VALID "
        ">RDATA:16 >X:5 >Y:5 >COLOR:8 >DEBUG:16 >KEY_ACK >KEY_CLEAR >WRITE >CLEAR >PRESENT"
    ),
}
TITLES = {REGS: "Registers", DECODE: "Decode", OPERATIONS: "ALU decode", CONTROL: "Control"}
ORDER = [
    "PC",
    "IR",
    "RS1",
    "RS2",
    "AluResult",
    "WriteData",
    "MemData",
    "Imm32",
    "Reserved1",
    "Reserved2",
    "WriteReg#",
    "ALUOP",
    "指令译码信号",
    "RegWrite",
    "MemWrite",
    "MemToReg",
    "ALuSrc",
    "rs1Fwd",
    "rs2Fwd",
    "PredictJump",
]


class Sheet:
    """Collect named nets as components are placed. Route each physical net once."""

    def __init__(self, c: sdk.CircuitBuilder, name: str):
        self.c, self.name = c, name
        self.nets: dict[str, list[sdk.PortRef]] = defaultdict(list)
        self.inputs: dict[str, int] = {}
        sides: dict[sdk.Facing, list[tuple[str, sdk.ComponentRef]]] = defaultdict(list)
        specs = shlex.split(PINS[name])
        fields = [n for n in ORDER if any(spec.partition(":")[0] == n for spec in specs)]
        for spec in specs:
            output = spec.startswith(">")
            label, _, width = spec.removeprefix(">").partition(":")
            bits = int(width or 1)
            three = output and not name.startswith("G16")
            if name in STAGES[1:] and label in FLAGS:
                three = True
            down = (name == STAGES[0] and label == FLUSH) or (name in STAGES[1:] and label == ENABLE)
            at = (0, 0)
            if name in STAGES:
                if label in (FLUSH, ENABLE, "CLK"):
                    at = ({FLUSH: 290, ENABLE: 570, "CLK": 850}[label], 100)
                else:
                    y = 260 + 180 * fields.index(label)
                    at = (1040, y + 90 * len(self.nets[f"Q.{label}"])) if output else (180, y - 10)
            pin = c.add(
                "Pin",
                at,
                bits=bits,
                label=label,
                output=output,
                facing="west" if output else "east",
                props={"three_state": three, "pull": "down" if down else "none"},
            )
            side: sdk.Facing = "east" if output else "west"
            if label.upper() == "CLK":
                side = "south"
            elif label in (FLUSH, ENABLE, "AluOP", "WE", "RESET"):
                side = "north"
            sides[side].append((label, pin))
            if not output:
                self.inputs[label] = bits
            net = f"Q.{label}" if output and name in STAGES else label or "return"
            self.nets[net].append(pin[0])
        width = 320 if name in STAGES else 260
        height = 40 * (1 + max(3, len(sides["east"]), len(sides["west"])))
        ports = []
        for side, pins in sides.items():
            if name in STAGES:
                pins.sort(key=lambda item: ORDER.index(item[0]) if item[0] in ORDER else len(ORDER))
            step = 40 if side in ("east", "west") else width // (len(pins) + 1) // 10 * 10
            for i, (_, p) in enumerate(pins, 1):
                ports.append(sdk.AppearancePort(p, side, i * step))
        c.set_appearance(
            width=width, height=height, title=TITLES.get(name, name.lstrip("◆")), pin_labels=True, ports=ports
        )

    def connect(self, part: sdk.ComponentRef, **ports: str) -> None:
        for port, net in ports.items():
            self.nets[net].append(part[port])

    def part(self, kind: str, ports: dict[str, str], **props: object) -> None:
        self.connect(self.c.add(kind, (0, 0), props=cast(sdk.DocumentProperties, props)), **ports)

    def const(self, value: int, bits: int = 1) -> str:
        net = f"const{len(self.nets)}"
        self.nets[net].append(self.c.add("Constant", (0, 0), bits=bits, value=value)[0])
        return net

    def gate(self, op: str, result: str, *src: str, bits: int = 1, mask: int = 0) -> str:
        ports = {f"in{i}": n for i, n in enumerate(src)}
        props = {} if op == "NOT" else {"inputs": len(src), "negation_mask": mask}
        self.part(f"{op} Gate", {**ports, "out": result}, bits=bits, size="Narrow", **props)
        return result

    def eq(self, name: str, bus: str, value: int, bits: int) -> str:
        self.part("Comparator", {"a": bus, "b": self.const(value, bits), "eq": name}, bits=bits, signed=False)
        return name

    def mux(self, result: str, sel: str, values: Sequence[str], bits: int) -> str:
        ports = {f"in{i}": v for i, v in enumerate(values)}
        self.part(
            "Multiplexer",
            {**ports, "out": result, "sel": sel},
            bits=bits,
            select_bits=len(values).bit_length() - 1,
            enable=False,
        )
        return result

    def split(self, bus: str, *fields: tuple[str | None, int]) -> None:
        """Low field first. Splitters also pack small signals into one bus."""
        ports = {"combined": bus}
        mapping: list[int | None] = []
        for net, width in fields:
            index = len(ports) - 1
            if net is not None:
                ports[f"split{index}"] = net
            mapping.extend([index if net is not None else None] * width)
        self.part("Splitter", ports, input_bits=len(mapping), fanout=len(ports) - 1, mapping=mapping)

    def register(self, q: str, data: str, enable: str, bits: int, label: str = "") -> None:
        self.nets[q].append(self.c.add("Pull Resistor", (0, 0), props={"pull": "0"})[0])
        self.part(
            "Register",
            {
                "q": q,
                "d": data,
                "en": enable,
                "clk": "CLK",
                "sel": self.const(1),
                "pre": self.const(0),
                "clr": "RESET",
            },
            bits=bits,
            trigger="rising",
            select_high=True,
            label=label,
        )

    def instance(self, child: int, **bindings: str) -> None:
        self.connect(self.c.add_subcircuit(child, (0, 0)), **bindings)

    def route(self) -> None:
        requests = []
        for name, ports in self.nets.items():
            if len(ports) < 2:
                raise ValueError(f"Unbound net {self.name} {name}")
            # Prefer wires on dense multiplexer, splitter and register ports.
            direct = self.name not in (CPU, IO) or any(
                str(port.port).startswith(("in", "split"))
                or port.port in ("en", "pre", "sel", "clr", "d", "clk")
                for port in ports
            )
            requests.append(
                sdk.NetSpec(
                    ports,
                    style="wire" if direct else "auto",
                    name=None if direct else name,
                    name_mode="automatic",
                    allow_reverse=True,
                )
            )
        if self.name not in STAGES:
            self.c.layout(
                requests,
                config=sdk.LayoutConfig(
                    column_gap=180,
                    row_gap=80,
                    avoid_labels="estimated",
                    connectivity="explicit",
                    single_fanout="nearby_or_flow",
                ),
            )
        self.c.route_nets(requests, order="optimized", avoid_labels="estimated")


def register_file(s: Sheet) -> None:
    device = s.c.add_plugin(
        plugin_source("course", LIBRARY / "course-core.lrs"),
        "register-file",
        (0, 0),
        props={"trigger": "rising"},
    )
    s.connect(
        device,
        a="R1",
        b="R2",
        w="Din",
        clock="Clk",
        enable="WE",
        write="W#",
        **{"read-a": "R1#", "read-b": "R2#"},
    )


def shifts(s: Sheet, x: str, amount: str, bits: int) -> list[str]:
    results = ["sll", "sra", "srl"]
    for dst, mode in zip(results, ("logical_left", "arithmetic_right", "logical_right"), strict=True):
        s.part("Shifter", {"out": dst, "a": x, "shift": amount}, bits=bits, shift=mode)
    return results


def comparisons(s: Sheet, x: str, y: str, bits: int) -> None:
    for signed, name in ((True, "slt"), (False, "sltu")):
        ports = {"a": x, "b": y, "lt": name}
        if signed and bits == 32:
            ports["eq"] = "Equal"
        s.part("Comparator", ports, bits=bits, signed=signed)
        s.split(name + "Word", (name, 1), (s.const(0, bits - 1), bits - 1))


def course_alu(s: Sheet) -> None:
    s.split("Y", ("amount", 5), (None, 27))
    values = shifts(s, "X", "amount", 32)
    s.part(
        "Multiplier", {"a": "X", "b": "Y", "out": "product", "high": "high", "cin": s.const(0, 32)}, bits=32
    )
    s.part(
        "Divider",
        {"a": "X", "b": "Y", "out": "quotient", "rem": "remainder", "upper": s.const(0, 32)},
        bits=32,
    )
    s.part("Adder", {"a": "X", "b": "Y", "out": "sum", "cin": s.const(0)}, bits=32)
    s.part("Subtractor", {"a": "X", "b": "Y", "out": "diff", "bin": s.const(0)}, bits=32)
    values += ["product", "quotient", "sum", "diff"]
    values += [s.gate(op, op, "X", "Y", bits=32) for op in ("AND", "OR", "XOR", "NOR")]
    comparisons(s, "X", "Y", 32)
    values += ["sltWord", "sltuWord"] + [s.const(0, 32)] * 3
    s.mux("Result", "AluOP", values, 32)
    s.mux("Result 2", "AluOP", [s.const(0, 32)] * 3 + ["high", "remainder"] + [s.const(0, 32)] * 11, 32)
    s.mux("<", "AluOP", [s.const(0)] * 11 + ["slt", "sltu"] + [s.const(0)] * 3, 1)
    s.gate("NOT", "≥", "<")


OP = [f"OP{i}" for i in range(2, 7)]
FUNCT = ["F12", "F13", "F14", "F25", "F30"]


def decoder(s: Sheet) -> None:
    s.split("opcode", *((bit, 1) for bit in OP))
    s.split("function", *((bit, 1) for bit in FUNCT[:3]))
    # F25 is reserved. The control decoder also ignores F30.
    del s.nets["F25"]
    if s.name == CONTROL:
        del s.nets["F30"]
        for code, name in {
            0: "load",
            4: "imm",
            8: "store",
            12: "reg",
            13: "upper",
            24: "branch",
            25: "jumpReg",
            27: "jump",
            28: "system",
        }.items():
            s.eq(name, "opcode", code, 5)
        # The output gates report E for undecidable opcodes. A bare
        # comparator would instead expose X for all-unknown inputs.
        for output, raw in {
            "MemToReg": "load",
            "S_Type": "store",
            "MemWrite": "store",
            "JALR": "jumpReg",
            "JAL": "jump",
            "ecall": "system",
        }.items():
            s.gate("OR", output, raw, raw)
        s.gate("OR", "RegWrite", "reg", "imm", "load", "upper", "jump", "jumpReg")
        s.gate("OR", "ALU_SRC", "imm", "load", "store", "upper", "jumpReg")
        for f, name in enumerate(("BEQ", "BNE")):
            s.gate("AND", name, "branch", s.eq(f"f{f}", "function", f, 3))
        return
    for code, name in {
        0: "load",
        4: "imm",
        8: "store",
        12: "reg",
        13: "upper",
        24: "branch",
        25: "jalr",
    }.items():
        s.eq(name, "opcode", code, 5)
    s.gate("OR", "math", "reg", "imm")
    for f in (0, 2, 3, 4, 5, 6, 7):
        s.gate("AND", f"op{f}", "math", s.eq(f"f{f}", "function", f, 3))
    s.gate("AND", "sub", "reg", "f0", "F30")
    s.gate("AND", "subMode", "reg", "F30")
    s.gate("AND", "add", "op0", "subMode", mask=2)
    s.gate("AND", "sra", "op5", "F30")
    s.gate("AND", "srl", "op5", "F30", mask=2)
    s.gate("OR", "address", "add", "load", "store", "jalr", "upper")
    s.gate("OR", "S0", "address", "op7", "op4", "op2", "sra", "branch")
    s.gate("OR", "S1", "sub", "op7", "op2", "srl", "branch")
    s.gate("OR", "S2", "address", "sub", "op7", "op3")
    s.gate("OR", "S3", "op6", "op4", "op2", "op3", "branch")


def controller(s: Sheet, ids: dict[str, int]) -> None:
    for bus, labels in [("OP", OP), ("Funct", FUNCT)]:
        s.split(bus, *((n, 1) for n in labels))
    shared = {n: n for n in OP + FUNCT}
    alu = {f"S{i}": f"S{i}" for i in range(4)}
    s.instance(ids[OPERATIONS], **shared, **alu)
    s.split("ALU_OP", *((n, 1) for n in alu))
    s.instance(
        ids[CONTROL],
        **shared,
        BEQ="Beq",
        BNE="Bne",
        MemToReg="MemToReg",
        JALR="Jalr",
        JAL="JAL",
        ALU_SRC="ALU_SRC",
        RegWrite="RegWrite",
        S_Type="S_type",
        MemWrite="MemWrite",
        ecall="system",
    )
    s.gate("AND", "ecall", "return", "system", mask=1)
    s.gate("AND", "uret", "return", "system")


def stage(s: Sheet, batch: sdk.EditBatch) -> None:
    """Stall holds all lanes. A bubble clears prediction but retains IF/ID PC and IR."""

    c = s.c
    for net, x in [(FLUSH, 290), (ENABLE, 570)]:
        s.nets[net].append(c.add("Pull Resistor", (x + 50, 100), props={"pull": "0"})[0])
    s.connect(c.add("NOT Gate", (690, 100)), out="advance", in0=ENABLE)
    if s.name == STAGES[0]:
        s.connect(
            c.add("AND Gate", (460, 340), props={"inputs": 2, "negation_mask": 2}),
            out="loadFetch",
            in0="advance",
            in1=FLUSH,
        )
    fields = [name for name in ORDER if name in s.inputs]
    if set(fields) != s.inputs.keys() - {ENABLE, FLUSH, "CLK"}:
        raise ValueError(f"Unplaced lanes in {s.name}")
    for n, net in enumerate(fields):
        bits = s.inputs[net]
        y = 260 + 180 * n
        q = f"Q.{net}"
        if net == "指令译码信号" or (net in FLAGS and s.name != STAGES[0]):
            s.nets[net].append(c.add("Pull Resistor", (230, y - 10), props={"pull": "0"})[0])
        if s.name == STAGES[0] and net in ("PC", "IR"):
            data, enable = net, "loadFetch"
        else:
            data, enable = f"next.{net}", "advance"
            mux = c.add("Multiplexer", (470, y), bits=bits, props={"select_bits": 1, "enable": False})
            zero = c.add("Constant", (400, y + 40), bits=bits, value=0)
            s.nets[f"zero.{net}"] = [zero[0], mux["in1"]]
            s.connect(mux, sel=FLUSH, in0=net, out=f"next.{net}")
        reg = c.add("Register", (760, y), bits=bits, props={"trigger": "rising", "select_high": True})
        s.connect(reg, q=q, d=data, en=enable, clk="CLK")
        for port, at, value in [
            ("sel", (660, y - 40), 1),
            ("pre", (750, y - 50), 0),
            ("clr", (810, y + 50), 0),
        ]:
            s.nets[f"{port}.{net}"] = [c.add("Constant", at, bits=1, value=value)[0], reg[port]]
        s.nets[q].append(c.add("Pull Resistor", (920, y), props={"pull": "0"})[0])
    for x, width, title in [
        (30, 500, "01    Inputs and bubble selection"),
        (550, 340, "02    Enabled registers"),
        (910, 290, "03    Outputs"),
    ]:
        batch.patch.add_frame(
            (x, 160), width=width, height=len(fields) * 180 + 60, label=title, owner=c.selector
        )


def arithmetic(s: Sheet, result: str, a: str, b: str, *, subtract: bool = False) -> str:
    s.part(
        "Subtractor" if subtract else "Adder",
        {"out": result, "a": a, "b": b, "bin" if subtract else "cin": s.const(0)},
        bits=16,
    )
    return result


def g16_registers(s: Sheet) -> None:
    words = [s.const(0, 16)]
    for i in range(1, 8):
        name = f"r{i}"
        enable = s.gate("AND", f"write{i}", "WE", s.eq(f"dest{i}", "DEST", i, 3))
        s.register(name, "WDATA", enable, 16, name)
        words.append(name)
    for port in ("A", "B"):
        s.mux(port, "R" + port, words, 16)


def g16_alu(s: Sheet) -> None:
    s.split("B", ("amount", 4), (None, 12))
    shifts(s, "A", "amount", 16)
    comparisons(s, "A", "B", 16)
    arithmetic(s, "sum", "A", "B")
    arithmetic(s, "difference", "A", "B", subtract=True)
    arithmetic(s, "immediate", "A", "IMM")
    for op in ("AND", "OR", "XOR"):
        s.gate(op, op, "A", "B", bits=16)
        s.gate(op, op + "I", "A", "IMM", bits=16)
    # The first sixteen opcodes map directly to the ALU result mux.
    s.split("OP", ("low", 4), ("other", 1))
    s.mux(
        "value",
        "low",
        [
            s.const(0, 16),
            "IMM",
            "sum",
            "difference",
            "AND",
            "OR",
            "XOR",
            "sll",
            "srl",
            "sra",
            "sltuWord",
            "sltWord",
            "immediate",
            "ANDI",
            "ORI",
            "XORI",
        ],
        16,
    )
    s.mux("RESULT", "other", ["value", s.const(0, 16)], 16)


def g16_decoder(s: Sheet) -> None:
    s.split("ir", (None, 27), ("op", 5))
    # Each format lists opcodes and the mask of unused instruction bits.
    formats = {
        "none": ([0, 31], 0x07FFFFFF),
        "ri": ([1, 21], 0x00FF0000),
        "rrr": (list(range(2, 12)), 0x0003FFFF),
        "rri": (list(range(12, 18)), 0x001F0000),
        "ai": ([18, 19], 0x071F0000),
        "i": ([20], 0x07FF0000),
        "a": ([22], 0x071FFFFF),
    }
    # Two small combinational lookup tables select the reserved-bit mask and
    # one-hot control strobes. Unassigned opcodes have no valid bit.
    masks = [0] * 32
    controls = [0] * 32
    strobes = list(STROBES)
    for form, (opcodes, mask) in formats.items():
        for op in opcodes:
            masks[op] = mask
            controls[op] = 1 | (2 if form in {"ri", "rrr", "rri"} else 0)
            if op in strobes:
                controls[op] |= 4 << strobes.index(op)
    for name, bits, words in [("mask", 32, masks), ("controls", 10, controls)]:
        lut = s.c.add("ROM", (0, 0), bits=bits, label=name, props={"address_bits": 5, "select_high": True})
        s.c.write_rom(lut, address=0, mode="replace", words=words)
        s.connect(lut, addr="op", data=name, sel=s.const(1))
        s.nets[name].append(s.c.add("Pull Resistor", (0, 0), props={"pull": "0"})[0])
    s.split("controls", ("assigned", 1), ("writes", 1), *((strobe, 1) for strobe in STROBES.values()))
    s.gate("AND", "unused", "ir", "mask", bits=32)
    s.gate("AND", "valid", "assigned", s.eq("zero", "unused", 0, 32))


def g16_cpu(s: Sheet, ids: dict[str, int]) -> None:
    # Fetch, then execute. A reserved field must be zero even for a valid opcode.
    s.gate("NOR", "run", "HALTED", "FAULT", "RESET")
    s.gate("AND", "execute", "run", "EXEC")
    s.gate("AND", "fetch", "run", "EXEC", mask=2)
    s.register("ir", "INST", "fetch", 32, "IR")
    s.register("EXEC", s.gate("NOT", "toggle", "EXEC"), "run", 1, "Phase")
    s.split("ir", ("imm", 16), (None, 2), ("b", 3), ("a", 3), ("d", 3), ("op", 5))
    s.instance(
        ids[VALIDATOR],
        ir="ir",
        valid="valid",
        writes="writes",
        **{strobe: strobe for strobe in STROBES.values()},
    )
    s.gate("AND", "commit", "execute", "valid")
    s.register("HALTED", s.const(1), s.gate("AND", "stop", "commit", "HALT"), 1, "Halt")
    s.register("FAULT", s.const(1), s.gate("AND", "bad", "execute", "valid", mask=2), 1, "Fault")
    s.gate("AND", "RD", "commit", "LD")
    s.gate("AND", "WR", "commit", "ST")
    s.gate("AND", "we", "commit", "writes", "ST", mask=4)
    arithmetic(s, "next", "PC", s.const(1, 16))
    s.mux("rb", "ST", ["b", "d"], 3)
    s.mux("link", "JAL", ["result", "next"], 16)
    s.mux("writeback", "LD", ["link", "RDATA"], 16)
    s.instance(
        ids[BANK],
        CLK="CLK",
        RESET="RESET",
        WE="we",
        DEST="d",
        RA="a",
        RB="rb",
        WDATA="writeback",
        A="va",
        B="WDATA",
    )
    s.instance(ids[G_ALU], OP="op", A="va", B="WDATA", IMM="imm", RESULT="result")
    arithmetic(s, "ADDR", "va", "imm")
    s.eq("zero", "va", 0, 16)
    s.gate("AND", "bz", "BZ", "zero")
    s.gate("AND", "bnz", "BNZ", "zero", mask=2)
    s.gate("OR", "jump", "bz", "bnz", "JMP", "JAL")
    s.mux("target", "jump", ["next", "imm"], 16)
    s.mux("nextPC", "JR", ["target", "va"], 16)
    s.register("PC", "nextPC", s.gate("AND", "advance", "commit", "HALT", mask=2), 16, "PC")


def g16_io(s: Sheet) -> None:
    s.gate("AND", "write", "WR", "RESET", mask=2)
    s.split("ADDR", ("offset", 12), ("page", 4))
    s.eq("ram", "page", 0, 4)
    s.part(
        "RAM",
        {
            "data": "word",
            "addr": "offset",
            "in": "WDATA",
            "sel": s.const(1),
            "clk": "CLK",
            "str": s.gate("AND", "store", "write", "ram"),
            "clr": "RESET",
        },
        bits=16,
        address_bits=12,
        select_high=True,
        interface="separate",
        simple=False,
        label="RAM",
    )
    s.nets["word"].append(s.c.add("Pull Resistor", (0, 0), props={"pull": "0"})[0])
    # Each command and keyboard handshake lasts one cycle.
    addresses = {
        "held": 0x00,
        "event": 0x01,
        "ack": 0x02,
        "clear": 0x03,
        "X": 0x10,
        "Y": 0x11,
        "COLOR": 0x12,
        "cmd": 0x13,
        "timer": 0x20,
        "random": 0x21,
        "DEBUG": 0x30,
    }
    for key, offset in addresses.items():
        s.eq("at." + key, "ADDR", 0xFF00 + offset, 16)

    def store(key: str) -> str:
        return s.gate("AND", "store." + key, "write", "at." + key)

    for width in (3, 5, 8):
        s.split("WDATA", (f"low{width}", width), (None, 16 - width))
    for key, bits in [("X", 5), ("Y", 5), ("COLOR", 8), ("DEBUG", 16)]:
        s.register(key, f"low{bits}" if bits < 16 else "WDATA", store(key), bits, key.lower())
    s.mux("command", store("cmd"), [s.const(0, 3), "low3"], 3)
    s.register("strobe", "command", s.const(1), 3, "command")
    s.split("strobe", ("WRITE", 1), ("clear", 1), ("present", 1))
    s.register("KEY_ACK", store("ack"), s.const(1), 1, "key_ack")
    s.register("release", store("clear"), s.const(1), 1, "key_clear")
    for net, dst in [("release", "KEY_CLEAR"), ("clear", "CLEAR"), ("present", "PRESENT")]:
        s.gate("OR", dst, net, "RESET")
    arithmetic(s, "increment", "timer", s.const(1, 16))
    s.register("timer", "increment", s.const(1), 16, "timer")
    s.part(
        "Random Generator",
        {"q": "random", "en": s.const(1), "clk": "CLK", "clr": "RESET"},
        bits=16,
        trigger="rising",
        random_seed=12345,
        label="random",
    )
    s.split("event", ("KEY", 3), ("KEY_DOWN", 1), (s.const(0, 11), 11), ("KEY_VALID", 1))
    s.split("held", ("KEY_HELD", 8), (s.const(0, 8), 8))
    for key, bits in [("X", 5), ("Y", 5), ("COLOR", 8)]:
        s.split(key + "16", (key, bits), (s.const(0, 16 - bits), 16 - bits))
    data = s.const(0, 16)
    for key in ("DEBUG", "random", "timer", "COLOR", "Y", "X", "event", "held"):
        value = key + "16" if key in ("X", "Y", "COLOR") else key
        data = s.mux("read." + key, "at." + key, [data, value], 16)
    s.mux("RDATA", "ram", [data, "word"], 16)


def g16_panel(s: Sheet, ids: dict[str, int]) -> None:
    """Private interactive bus fixture. The board owns the actual plugin instances."""
    output = LIBRARY / "g16-core.lrs"
    keyboard = s.c.add_plugin(
        plugin_source("input", output), "keyboard", (0, 0), props={"trigger": "falling"}
    )
    screen = s.c.add_plugin(plugin_source("display", output), "framebuffer16", (0, 0))
    ports = "CLK RESET ADDR WDATA WR KEY_HELD KEY KEY_DOWN KEY_VALID RDATA X Y COLOR DEBUG KEY_ACK KEY_CLEAR WRITE CLEAR PRESENT"
    s.instance(ids[IO], **{n: n for n in ports.split()})
    s.connect(
        keyboard,
        clock="CLK",
        read="KEY_ACK",
        clear="KEY_CLEAR",
        held="KEY_HELD",
        channel="KEY",
        pressed="KEY_DOWN",
        valid="KEY_VALID",
    )
    s.connect(
        screen,
        clock=s.gate("NOT", "pixelClock", "CLK"),
        x="X",
        y="Y",
        color="COLOR",
        write="WRITE",
        clear="CLEAR",
        present="PRESENT",
    )


LIBRARIES = {
    "course-core": (REGS, ALU, OPERATIONS, CONTROL, DECODE),
    "course-pipeline": STAGES,
    "g16-core": (BANK, G_ALU, VALIDATOR, CPU, IO, PANEL),
}


def construct(project: sdk.Project, names: Sequence[str]) -> None:
    ids = {names[0]: 1}
    patch = sdk.PatchBuilder()
    for name in names[1:]:
        patch.add_circuit(name)
    for name, change in zip(names[1:], project.patch(patch)["changes"], strict=True):
        if change["op"] != "add_circuit":
            raise ValueError(change)
        ids[name] = change["id"]
    for name in names:
        policy = (
            sdk.RoutingPolicy(
                preset="low_crossing",
                tunnel_policy="auto",
                max_wire_span=1600,
                max_fanout_direct=8,
                max_crossings=12,
                forbid_dangling=True,
            )
            if name in (CPU, IO)
            else sdk.RoutingPolicy(preset="low_crossing", forbid_dangling=True)
        )
        with project.edit(policy=policy) as batch:
            sheet = Sheet(batch.circuit(ids[name]), name)
            if name in (OPERATIONS, CONTROL):
                sheet.c.set_visibility("private")
                decoder(sheet)
            elif name == DECODE:
                controller(sheet, ids)
            elif name == REGS:
                register_file(sheet)
            elif name == ALU:
                course_alu(sheet)
            elif name in STAGES:
                stage(sheet, batch)
            elif name == BANK:
                g16_registers(sheet)
            elif name == G_ALU:
                g16_alu(sheet)
            elif name == VALIDATOR:
                sheet.c.set_visibility("private")
                g16_decoder(sheet)
            elif name == CPU:
                g16_cpu(sheet, ids)
            elif name == IO:
                g16_io(sheet)
            elif name == PANEL:
                sheet.c.set_visibility("private")
                g16_panel(sheet, ids)
            sheet.route()


def stimuli(name: str, pins: list[sdk.InterfacePort]) -> list[tuple[str, int | None]]:
    """Clock inputs are Pins. Sample setup, rising and falling edges separately."""
    events: list[tuple[str, int | None]] = []
    clock = "Clk" if name == REGS else "CLK"

    def cycle(inputs: dict[str, int | None]) -> None:
        events.extend(inputs.items())
        events.extend(((clock, 1), (clock, 0)))

    rng = Random(42)
    if name in STAGES:
        data = {
            p["label"]: p["bits"]
            for p in pins
            if not p["output"] and p["label"] not in (clock, ENABLE, FLUSH)
        }
        for i in range(32):
            values: dict[str, int | None] = {key: rng.getrandbits(bits) for key, bits in data.items()}
            if i == 30 and name != STAGES[0]:
                values.update({k: None for k in FLAGS if k in data})
            # Capture, stall, stall with a pending bubble, then flush.
            values[ENABLE] = int(i % 6 in (1, 2))
            values[FLUSH] = int(i % 6 in (2, 3))
            cycle(values)
    elif name == REGS:
        for i in range(96):
            cycle(
                {
                    "Din": rng.getrandbits(32),
                    "W#": i % 32,
                    "R1#": i % 32,
                    "R2#": (i - 1) % 32,
                    "WE": int(i < 64),
                }
            )
    elif name == BANK:
        for i in range(48):
            cycle(
                {
                    "RESET": int(i in (0, 30)),
                    "WE": int(i % 3 != 0),
                    "WDATA": rng.getrandbits(16),
                    "RA": i % 8,
                    "RB": (i - 1) % 8,
                    "DEST": i % 8,
                }
            )
    elif name == IO:
        addresses = [
            0,
            1,
            0x0FFF,
            0x1000,
            0xFF00,
            0xFF01,
            0xFF02,
            0xFF03,
            0xFF10,
            0xFF11,
            0xFF12,
            0xFF13,
            0xFF20,
            0xFF21,
            0xFF30,
        ]
        for i, addr in enumerate(addresses * 4):
            cycle(
                {
                    "ADDR": addr,
                    "WDATA": rng.getrandbits(16),
                    "WR": int(i < len(addresses) * 2),
                    "RESET": int(i in (0, 45)),
                    "KEY_HELD": rng.getrandbits(8),
                    "KEY": i % 8,
                    "KEY_DOWN": i % 2,
                    "KEY_VALID": 1,
                }
            )
    elif name == CPU:

        def instruction(word: int) -> None:
            cycle({"RESET": 0, "INST": word, "RDATA": 0xBEEF})
            cycle({"INST": 0})

        cycle({"RESET": 1})
        for word in load_hex(ASSETS / "cpu-demo.hex"):
            instruction(word)
        for op in range(32):
            cycle({"RESET": 1})
            instruction(op << 27)
            instruction((op << 27) | 0x00010000)  # Reserved bit, even on an otherwise valid opcode.
    else:
        raise ValueError(name)
    return events


def clocked_trace(
    project: sdk.Project,
    name: str,
    pins: list[sdk.InterfacePort],
    events: list[tuple[str, int | None]],
) -> list[list[str]]:
    inputs = {p["label"]: p["pin"] for p in pins if not p["output"]}
    watch: list[sdk.Watch] = [p["pin"] for p in pins if p["output"]]
    steps = [sdk.step.set_input(inputs[k], v, unknown=True if v is None else None) for k, v in events]
    result = project.simulation.test(steps, circuit=name, watch=watch, trace_window=len(steps) + 1)
    trace = result.get("trace", [])
    if (
        not result["passed"]
        or result["fault"]
        or len(trace) != len(steps) + 1
        or any(not row["settled"] for row in trace)
    ):
        raise ValueError(f"Incomplete trace for {name} {result['failure']}")
    return [row["values"] for row in trace]


# Recorded from the original native definitions at 1795b92a. These checks
# stay available in distributions without the original boards. The digest
# covers the ordered Pin contract and every four-state output in each sample.
BASELINES = {
    REGS: "fa2ff9bde023c916e7851f212e2cc76ea7bb62b527514a112c27bea4dbd89c6d",
    ALU: "7aae4b9f2cb8a1eeb863c41be649fccfc29d4c6f25f7a3c93fa202f57aa3d404",
    OPERATIONS: "15f448718fedf36ba8d7dfbe102ddbbbebffa1643ad00388eadb93eed5adddf3",
    CONTROL: "273750fd2e9aea922895b533e8c49fc1588b8555377d86da9ace7c09aa0806a7",
    DECODE: "bceab675000bf5bbf62459ea8649956051808e7da9c00d561bb9dc6a7baf1ba4",
    STAGES[0]: "9e7d49dc24249bc8f281059956bce56c6548f025f05d30f924e96ac2a84ee344",
    STAGES[1]: "77529df428b7d24f7d23fb9ca31bc437229063f22bdd00133d7a60f5ce623c4f",
    STAGES[2]: "969cc6d0738b2815695d88130f46807a2d3fc42650472b3d54cb4832a4fe7494",
    STAGES[3]: "5c593d72e8940bcd64a0ec27b48b4e01a889ad98002c9594fabc74b82e5cb656",
    BANK: "f1cecd603eed0321333ac90c19f793bc877c1aac0623870a6910700b3ac935e3",
    G_ALU: "dab4713402384057b411c6992c5f110e5d01c9bab3848e61109dbc67e61906e7",
    CPU: "edc742514db7c79155eb12572bf5f53dc92ae782f9fd0db79127a084eb4eeb93",
    IO: "64af08ccf4817688bf4c727d4db2710bdea109b2752427121aa992a2f7fb0d03",
}


def signature_rows(
    project: sdk.Project,
    name: str,
    pins: list[sdk.InterfacePort],
) -> list[list[str]]:
    if name not in (ALU, G_ALU, CONTROL, OPERATIONS, DECODE):
        return clocked_trace(project, name, pins, stimuli(name, pins))
    if name in (ALU, G_ALU):
        rng = Random(16)
        inputs = {p["label"]: p["bits"] for p in pins if not p["output"]}
        opcode = "AluOP" if name == ALU else "OP"
        vectors: list[sdk.Vector] = []
        for i in range(1024):
            vector = {k: rng.getrandbits(width) for k, width in inputs.items()}
            vector[opcode] = i % (1 << inputs[opcode])
            vectors.append(vector)
        for corner in ("X", "E"):
            vectors.append({k: corner * width for k, width in inputs.items()})
        table = project.simulation.truth_table(
            name, strategy="vectors", vectors=vectors, max_rows=len(vectors)
        )
    else:
        table = project.simulation.truth_table(name, max_rows=4096, four_state_corners=True)
    if table["truncated"]:
        raise ValueError(f"Incomplete truth table for {name}")
    return [[row["outputs"][p["label"]]["binary"] for p in pins if p["output"]] for row in table["rows"]]


def fingerprint(project: sdk.Project, name: str, pins: list[sdk.InterfacePort]) -> str:
    signature = [(p["label"], p["bits"], p["output"]) for p in pins]
    rows = signature_rows(project, name, pins)
    return hashlib.sha256(json.dumps([signature, rows], separators=(",", ":")).encode()).hexdigest()


def verify_panel(project: sdk.Project, sheet: sdk.CircuitSnapshot) -> None:
    keyboard = next(
        c["id"] for c in sheet["components"] if "plugin" in c and c["plugin"]["tool"] == "keyboard"
    )
    step = sdk.step
    steps: list[sdk.TestStep] = [
        step.set_input("ADDR", 0xFF00),
        step.plugin_action(keyboard, "key", '{"type":"key","key":"Space","pressed":true}'),
        step.assert_signal("RDATA", "eq", 0x10),
        step.set_input("CLK", 1),
        step.set_input("CLK", 0),
        step.set_input("ADDR", 0xFF01),
        step.assert_signal("RDATA", "eq", 0x800C),
        step.set_input("ADDR", 0xFF13),
        step.set_input("WDATA", 5),
        step.set_input("WR", 1),
        step.set_input("CLK", 1),
        step.set_input("CLK", 0),
    ]
    result = project.simulation.test(steps, circuit=PANEL)
    if not result["passed"] or result["fault"]:
        raise ValueError(f"Peripheral test failed {result['failure']}")


def verify_behavior(built: sdk.Project, original: sdk.Project, path: Path) -> None:
    originals = {c["name"]: c["interface_ports"] for c in original.snapshot()["circuits"]}

    def signature(pins: list[sdk.InterfacePort]) -> list[tuple[str, int, bool]]:
        return [(p["label"], p["bits"], p["output"]) for p in pins]

    for c in built.snapshot()["circuits"]:
        name = c["name"]
        if name in (PANEL, VALIDATOR):
            continue
        pins = c["interface_ports"]
        before = originals[name]
        if signature(pins) != signature(before):
            raise ValueError(f"Changed interface order, labels or widths in {name}")
        if name in (ALU, G_ALU, CONTROL, OPERATIONS, DECODE):
            sampled = name in (ALU, G_ALU)
            result = built.simulation.equivalence(
                name,
                name,
                path,
                match="order",
                strategy="sampled" if sampled else "binary",
                samples=65536 if sampled else None,
                seed=1 if sampled else None,
                four_state_corners=True,
            )
            if not result["equivalent"] or result["proof"] != ("sampled" if sampled else "exhaustive"):
                raise ValueError(f"{name} {result['counterexamples'][:1]}")
            print(f"{name} {result['proof']} match over {result['evaluated_vectors']} vectors")
        else:
            events = stimuli(name, pins)
            expected = clocked_trace(original, name, before, events)
            actual = clocked_trace(built, name, pins, events)
            for i, (a, b) in enumerate(zip(expected, actual, strict=True)):
                if a != b:
                    raise ValueError(
                        f"{name} after {events[i - 1] if i else 'reset'} at step {i} expected {a}, got {b}"
                    )
            if len({tuple(row) for row in actual}) < 2:
                raise ValueError(f"No output changes in {name}")
            cycles = events.count(("CLK", 1)) + events.count(("Clk", 1))
            print(f"{name} matched {cycles} clock cycles and {len(actual)} four-state samples")


def verify_library(client: sdk.Client, path: Path, names: Sequence[str]) -> None:
    references = {
        "course-core": EXAMPLES / "course/single-cycle.lrs",
        "course-pipeline": EXAMPLES / "course/pipeline-interrupt.lrs",
        "g16-core": EXAMPLES / "game/game.lrs",
    }
    with open_project(client, path) as project:
        for circuit in project.snapshot()["circuits"]:
            name = circuit["name"]
            check = project.check(name, scope="hierarchy")
            if not circuit["custom_appearance"] or check["diagnostics"]:
                raise ValueError(f"Check symbol and wiring for {name} {check['summary']}")
            if name == PANEL:
                verify_panel(project, circuit)
            elif (
                name != VALIDATOR
                and fingerprint(project, name, circuit["interface_ports"]) != BASELINES[name]
            ):
                raise ValueError(f"Changed Pin contract or four-state output trace in {name}")
        reference = references[path.stem]
        if reference.is_file():
            with open_project(client, reference) as original:
                verify_behavior(project, original, reference)
        else:
            print(f"{path.stem} matched the recorded native baselines (original board unavailable)")
    # The public names must also resolve through Unified Libraries, including
    # private transitive dependencies and the correct Wasm versions.
    with client.create(EXAMPLES / "consumer.lrs", main="Consumer", id_seed="library-check") as consumer:
        added = consumer.add_library(path)
        exports = {c["name"].split("::")[-1] for c in added["circuits"] if not c["transitive"]}
        if exports != set(names) - {CONTROL, OPERATIONS, VALIDATOR, PANEL}:
            raise ValueError(f"Unexpected exports from {path} {exports}")
        if any(dep["status"] != "loaded" for dep in consumer.dependencies()):
            raise ValueError(f"Missing imported module in {path}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--verify",
        action="store_true",
        help="Rebuild twice, check native baselines and compare available original circuits",
    )
    args = parser.parse_args()
    LIBRARY.mkdir(exist_ok=True)
    with host() as ctx:
        for stem, names in LIBRARIES.items():
            output = LIBRARY / f"{stem}.lrs"
            print(stem, flush=True)
            totals = build_checked(
                ctx.client, output, names[0], partial(construct, names=names), verify=args.verify
            )
            print(totals, flush=True)
            if args.verify:
                verify_library(ctx.client, output, names)


if __name__ == "__main__":
    main()
