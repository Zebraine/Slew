"""Rebuild the five-stage course CPUs from the two shared libraries and ROM images."""

from __future__ import annotations

import argparse
import json
from collections import defaultdict
from collections.abc import Callable
from dataclasses import dataclass
from functools import partial
from pathlib import Path
from typing import cast

from common import (
    ASSETS,
    EXAMPLES,
    LIBRARY,
    Trace,
    build_checked,
    check_course_digits,
    golden_option,
    host,
    import_library,
    local_policy,
    open_project,
    plugin_source,
    sdk,
    split_fields,
    verify_golden,
)


@dataclass(frozen=True)
class Board:
    stem: str
    main: str
    ideal: bool = False
    forwarding: bool = False
    prediction: bool = False
    irq: bool = False


BOARDS = (
    Board("ideal-pipeline", "◇理想流水线", ideal=True),
    Board("bubble-pipeline", "◇气泡流水线"),
    Board("redirect-pipeline", "◇重定向流水线", forwarding=True),
    Board("dynamic-branch-prediction", "◇动态分支预测", forwarding=True, prediction=True),
    Board("pipeline-interrupt", "◇流水多级中断", forwarding=True, irq=True),
    Board("pipeline-interrupt-benchmark", "◇流水中断基准测试", forwarding=True, irq=True),
)
STAGES = ("IF", "ID", "EX", "MEM", "WB")
PREDICTOR = "◇动态分支预测器"
IRQ = "Interrupt controller"
COUNTERS = "Performance counters"
LIBRARIES = ("course-core.lrs", "course-pipeline.lrs")


class Logic:
    """Accumulate each named bus once, including its fanout and bit taps."""

    def __init__(self, circuit: sdk.CircuitBuilder, ids: dict[str, int]):
        self.c, self.ids = circuit, ids
        self.nets: dict[str, list[sdk.PortRef]] = defaultdict(list)
        self.stages: dict[int, sdk.CircuitSnapshot] = {}
        self.pins: dict[str, sdk.PortRef] = {}
        self.moves: list[sdk.SheetRerouteMove] = []
        self.clearance: list[sdk.KeepoutRect] = []

    def bind(self, component: sdk.ComponentRef, *nets: str, **named: str) -> None:
        for index, net in enumerate(nets):
            if net:
                self.nets[net].append(component[index])
        for name, net in named.items():
            self.nets[net].append(component[name])

    def part(self, kind: str, *nets: str, at: sdk.Point = (0, 0), **props: object) -> sdk.ComponentRef:
        part = self.c.add(kind, at, props=cast(sdk.DocumentProperties, props))
        self.bind(part, *nets)
        return part

    def unit(self, name: str, at: sdk.Point, *nets: str, **ports: str) -> None:
        self.bind(self.c.add_subcircuit(self.ids[name], at), *nets, **ports)

    def stage(
        self, name: str, at: sdk.Point, controls: dict[int, str], *lanes: tuple[int, int, str, str]
    ) -> None:
        """Pair each input lane with its output. The two sides have duplicate labels."""
        definition = self.stages[self.ids[name]]
        cell = self.c.add_subcircuit(definition["id"], at)
        ports = {
            i: (signal, cell.bind_port(definition, index=i, direction="input", width=1))
            for i, signal in controls.items()
            if signal
        }
        for d, q, source, dest in lanes:
            width = definition["interface_ports"][d]["bits"]
            ports[d] = source, cell.bind_port(definition, index=d, direction="input", width=width)
            ports[q] = dest, cell.bind_port(definition, index=q, direction="output", width=width)
        for net, port in (ports[i] for i in sorted(ports)):
            if net:
                self.nets[net].append(port)

    def const(self, value: int = 0, bits: int = 1, at: sdk.Point = (0, 0)) -> str:
        name = f"tie.{len(self.nets)}"
        self.part("Constant", name, at=at, value=value, bits=bits)
        return name

    def gate(self, op: str, result: str, *src: str, mask: int = 0, bits: int = 1) -> str:
        if op == "NOT":
            self.part("NOT Gate", result, *src, bits=bits, size="Narrow")
        else:
            self.part(
                f"{op} Gate", result, *src, bits=bits, size="Narrow", inputs=len(src), negation_mask=mask
            )
        return result

    def eq(self, result: str, src: str, other: int | str, bits: int = 32) -> str:
        if other in (0, (1 << bits) - 1):
            self.bind(self.c.add_reduction_gate((0, 0), bits=bits, op="nor" if other == 0 else "and"), src, result)
            return result
        rhs = self.const(other, bits) if isinstance(other, int) else other
        self.part("Comparator", result, src, rhs, bits=bits, signed=False)
        return result

    def mux(self, result: str, select: str, a: str, b: str, bits: int = 32, *, at: sdk.Point = (0, 0)) -> str:
        self.part("Multiplexer", result, select, a, b, at=at, bits=bits, select_bits=1, enable=False)
        return result

    def add(self, result: str, a: str, b: str | int, bits: int = 32) -> None:
        rhs = self.const(b, bits) if isinstance(b, int) else b
        self.part("Adder", result, a, rhs, self.const(), bits=bits)

    def reg(
        self,
        q: str,
        data: str,
        enable: str,
        bits: int,
        *,
        clock: str = "CLK",
        clear: str = "RST",
        label: str = "",
    ) -> tuple[sdk.ComponentRef, sdk.ComponentRef, sdk.ComponentRef]:
        select, preset = self.const(1), self.const()
        cell = self.part(
            "Register",
            q,
            data,
            clock,
            enable,
            select,
            preset,
            clear,
            bits=bits,
            trigger="rising",
            select_high=True,
            label=label or q,
        )
        self.part("Pull Resistor", q, pull="0")
        return cell, self.nets[select][0].component, self.nets[preset][0].component

    def split(self, bus: str, *fields: tuple[str, int], at: sdk.Point = (0, 0)) -> None:
        """Split or concatenate low field first. Empty fields discard bits."""
        split_fields(self.c, self.nets, bus, fields, at)

    def slice(
        self, bus: str, name: str, start: int, width: int, bits: int = 32, *, at: sdk.Point = (0, 0)
    ) -> None:
        self.bind(self.c.add_bit_slice(at, input_bits=bits, bits=width, lsb=start), bus, name)

    def extend(self, result: str, src: str, bits: int) -> None:
        self.part("Bit Extender", result, src, in_width=bits, out_width=32, type="sign")

    def symbol(self, title: str, inputs: str, outputs: str, width: int = 240) -> None:
        ports = []
        height = 0
        for output, specs in ((False, inputs), (True, outputs)):
            for row, spec in enumerate(specs.split(), 1):
                if spec == "-":
                    continue
                name, _, size = spec.partition(":")
                pin = self.part(
                    "Pin",
                    name,
                    bits=int(size or 1),
                    output=output,
                    label=name,
                    facing="west" if output else "east",
                    three_state=False,
                )
                self.pins[name] = pin[0]
                ports.append(sdk.AppearancePort(pin, "east" if output else "west", row * 40))
                height = max(height, (row + 1) * 40)
        self.c.set_appearance(width=width, height=height, title=title, pin_labels=True, ports=ports)

    def route(self, *, fixed: bool = False, row_gap: int = 80, quality: sdk.RouteQuality = "legacy") -> None:
        requests = []
        for net, ports in self.nets.items():
            if len(ports) < 2:
                raise ValueError(f"Unbound signal {net}")
            local = net.startswith("tie.") or net in ("M.data", "LedData") or not fixed
            # Keep the primary operand paths clear of writeback feedback
            # and the two forwarded selectors at the foot of ID/EX.
            if fixed and net in ("EX.sel1", "EX.sel2", "WB.IR"):
                requests.append(sdk.NetSpec(ports, style="tunnel", name=net))
            else:
                requests.append(
                    sdk.NetSpec(
                        ports,
                        style="wire" if local else "auto",
                        name=None if local else net,
                        allow_reverse=True,
                    )
                )
        if not fixed:
            self.c.layout(
                requests,
                config=sdk.LayoutConfig(
                    column_gap=160,
                    row_gap=row_gap,
                    avoid_labels="estimated",
                    connectivity="explicit",
                    single_fanout="nearby_or_flow",
                ),
            )
        for move in self.moves:
            target = move["target"]
            if "facing" in move:
                self.c.update(target, {"facing": move["facing"]})
            self.c.move(target, move["position"])
        self.c.route_nets(
            requests, order="optimized", avoid_labels="estimated", keepouts=self.clearance, quality=quality
        )


def fields(s: Logic) -> None:
    s.symbol("RV32 fields", "IR:32", "IR21 OP:5 Funct:5")
    s.slice("IR", "IR21", 21, 1)
    s.split("IR", ("", 2), ("OP", 5), ("", 5), ("f3", 3), ("", 10), ("f25", 1), ("", 4), ("f30", 1), ("", 1))
    s.split("Funct", ("f3", 3), ("f25", 1), ("f30", 1))


def immediates(s: Logic) -> None:
    s.symbol("I / S / U / B / J", "IR:32 Store Upper", "Imm:32 BImm:32 JImm:32")
    s.slice("IR", "I12", 20, 12)
    s.split("IR", ("", 7), ("s0", 5), ("", 13), ("s1", 7))
    s.split("S12", ("s0", 5), ("s1", 7))
    s.extend("I", "I12", 12)
    s.extend("S", "S12", 12)
    s.gate("AND", "U", "IR", s.const(0xFFFFF000, 32), bits=32)
    s.mux("Imm", "Upper", s.mux("IS", "Store", "I", "S"), "U")
    # Reorder the fragments and append the implicit low zero before extending.
    s.split("IR", ("", 7), ("b11", 1), ("b4", 4), ("", 13), ("b10", 6), ("b12", 1))
    s.split("B13", (s.const(), 1), ("b4", 4), ("b10", 6), ("b11", 1), ("b12", 1))
    s.extend("BImm", "B13", 13)
    s.split("IR", ("", 12), ("j19", 8), ("j11", 1), ("j10", 10), ("j20", 1))
    s.split("J21", (s.const(), 1), ("j10", 10), ("j11", 1), ("j19", 8), ("j20", 1))
    s.extend("JImm", "J21", 21)


def sources(s: Logic, prefix: str, call: str) -> None:
    s.split("IR", ("", 15), ("rs1", 5), ("rs2", 5), ("", 7))
    for i, arg in enumerate((17, 10), 1):
        s.mux(f"{prefix}{i}", call, f"rs{i}", s.const(arg, 5), 5)


def issue(s: Logic, board: Board) -> None:
    # West edge follows the shared controller. East edge lines up with ID/EX.
    s.symbol(
        "Issue",
        ("- " if board.irq else "System ") + "Load ALU:4 JALR Src JAL Store Write BEQ BNE StoreEn IR:32",
        "Imm:32 BImm:32 JImm:32 RD:5 ALUop:4 Ctrl:10 RegWrite MemWrite MemToReg ALUsrc RA1:5 RA2:5",
    )
    s.split("IR", ("op", 7), ("RD", 5), ("funct", 3), ("", 17))
    # On IRQ boards the full IR also feeds ECALL. Take the validity bits
    # from the decoded opcode there to keep that extra branch clear.
    if board.irq:
        s.slice("op", "low", 0, 2, 7)
    else:
        s.slice("IR", "low", 0, 2)
    s.eq("valid", "low", 3, 2)
    call = s.eq("ECALL", "IR", 0x73) if board.irq else "System"
    sources(s, "RA", call)
    s.eq("upper", "op", 0x37, 7)
    s.eq("half", "funct", 1, 3)
    s.gate("AND", "BGE", s.eq("branch", "op", 0x63, 7), s.eq("ge", "funct", 5, 3))
    s.unit("Immediates", (0, 0), "IR", "Store", "upper", "Imm", "BImm", "JImm")
    flags = ("BEQ", "BNE", "JAL", "JALR", call, "BGE", "upper", "half")
    s.split("Ctrl" if board.ideal else "raw", *((name, 1) for name in flags), (s.const(0, 2), 2))
    if not board.ideal:
        s.mux("Ctrl", "valid", s.const(0, 10), "raw", 10)
    s.gate("AND", "RegWrite", "Write", "valid")
    s.gate("AND", "MemWrite", "StoreEn", s.const(1) if board.ideal else "valid")
    for src, dst in (("Load", "MemToReg"), ("ALU", "ALUop"), ("Src", "ALUsrc")):
        s.nets[src].extend(s.nets.pop(dst))


def hazards(s: Logic, board: Board) -> None:
    """Stall for RAW or only load-use. WB bypass covers same-edge reads."""
    s.symbol(
        "Hazard / bypass",
        "IR:32 RA1:5 RA2:5 A:32 B:32 EX.rd:5 EX.we EX.load M.rd:5 M.we WB.rd:5 WB.we RDin:32",
        "R1:32 R2:32 Stall LoadUse" + (" Fwd1:2 Fwd2:2" if board.forwarding else ""),
    )
    s.slice("IR", "op", 0, 7)
    for code, op in ((0x33, "R"), (0x13, "I"), (3, "LD"), (35, "ST"), (99, "BR"), (103, "JR")):
        s.eq(op, "op", code, 7)
    if board.irq:
        s.eq("call", "IR", 0x73)
    else:
        s.slice("IR", "IR21", 21, 1)
        s.gate("AND", "call", s.eq("system", "op", 0x73, 7), "IR21", mask=2)
    s.gate("OR", "use2", "R", "ST", "BR", "call")
    s.gate("OR", "use1", "use2", "I", "LD", "JR")
    for stage in ("EX", "M", "WB"):
        zero = s.eq(stage + ".x0", stage + ".rd", 0, 5)
        writer = s.gate("AND", stage + ".writer", stage + ".we", zero, mask=2)
        for i in ("1", "2"):
            match = s.eq(stage + ".match" + i, "RA" + i, stage + ".rd", 5)
            s.gate("AND", stage + i, writer, match)
        if stage != "WB" and (stage == "EX" or not board.forwarding):
            a = s.gate("AND", stage + ".A", "use1", stage + "1")
            b = s.gate("AND", stage + ".B", "use2", stage + "2")
            s.gate("OR", stage + ".RAW", a, b)
    for i, data in (("1", "A"), ("2", "B")):
        bypass = s.gate("AND", "bypass" + i, "use" + i, "WB" + i)
        s.mux("R" + i, bypass, data, "RDin")
        if board.forwarding:
            # A matching EX producer moves to MEM with this instruction.
            # For simultaneous matches the younger MEM value wins (code 3).
            # The MEM address of a load is never a bypass value, even
            # when rs2 aliases immediate bits and is not a true operand.
            mem = s.gate("AND", "forward" + i, "EX" + i, "EX.load", mask=2)
            s.split("Fwd" + i, (mem, 1), ("M" + i, 1))
    s.gate("AND", "LoadUse", "EX.RAW", "EX.load")
    if board.forwarding:
        s.nets["LoadUse"].extend(s.nets.pop("Stall"))
    else:
        s.gate("OR", "Stall", "EX.RAW", "M.RAW")


def forwarding(s: Logic) -> None:
    s.symbol("Forward", "A:32 B:32 SelA:2 SelB:2 MEM:32 WB:32", "R1:32 R2:32")
    for i, src in enumerate(("A", "B"), 1):
        mux = s.part(
            "Multiplexer", f"R{i}", "Sel" + src, src, "MEM", "WB", "MEM", bits=32, select_bits=2, enable=False
        )
        s.moves.append({"target": mux, "position": (330, 170 if i == 1 else 700)})


def execute(s: Logic) -> None:
    s.symbol(
        "Branch / link",
        "PC:32 ALU:32 Equal GE Ctrl:10 Imm:32 BImm:32 JImm:32",
        "Result:32 Target:32 Taken Branch Hit Jump",
    )
    s.split("Ctrl", ("beq", 1), ("bne", 1), ("jal", 1), ("jalr", 1), ("", 1), ("bge", 1), ("lui", 1), ("", 3))
    s.gate("OR", "Branch", "beq", "bne", "bge")
    s.gate(
        "OR",
        "Hit",
        s.gate("AND", "eq", "beq", "Equal"),
        s.gate("AND", "ne", "bne", "Equal", mask=2),
        s.gate("AND", "ge", "bge", "GE"),
    )
    s.gate("OR", "Jump", "jal", "jalr")
    s.gate("OR", "Taken", "Hit", "Jump")
    s.add("link", "PC", 4)
    s.add("relative", "PC", s.mux("offset", "jal", "BImm", "JImm"))
    s.gate("AND", "indirect", "ALU", s.const(0xFFFFFFFE, 32), bits=32)
    s.mux("Target", "jalr", "relative", "indirect")
    s.mux("Result", "Jump", s.mux("value", "lui", "ALU", "Imm"), "link")


def load_data(s: Logic) -> None:
    s.symbol("Word / signed half", "Word:32 High Ctrl:10", "Load:32")
    s.slice("Ctrl", "lh", 7, 1, 10)
    s.split("Word", ("low", 16), ("high", 16))
    s.mux("half", "High", "low", "high", 16)
    s.extend("signed", "half", 16)
    s.mux("Load", "lh", "Word", "signed")


def commit(s: Logic, board: Board) -> None:
    """A print ECALL latches a0. A stop ECALL pauses after retiring."""
    s.symbol(
        "ECALL / commit",
        "Ctrl:10 A7:32 A0:32 WB.we M.we Go CLK RST" + (" Return" if board.irq else ""),
        "RegWrite MemWrite LED:32 Paused Run Halt Live",
    )
    s.slice("Ctrl", "ecall", 4, 1, 10)
    s.eq("print", "A7", 34)
    s.gate("NOT", "Run", "Paused")
    s.gate("AND", "Halt", "ecall", "print", "Run", mask=2)
    display = s.gate("AND", "display", "ecall", "print", "Run")

    def latch(
        q: str, data: str, enable: str, bits: int, label: str = ""
    ) -> tuple[sdk.ComponentRef, sdk.ComponentRef]:
        # Approach PRE from the right, leaving room above each register for its label.
        cell, select, preset = s.reg(q, data, enable, bits, label=label)
        pre = cell["pre"]
        s.moves.append(
            {"target": preset, "position": sdk.place(x=pre.x + 60, y=pre.y - 10), "facing": "west"}
        )
        return cell, select

    latch("LED", "A0", display, 32, "ECALL显示锁存")
    if board.irq or board.prediction:
        latch("Go.Previous", "Go", s.const(1), 1)
        s.gate("AND", "resume", "Go", "Go.Previous", mask=2)
        keep = s.gate("AND", "keep", "Paused", "resume", mask=2)
        s.gate("OR", "pauseNext", keep, "Halt")
    else:
        keep = s.gate("OR", "keep", "Paused", "Halt")
        s.gate("AND", "pauseNext", keep, "Go", mask=2)
    enabled = s.const(1)
    paused, select = latch("Paused", "pauseNext", enabled, 1, "ECALL暂停状态")
    # Keep the D lane open between the two High ties.
    for tie, port, dy in ((s.nets[enabled][0].component, "en", 20), (select, "sel", -20)):
        p = paused[port]
        s.moves.append({"target": tie, "position": sdk.place(x=p.x - 50, y=p.y + dy), "facing": "east"})
    s.moves.append(
        {"target": s.nets["pauseNext"][0].component, "position": sdk.place(x=paused.x - 160, y=paused.y - 80)}
    )
    s.gate("AND", "Live", "Run", "Halt", "Return" if board.irq else s.const(), mask=6)
    if board.ideal:
        s.nets["M.we"].extend(s.nets.pop("MemWrite"))
        s.nets["WB.we"].extend(s.nets.pop("RegWrite"))
    else:
        s.gate("AND", "MemWrite", "M.we", "Live")
        s.gate("AND", "RegWrite", "WB.we", "Run")


def flow(s: Logic, board: Board) -> None:
    """Hold fetch on a dependency. Redirect and retirement take precedence."""
    s.symbol(
        "Fetch control",
        "PC:32 IR:32 "
        + ("- - " if board.prediction else "Target:32 Taken ")
        + "Stall Paused Halt WB.pc:32 RST"
        + (" Drain Flow IRQ.pc:32" if board.irq else "")
        + (" Pred:32 Miss Actual:32" if board.prediction else ""),
        "Next:32 Advance Hold FlushD FlushM FetchPC:32 FetchIR:32" + (" Squash" if board.prediction else ""),
    )
    if board.prediction:
        # A prediction failure may redirect even when the branch falls through.
        redirect = "Miss"
        s.mux("normal", redirect, "Pred", "Actual")
    else:
        redirect = "Taken"
        s.add("pc4", "PC", 4)
        s.mux("normal", redirect, "pc4", "Target")
    s.add("resume", "WB.pc", 4)
    s.mux("resumePC" if board.irq else "Next", "Halt", "normal", "resume")
    if board.irq:
        s.mux("Next", "Flow", "resumePC", "IRQ.pc")
    s.gate("OR", "FlushM", "RST", "Halt", *(["Flow"] if board.irq else []))
    s.gate("OR", "kill", "FlushM", redirect)
    s.gate("OR", "FlushD", "kill", "Stall")
    squash = s.gate("OR", "squash", "kill", "Drain") if board.irq else "kill"
    if board.prediction:
        s.nets[squash].extend(s.nets.pop("Squash"))
    for key in ("PC", "IR"):
        s.mux("Fetch" + key, squash, key, s.const(0, 32))
    wait = s.gate("AND", "wait", "Stall", redirect, mask=2)
    frozen = s.gate("OR", "frozen", "Paused", wait)
    s.gate("AND", "Hold", frozen, "Halt", "Flow" if board.irq else s.const(), mask=6)
    if board.irq:
        allow = s.gate("OR", "allow", "Drain", redirect, mask=1)
        ready = s.gate("AND", "ready", "Hold", allow, mask=1)
        s.gate("OR", "Advance", ready, "Flow")
    else:
        s.gate("NOT", "Advance", "Hold")


def predictor_entry(s: Logic) -> None:
    """One direct-mapped target and its two-bit saturating history."""
    s.symbol("BTB entry", "PC:32 EX.pc:32 Target:32 Taken Write CLK RST", "Predict Address:32")
    s.reg("valid", s.const(1), "Write", 1)
    s.reg("tag", "EX.pc", "Write", 32)
    s.reg("dest", "Target", "Write", 32)
    s.reg("history", "next", "Write", 2)
    s.split("history", ("lo", 1), ("hi", 1))
    s.gate("AND", "Predict", "valid", s.eq("match", "PC", "tag"), "hi")
    s.mux("Address", "Predict", s.const(0, 32), "dest")
    s.gate("AND", "same", "valid", s.eq("tagMatch", "EX.pc", "tag"))
    s.mux("initial", "Taken", s.const(1, 2), s.const(2, 2), 2)
    for bit, mask in (("Lo", 2), ("Hi", 0)):
        down = s.gate("AND", "down" + bit, "hi", "lo", mask=mask)
        up = s.gate("OR", "up" + bit, "hi", "lo", mask=mask)
        s.mux("new" + bit, "Taken", down, up, 1)
    s.split("updated", ("newLo", 1), ("newHi", 1))
    s.mux("next", "same", "initial", "updated", 2)


def btb(s: Logic, *, bank: bool) -> None:
    """Four banks of four entries. Read by tag, update by word address."""
    s.symbol(
        "BTB × 4" if bank else "BTB × 16",
        "PC:32 EX.pc:32 Target:32 Taken Train CLK RST",
        "Predict Address:32",
    )
    s.slice("EX.pc", "index", 2 if bank else 4, 2)
    for i in range(4):
        enable = s.gate("AND", f"write{i}", "Train", s.eq(f"slot{i}", "index", i, 2))
        s.unit(
            "BTB entry" if bank else "BTB bank",
            (0, 0),
            "PC",
            "EX.pc",
            "Target",
            "Taken",
            enable,
            "CLK",
            "RST",
            f"predict{i}",
            f"addr{i}",
        )
    s.gate("OR", "Predict", *(f"predict{i}" for i in range(4)))
    s.gate("OR", "Address", *(f"addr{i}" for i in range(4)), bits=32)


def predictor(s: Logic) -> None:
    s.symbol(
        "Dynamic prediction",
        "PC:32 IR:32 EX.pc:32 EX.ir:32 Target:32 Taken Branch Jump Live Hold Squash FlushD Run CLK RST",
        "Next:32 Actual:32 Miss Correct Wrong",
    )
    s.slice("IR", "op", 0, 7)
    s.gate("OR", "control", *(s.eq(f"op{v}", "op", v, 7) for v in (99, 103, 111)))
    s.gate("AND", "train", "Live", s.gate("OR", "resolved", "Branch", "Jump"))
    s.unit("BTB", (0, 0), "PC", "EX.pc", "Target", "Taken", "train", "CLK", "RST", "hit", "dest")
    s.add("fallthrough", "PC", 4)
    s.mux("Next", s.gate("AND", "predict", "control", "hit"), "fallthrough", "dest")
    s.reg(
        "ID.PredPC", s.mux("idNext", "Squash", "Next", s.const(0, 32)), s.gate("NOT", "advance", "Hold"), 32
    )
    s.reg("EX.PredPC", s.mux("exNext", "FlushD", "ID.PredPC", s.const(0, 32)), "Run", 32)
    s.add("sequential", "EX.pc", 4)
    s.mux("Actual", "Taken", "sequential", "Target")
    s.eq("match", "Actual", "EX.PredPC")
    s.slice("EX.ir", "low", 0, 2)
    s.gate("AND", "Miss", s.eq("valid", "low", 3, 2), "match", mask=2)
    s.gate("AND", "Correct", "train", "match")
    s.gate("AND", "Wrong", "train", "match", mask=2)


def request(s: Logic) -> None:
    """Latch short button edges. Clear the capture one clock after URET."""
    s.symbol("IRQ request", "Button Ack CLK RST", "Wait Pending")
    s.reg("AckPulse", "Ack", s.const(1), 1)
    clear = s.gate("OR", "clear", "AckPulse", "RST")
    s.reg("Capture", s.const(1), s.const(1), 1, clock="Button", clear=clear)
    s.gate("OR", "Wait", "Capture", "Pending")
    s.reg("Pending", s.gate("AND", "next", "Wait", "Ack", mask=2), s.const(1), 1)


def stack(s: Logic) -> None:
    s.symbol("Return stack", "PC:32 Selected:2 Accept Return CLK RST", "Active:2 EPC:32 Depth:2")
    s.gate("OR", "shift", "Accept", "Return")
    s.mux("next", "Accept", "Prev1", "Selected", 2)
    s.reg("Active", "next", "shift", 2)
    for lanes, bits in ((["PC", "EPC", "EPC2", "EPC3"], 32), (["Active", "Prev1", "Prev2", "Prev3"], 2)):
        lanes.append(s.const(0, bits))
        for i in (1, 2, 3):
            data = s.mux(lanes[i] + ".next", "Accept", lanes[i + 1], lanes[i - 1], bits)
            s.reg(lanes[i], data, "shift", bits)
    s.mux("delta", "Accept", s.const(3, 2), s.const(1, 2), 2)
    s.add("depthNext", "Depth", "delta", 2)
    s.reg("Depth", "depthNext", "shift", 2)


def priority(s: Logic) -> None:
    """Choose the highest pending request above Active and decode its return acknowledgement."""
    s.symbol(
        "IRQ priority",
        "Active:2 Return P1 P2 P3",
        "Ack1 Ack2 Ack3 Pending Selected:2 Handler:32",
    )
    for i in (1, 2, 3):
        current, allow = f"active{i}", f"below{i}"
        if i == 3:
            # Every other two-bit value is below the highest priority.
            s.eq(current, "Active", i, 2)
        else:
            s.bind(
                s.c.add("Comparator", (0, 0), bits=2, props={"signed": False}),
                a="Active", b=s.const(i, 2), eq=current, lt=allow,
            )
        s.gate("AND", f"Ack{i}", current, "Return")
        s.gate("AND", f"eligible{i}", current if i == 3 else allow, f"P{i}", mask=int(i == 3))
    s.gate("OR", "Pending", "eligible1", "eligible2", "eligible3")
    for name, bits, values in (("Selected", 2, (1, 2, 3)), ("Handler", 32, (12460, 12632, 12804))):
        a, b, c = [s.const(v, bits) for v in values]
        s.mux(name, "eligible3", s.mux(name + "12", "eligible2", a, b, bits), c, bits)


def interrupts(s: Logic) -> None:
    s.symbol(
        "Nested interrupts",
        "IR1 IR2 IR3 CLK RST Run PC:32 ID:32 EX:32 MEM:32 WB:32",
        "W1 W2 W3 IE Active:2 Depth:2 EPC:32 Drain Accept Return Flow Vector:32",
    )
    for i in (1, 2, 3):
        s.bind(
            s.c.add_subcircuit(s.ids["IRQ request"], (0, 0), label=f"IRQ{i}"),
            f"IR{i}",
            f"ack{i}",
            "CLK",
            "RST",
            f"W{i}",
            f"pending{i}",
        )
    s.unit(
        "IRQ priority", (0, 0), "Active", "Return", "pending1", "pending2", "pending3",
        "ack1", "ack2", "ack3", "pending", "id", "handler",
    )
    s.eq("uret", "WB", 0x00200073)
    s.eq("open", "WB", 0x0040E073)
    s.eq("close", "WB", 0x0040F073)
    s.gate("AND", "Return", "Run", "uret", s.eq("empty", "Depth", 0, 2), mask=4)
    s.gate("OR", "masked", "Disabled", "Accept", "close")
    s.reg("Disabled", s.gate("AND", "disable", "masked", "Return", "open", mask=6), "Run", 1)
    s.gate("NOT", "IE", "Disabled")
    s.gate("AND", "space", s.eq("full", "Depth", 3, 2), "Return", "close", mask=7)
    s.gate("AND", "Drain", "pending", "IE", "Run", "space")
    empty = [s.eq("clear" + stage, stage, 0) for stage in STAGES[1:]]
    s.gate("AND", "Accept", "Drain", *empty)
    s.gate("OR", "Flow", "Accept", "Return")
    s.unit("Return stack", (0, 0), "PC", "id", "Accept", "Return", "CLK", "RST", "Active", "EPC", "Depth")
    s.mux("Vector", "Accept", "EPC", "handler")


EVENTS = {
    "cycles": "流水周期",
    "data": "数据气泡数",
    "load": "LoadUse次数",
    "redirect": "分支气泡数",
    "branches": "条件分支次数",
    "taken": "条件分支成功数",
    "jumps": "无条件分支数",
    "wait": "系统等待周期",
    "good": "预测成功次数",
    "bad": "预测失败次数",
    "accepts": "中断响应次数",
    "returns": "中断返回次数",
    "drains": "中断排空周期",
}


def event_counter(s: Logic) -> None:
    s.symbol("Event count", "Enable Step:16 CLK RST", "Value:16")
    s.add("next", "Value", "Step", 16)
    s.reg("Value", "next", "Enable", 16)


def counters(s: Logic, board: Board) -> None:
    enable = {"cycles": "Run"}
    inputs = "CLK RST Run"
    if not board.ideal:
        inputs += " Live Stall LoadUse Redirect Branch Hit Jump"
        # ECALLs retire in one cycle, so the system-wait lane stays disabled.
        enable.update(
            data="countData",
            load="countLoad",
            redirect="countRedirect",
            branches="countBranch",
            taken="countHit",
            jumps="countJump",
            wait=s.const(),
        )
        for name, src in (("Data", "Stall"), ("Load", "LoadUse")):
            s.gate("AND", "count" + name, "Live", src, "Redirect", mask=4)
        for name in ("Redirect", "Branch", "Hit", "Jump"):
            s.gate("AND", "count" + name, "Live", name)
        s.add("bubbles", "data", "redirect", 16)
    if board.prediction:
        inputs += " Correct Wrong"
        enable.update(good="Correct", bad="Wrong")
    if board.irq:
        inputs += " Accept Return Drain"
        enable.update(accepts="Accept", returns="Return", drains="drainCycle")
        s.gate("AND", "drainCycle", "Drain", "Accept", mask=2)
    outputs = " ".join(f"{key}:16" for key in enable)
    s.symbol("Counters", inputs, outputs if board.ideal else outputs + " bubbles:16")
    for key, event in enable.items():
        cell = s.c.add_subcircuit(s.ids["Event count"], (0, 0), label=EVENTS[key])
        s.bind(cell, event, s.const(2 if key == "redirect" else 1, 16), "CLK", "RST", key)


# Each frame contains the stage and its outgoing register. The instruction
# and both PC radices stay in a common band above the corresponding datapath.
PANELS = (
    (40, 1140, "01   IF     /     Instruction fetch", "#1262A1"),
    (1220, 1700, "02   ID     /     Decode and register read", "#087965"),
    (2960, 1540, "03   EX     /     Execute and resolve", "#9D5714"),
    (4540, 1140, "04   MEM     /     Data memory", "#7252AF"),
    (5720, 920, "05   WB     /     Writeback", "#AC3857"),
)


def frame(
    batch: sdk.EditBatch, x: int, y: int, width: int, height: int, title: str, color: str = "#516783"
) -> None:
    batch.patch.add_frame(
        (x, y),
        owner=1,
        width=width,
        height=height,
        color=color,
        fill_alpha=15,
        label=title,
        font={"size": 22, "bold": True},
    )


def pin(s: Logic, name: str, at: sdk.Point, bits: int = 32, *, net: str = "") -> None:
    s.part(
        "Pin",
        net or name,
        bits=bits,
        at=at,
        label=name,
        facing="west",
        output=True,
        three_state=True,
        label_facing="north",
    )


def probe(s: Logic, name: str, at: sdk.Point, net: str, radix: str = "unsigned") -> None:
    s.part("Probe", net, at=at, label=name, facing="west", radix=radix, label_facing="north")


def readouts(s: Logic, batch: sdk.EditBatch, monitors: list[int]) -> None:
    for stage, (x, width, title, color), monitor in zip(STAGES, PANELS, monitors, strict=True):
        frame(batch, x, 40, width, 1480, title, color)
        pc = stage + ".PC"
        start = x + width // 20 * 10 - 400
        pin(s, "M.PC" if stage == "MEM" else pc, (start + 100, 200), net=pc)
        for i, bits in enumerate((12, 20)):
            net = f"{stage}.low{bits}"
            s.slice(pc, net, 0, bits, at=(start + 290, 160 + i * 100))
            probe(
                s,
                pc if not i else stage + ".Hex",
                (start + 340, 160 + i * 100),
                net,
                "hex" if i else "unsigned",
            )
        s.bind(s.c.component(monitor), stage + ".IR")


def fetch(s: Logic, board: Board) -> None:
    s.part(
        "Register",
        "IF.PC",
        "Next",
        "CLK",
        s.const(1, at=(130, 680)) if board.ideal else "Advance",
        s.const(1, at=(130, 600)),
        s.const(at=(250, 560)),
        "RST",
        at=(260, 650),
        label="PC",
        bits=32,
        select_high=True,
    )
    s.part("Pull Resistor", "IF.PC", at=(340, 600), pull="0")
    s.slice("IF.PC", "Iaddr", 2, 20, at=(430, 690))
    rom = s.part(
        "ROM",
        "IF.IR",
        "Iaddr",
        s.const(1, at=(540, 790)),
        at=(630, 690),
        address_bits=20,
        bits=32,
        select_high=True,
    )
    s.part("Pull Resistor", "IF.IR", at=(690, 740), pull="0")
    s.c.write_rom(rom, mode="replace", address=0, hex_path=ASSETS / "course" / f"{board.stem}.hex")
    if board.ideal:
        s.part(
            "Adder",
            "PC4",
            "IF.PC",
            s.const(4, 32, (180, 1020)),
            s.const(at=(310, 930)),
            at=(310, 1000),
            bits=32,
        )
        s.mux("Next", "Taken", "PC4", "Target", at=(500, 1010))
        hold, flush = s.const(at=(880, 540)), "RST"
        pc, ir = "IF.PC", "IF.IR"
    else:
        s.unit(
            "Fetch control",
            (410, 870),
            "IF.PC",
            "IF.IR",
            *([] if board.prediction else ["Target", "Taken"]),
            "Stall",
            "Paused",
            "Halt",
            "WB.PC",
            "RST",
            *(["Drain", "Flow", "Vector"] if board.irq else []),
            *(["Pred", "Miss", "Actual"] if board.prediction else []),
            "Next",
            "Advance",
            "Hold",
            "FlushD",
            "FlushM",
            "FetchPC",
            "FetchIR",
            *(["Squash"] if board.prediction else []),
        )
        hold, flush = "Hold", s.const(at=(980, 540))
        pc, ir = "FetchPC", "FetchIR"
    s.stage(
        "◆IF/ID",
        (780, 610),
        {2: hold, 5: flush, 8: "CLK", 9: ""},
        (6, 1, pc, "ID.PC"),
        (7, 3, ir, "ID.IR"),
        (0, 4, s.const(at=(730, 770)), ""),
    )


def decode(s: Logic, board: Board) -> None:
    s.unit("RV32 fields", (1280, 740), "ID.IR", "IR21", "OP", "Funct")
    s.unit(
        "◆单周期硬布线控制器",
        (1610, 770),
        "" if board.irq else "System",
        "Load",
        "Op",
        "JALR",
        "Src",
        "JAL",
        "IR21",
        "Store",
        "OP",
        "Write",
        "BEQ",
        "Funct",
        "BNE",
        "StoreEn",
    )
    s.unit(
        "Issue",
        (1980, 770),
        *([] if board.irq else ["System"]),
        "Load",
        "Op",
        "JALR",
        "Src",
        "JAL",
        "Store",
        "Write",
        "BEQ",
        "BNE",
        "StoreEn",
        "ID.IR",
        "Imm",
        "BImm",
        "JImm",
        "RD",
        "ALUop",
        "Ctrl",
        "ID.we",
        "ID.store",
        "ID.load",
        "ID.src",
        "RA1",
        "RA2",
    )
    s.unit("◆Regifile", (1550, 450), "RA1", "A", "RDin", "WB.rd", "B", "RegWrite", "RA2", "CLK")
    if not board.ideal:
        s.unit(
            "Hazards",
            (1280, 930),
            "ID.IR",
            "RA1",
            "RA2",
            "A",
            "B",
            "EX.rd",
            "EX.we",
            "EX.load",
            "M.rd",
            "M.we",
            "WB.rd",
            "WB.we",
            "RDin",
            "Read1",
            "Read2",
            "Stall",
            "LoadUse",
            *(["Fwd1", "Fwd2"] if board.forwarding else []),
        )
    f1, f2 = (
        ("Fwd1", "Fwd2") if board.forwarding else (s.const(0, 2, (2460, 1210)), s.const(0, 2, (2460, 1250)))
    )
    hold = s.const(at=(2720, 540)) if board.ideal else "Paused"
    s.stage(
        "◆ID/EX",
        (2520, 610),
        {8: "CLK", 11: "RST" if board.ideal else "FlushD", 33: hold},
        (16, 4, "ID.PC", "EX.PC"),
        (18, 15, "ID.IR", "EX.IR"),
        (27, 12, "A" if board.ideal else "Read1", "Raw1" if board.forwarding else "X"),
        (13, 17, "B" if board.ideal else "Read2", "Raw2" if board.forwarding else "Y"),
        (34, 9, "Imm", "EX.imm"),
        (25, 3, "BImm", "EX.BImm"),
        (36, 32, "JImm", "EX.JImm"),
        (31, 22, "RD", "EX.rd"),
        (2, 5, "ALUop", "EX.op"),
        (24, 14, "Ctrl", "EX.ctrl"),
        (10, 28, "ID.we", "EX.we"),
        (23, 6, "ID.store", "EX.store"),
        (20, 21, "ID.load", "EX.load"),
        (7, 30, "ID.src", "EX.src"),
        (29, 19, f1, "EX.sel1" if board.forwarding else ""),
        (26, 0, f2, "EX.sel2" if board.forwarding else ""),
        (35, 1, s.const(at=(2460, 1290)), ""),
    )


def alu(s: Logic, board: Board) -> None:
    if board.forwarding:
        s.unit("Forward", (3060, 690), "Raw1", "Raw2", "EX.sel1", "EX.sel2", "M.result", "RDin", "X", "Y")
    s.mux("operand", "EX.src", "Y", "EX.imm", at=(3390, 770))
    s.unit("◆ALU", (3460, 690), "", "GE", "Result", "", "X", "Equal", "operand", "EX.op")
    s.unit(
        "Branch",
        (3740, 1030),
        "EX.PC",
        "Result",
        "Equal",
        "GE",
        "EX.ctrl",
        "EX.imm",
        "EX.BImm",
        "EX.JImm",
        "EX.result",
        "Target",
        "Taken",
        *(["Branch", "Hit", "Jump"] if not board.ideal else []),
    )
    spare = s.const(0, 32, (4090, 850))
    hold = s.const(at=(4360, 550)) if board.ideal else "Paused"
    s.stage(
        "◆EX/MEM",
        (4160, 610),
        {11: "RST" if board.ideal else "FlushM", 22: "CLK", 23: hold},
        (0, 12, "EX.PC", "MEM.PC"),
        (8, 10, "EX.IR", "MEM.IR"),
        (19, 24, "EX.result", "M.result"),
        (13, 9, "Y", "MDin"),
        (4, 20, "X", "M.a"),
        (14, 15, spare, ""),
        (3, 5, "EX.rd", "M.rd"),
        (2, 6, "EX.ctrl", "M.ctrl"),
        (1, 18, "EX.we", "M.we"),
        (21, 16, "EX.store", "M.store"),
        (7, 17, "EX.load", "M.load"),
    )


def memory(s: Logic, board: Board) -> None:
    s.split("M.result", ("", 1), ("High", 1), ("Daddr", 24), ("", 6), at=(4630, 740))
    s.part(
        "RAM",
        "Word",
        "Daddr",
        "MDin",
        s.const(1, at=(4790, 870)),
        "CLK",
        "MemWrite",
        s.const(at=(4920, 870)),
        at=(4910, 730),
        bits=32,
        address_bits=24,
        interface="separate",
        simple=False,
        select_high=True,
    )
    s.part("Pull Resistor", "Word", at=(4970, 670), pull="0")
    s.unit("Load data", (5020, 730), "Word", "High", "M.ctrl", "M.data")
    pin(s, "MDin", (4760, 1060))
    pin(s, "MemWrite", (5010, 1060), 1)
    hold = s.const(at=(5500, 540)) if board.ideal else "Paused"
    s.stage(
        "◆MEM/WB",
        (5300, 610),
        {2: "CLK", 7: "RST" if board.ideal else "FlushM", 15: hold},
        (21, 5, "MEM.PC", "WB.PC"),
        (1, 16, "MEM.IR", "WB.IR"),
        (11, 13, "M.result", "WB.result"),
        (0, 6, "M.data", "WB.data"),
        (12, 22, "M.a", "WB.a"),
        (9, 3, "MDin", "WB.b"),
        (4, 18, "M.rd", "WB.rd"),
        (19, 17, "M.ctrl", "WB.ctrl"),
        (8, 20, "M.we", "WB.we"),
        (10, 14, "M.load", "WB.load"),
    )


def writeback(s: Logic, board: Board) -> None:
    s.mux("RDin", "WB.load", "WB.result", "WB.data", at=(5990, 680))
    pin(s, "RDin", (6330, 680))
    s.unit(
        "Commit",
        (5930, 800),
        "WB.ctrl",
        "WB.a",
        "WB.b",
        "WB.we",
        "M.store",
        "Go",
        "Clock",
        "RST",
        *(["Return"] if board.irq else []),
        "RegWrite",
        "MemWrite",
        "LedData",
        "" if board.ideal else "Paused",
        "Run",
        "" if board.ideal else "Halt",
        "" if board.ideal else "Live",
    )
    pin(s, "RegWrite", (6330, 840), 1)
    pin(s, "LedData", (6330, 1000))


def controls(s: Logic, batch: sdk.EditBatch, board: Board) -> None:
    frame(batch, 40, 1560, 1140, 740, "Clock and controls")
    s.part("Clock", "Clock", at=(160, 1710), high_ticks=1, low_ticks=1)
    if board.ideal:
        s.part("AND Gate", "CLK", "Clock", "Run", at=(400, 1710), inputs=2)
    for x, name, signal in ((650, "总复位", "RST"), (940, "继续运行", "Go")):
        s.part("Button", signal, at=(x, 1710), label=name, on_color=[26, 169, 102, 255])
    # The auxiliary startup counter saturates at 12 independently of pause.
    s.part(
        "Counter",
        "Start",
        s.const(0, 13, (120, 1910)),
        "Clock",
        s.const(at=(200, 1810)),
        s.const(1, at=(200, 2010)),
        "",
        s.const(at=(330, 1810)),
        s.const(at=(390, 2010)),
        at=(340, 1910),
        bits=13,
        counter_max=12,
        counter_overflow="stay",
        counter_old=True,
    )
    probe(s, "Startup", (510, 1910), "Start")
    probe(s, "Limit", (870, 1910), s.const(12, 13, (770, 1910)))
    for i in (1, 2, 3):
        x = 190 + 330 * (i - 1)
        s.part("Button", f"IR{i}", at=(x, 2160), label=str(i), label_facing="center")
        # The non-interrupt lessons expose these as independent switch testers.
        led = f"W{i}" if board.irq else f"IR{i}"
        name = f"IRQ{i}" if board.irq else f"Test {i}"
        s.part("LED", led, at=(x + 180, 2160), label=name, active_high=True)
    probe(s, "Elapsed", (650, 2010), "cycles")
    probe(s, "Elapsed.hex", (960, 2010), "cycles", "hex")
    if not board.ideal:
        s.nets["Clock"].extend(s.nets.pop("CLK"))


def display(s: Logic, batch: sdk.EditBatch) -> None:
    frame(batch, 5720, 1560, 920, 400, "ECALL   /   a7 = 34")
    panel = s.c.add_hex_display(
        (6230, 1750), digits=8, show_dp=False, background=(23, 39, 56, 255),
        on_color=(64, 240, 190, 255), off_color=(49, 73, 86, 255),
    )
    s.nets["LedData"].append(panel["value"])
    # Approach the bus below the ideal pipeline's Run feedback.
    s.c.add_callout(
        (5910, 1870), dx=280, dy=-110, elbow="hv", label="LedData  /  32 bits",
        color="#516783", font={"size": 17},
    )
    s.c.add_callout((6390, 1860), dx=0, dy=-90, label="Latched a0", color="#097C75", font={"size": 17})


def statistics(s: Logic, batch: sdk.EditBatch, board: Board) -> None:
    frame(batch, 1220, 1560, 1700, 740, "Performance counters")
    names = ["cycles"]
    inputs = ["CLK", "RST", "Run"]
    if not board.ideal:
        names += ["data", "load", "redirect", "branches", "taken", "jumps", "wait"]
        inputs += [
            "Live",
            "Stall",
            "LoadUse",
            "Miss" if board.prediction else "Taken",
            "Branch",
            "Hit",
            "Jump",
        ]
    if board.prediction:
        inputs += ["Correct", "Wrong"]
        names += ["good", "bad"]
    if board.irq:
        inputs += ["Accept", "Return", "Drain"]
        names += ["accepts", "returns", "drains"]
    s.unit(COUNTERS, (1460, 1670), *inputs, *names, *([] if board.ideal else ["bubbles"]))
    for i, key in enumerate(names):
        probe(s, EVENTS[key], (1900 + 320 * (i // 5), 1690 + 120 * (i % 5)), key)
    if not board.ideal:
        probe(s, "Bubbles", (2540, 2170), "bubbles")
    else:
        # The ideal board has no jump or load-use counters. Their 16-bit
        # dashboard lanes remain high impedance in the course interface.
        s.part(
            "Controlled Buffer",
            "Unused",
            s.const(0, 16, (1850, 1970)),
            s.const(at=(1990, 2050)),
            at=(1990, 1970),
            bits=16,
        )
        probe(s, "Jumps (N/A)", (2220, 1930), "Unused")
        probe(s, "Load-use (N/A)", (2220, 2070), "Unused")
        probe(s, "Bubbles", (2540, 1930), s.const(0, 16, (2440, 1930)))
        probe(s, "Taken", (2540, 2070), s.const(0, 16, (2440, 2070)))
    frame(batch, 4540, 1560, 1140, 740, "Memory and cycle monitor")
    for i, (name, net, radix) in enumerate(
        (
            ("Cycles", "cycles", "unsigned"),
            ("Cycles.hex", "cycles", "hex"),
            ("Address", "M.result", "hex"),
            ("Store", "MemWrite", "binary"),
            ("Load", "M.data", "hex"),
            ("Write data", "MDin", "hex"),
        )
    ):
        probe(s, name, (4790 + 460 * (i % 2), 1740 + 200 * (i // 2)), net, radix)


def supervisor(s: Logic, batch: sdk.EditBatch, board: Board) -> None:
    if not board.irq and not board.prediction:
        frame(batch, 2960, 1560, 1540, 740, "ALU operands and control flow", "#9D5714")
        lanes = [
            ("X", "X"),
            ("Y", "Y"),
            ("Immediate", "EX.imm"),
            ("Result", "EX.result"),
            ("Target", "Target"),
            ("Branch taken", "Taken"),
        ]
        if board.forwarding:
            lanes += [("Forward A", "EX.sel1"), ("Forward B", "EX.sel2"), ("Load-use stall", "Stall")]
        elif not board.ideal:
            lanes += [("RAW stall", "Stall"), ("Load-use", "LoadUse"), ("Flush ID", "FlushD")]
        for i, (label, signal) in enumerate(lanes):
            probe(
                s, label, (3200 + 460 * (i % 3), 1740 + 200 * (i // 3)), signal, "hex" if i < 5 else "binary"
            )
    elif board.irq:
        frame(batch, 2960, 1560, 1540, 740, "Interrupt arbitration and return stack", "#146A79")
        s.unit(
            IRQ,
            (3280, 1660),
            "IR1",
            "IR2",
            "IR3",
            "CLK",
            "RST",
            "Run",
            "IF.PC",
            "ID.IR",
            "EX.IR",
            "MEM.IR",
            "WB.IR",
            "W1",
            "W2",
            "W3",
            "IE",
            "Active",
            "Depth",
            "EPC",
            "Drain",
            "Accept",
            "Return",
            "Flow",
            "Vector",
        )
        for i, (key, radix) in enumerate(
            (
                ("IE", "binary"),
                ("Active", "unsigned"),
                ("Depth", "unsigned"),
                ("EPC", "hex"),
                ("Drain", "binary"),
            )
        ):
            probe(s, "IRQ." + key, (3830, 1700 + 120 * i), key, radix)
    elif board.prediction:
        frame(batch, 2960, 1560, 1540, 740, "Branch prediction   /   16 entries", "#146A79")
        s.unit(
            PREDICTOR,
            (3350, 1630),
            "IF.PC",
            "IF.IR",
            "EX.PC",
            "EX.IR",
            "Target",
            "Taken",
            "Branch",
            "Jump",
            "Live",
            "Hold",
            "Squash",
            "FlushD",
            "Run",
            "CLK",
            "RST",
            "Pred",
            "Actual",
            "Miss",
            "Correct",
            "Wrong",
        )
        for i, key in enumerate(("Pred", "Actual", "Miss", "Correct", "Wrong")):
            probe(s, key, (3920, 1700 + 120 * i), key, "hex" if i < 2 else "binary")


def units(board: Board) -> dict[str, Callable[[Logic], None]]:
    blocks: dict[str, Callable[[Logic], None]] = {
        "RV32 fields": fields,
        "Immediates": immediates,
        "Issue": partial(issue, board=board),
        "Branch": execute,
        "Load data": load_data,
        "Commit": partial(commit, board=board),
        "Event count": event_counter,
        COUNTERS: partial(counters, board=board),
    }
    if not board.ideal:
        blocks["Hazards"] = partial(hazards, board=board)
        blocks["Fetch control"] = partial(flow, board=board)
    if board.forwarding:
        blocks["Forward"] = forwarding
    if board.prediction:
        blocks.update(
            {
                "BTB entry": predictor_entry,
                "BTB bank": partial(btb, bank=True),
                "BTB": partial(btb, bank=False),
                PREDICTOR: predictor,
            }
        )
    if board.irq:
        blocks.update({"IRQ request": request, "Return stack": stack, "IRQ priority": priority, IRQ: interrupts})
    return blocks


def populate(project: sdk.Project, board: Board, output: Path) -> None:
    ids = {}
    for name in LIBRARIES:
        ids.update(import_library(project, LIBRARY / name))
    stages = {c["id"]: c for c in project.snapshot(fields=["interface_ports"])["circuits"]}
    source = plugin_source(project.client, "course", output)
    with project.edit() as batch:
        main = batch.circuit(1)
        probes = [
            main.add_plugin(source, "riscv-probe", (x + width // 20 * 10 + 270, 190))
            for x, width, _, _ in PANELS
        ]
    monitors = [batch.change(probe)["id"] for probe in probes]
    for name, build in units(board).items():
        change = project.patch(sdk.PatchBuilder().add_circuit(name))["changes"][0]
        if change["op"] != "add_circuit":
            raise ValueError(change)
        ids[name] = change["id"]
        with project.edit(policy=local_policy()) as edit:
            logic = Logic(edit.circuit(ids[name]), ids)
            build(logic)
            # Keep the IRQ pause feedback clear of the register caption.
            logic.route(
                row_gap=70 if board.irq and name == "Commit" else 80,
                quality="tidy" if name == "IRQ priority" else "legacy",
            )
            if board.irq and name == "Issue":
                store = logic.pins["StoreEn"]
                logic.c.update(store.component, {"label_facing": "west"})
                logic.c.reroute_nets(
                    endpoints=[store], order="optimized", quality="tidy", avoid_labels="estimated"
                )
            if board.prediction and name == "Fetch control":
                # Keep the north label. Only its conservative estimate covers the escape.
                logic.c.reroute_nets(
                    endpoints=[logic.pins["Squash"]],
                    order="optimized",
                    quality="tidy",
                    avoid_labels="estimated",
                    label_policy="soft",
                )
    policy = sdk.RoutingPolicy(
        preset="low_crossing",
        avoid_labels="estimated",
        tunnel_policy="auto",
        max_wire_span=1150,
        max_fanout_direct=5,
        max_crossings=10,
        forbid_dangling=True,
    )
    with project.edit(policy=policy) as edit:
        s = Logic(edit.circuit(1), ids)
        s.stages = stages
        readouts(s, edit, monitors)
        fetch(s, board)
        decode(s, board)
        alu(s, board)
        memory(s, board)
        writeback(s, board)
        statistics(s, edit, board)
        supervisor(s, edit, board)
        controls(s, edit, board)
        display(s, edit)
        # Reserve width-caption lanes immediately below the horizontal tunnel stubs.
        # IF.PC by the PC register, ID.IR at IF/ID, MEM.IR at MEM/WB, and Cycles.hex.
        s.clearance.append(((290, 670), (330, 690)))
        if board.forwarding:
            s.clearance.extend([((1130, 710), (1170, 730)), ((5220, 710), (5260, 730))])
        s.clearance.append(((5180, 1760), (5210, 1780)))
        s.route(fixed=True)


# Unlabelled instruments appear in different orders in the first two course
# boards. Use the same physical probe and stage order as the recordings.
@dataclass(frozen=True)
class Instruments:
    probes: tuple[str, ...]
    stages: tuple[str, ...]


IDEAL = Instruments(
    (
        "Cycles.hex",
        "Jumps (N/A)",
        "Limit",
        "Cycles",
        "Elapsed.hex",
        "Load-use (N/A)",
        "MEM.Hex",
        "Bubbles",
        "Taken",
        "WB.Hex",
        "EX.Hex",
        "Elapsed",
        "ID.Hex",
        "IF.Hex",
    ),
    ("EX", "MEM", "ID", "IF", "WB"),
)
BUBBLE = Instruments(
    (
        "Cycles.hex",
        "Limit",
        "ID.Hex",
        "IF.Hex",
        EVENTS["jumps"],
        EVENTS["load"],
        "EX.Hex",
        "Elapsed.hex",
        "WB.Hex",
        "Bubbles",
        EVENTS["taken"],
        "Cycles",
        "Elapsed",
        "MEM.Hex",
    ),
    ("IF", "EX", "MEM", "WB", "ID"),
)
REDIRECT = Instruments(
    (
        EVENTS["load"],
        EVENTS["jumps"],
        "IF.Hex",
        "Cycles.hex",
        "Cycles",
        "Bubbles",
        EVENTS["taken"],
        "WB.Hex",
        "Elapsed.hex",
        "EX.Hex",
        "Elapsed",
        "MEM.Hex",
        "ID.Hex",
        "Limit",
    ),
    ("MEM", "IF", "ID", "EX", "WB"),
)
IRQ_REGS = [f"IRQ{i}.{name}" for i in (1, 2, 3) for name in ("AckPulse", "Capture", "Pending")] + [
    "Disabled",
    "Active",
    "EPC",
    "Prev1",
    "EPC2",
    "Prev2",
    "EPC3",
    "Prev3",
    "Depth",
]


Channel = tuple[str, str, int]


def trace_targets(snapshot: sdk.ProjectSnapshot, board: Board) -> dict[Channel, sdk.SignalTarget]:
    circuits = {c["id"]: c for c in snapshot["circuits"]}
    root = circuits[snapshot["main"]]
    regs: dict[str, sdk.SignalTarget] = {}

    def registers(sheet: sdk.CircuitSnapshot, path: list[sdk.Selector], prefix: str = "") -> None:
        for c in sheet["components"]:
            label = c.get("label", "")
            if c["kind"] == "Register":
                regs[prefix if label == "Value" else prefix + label] = {"id": c["id"], "path": path}
            elif "circuit_id" in c and c.get("circuit_name") in (
                "Commit",
                COUNTERS,
                PREDICTOR,
                IRQ,
                "IRQ request",
                "Return stack",
                "Event count",
            ):
                registers(
                    circuits[c["circuit_id"]],
                    [*path, c["id"]],
                    label + "." if c.get("circuit_name") == "IRQ request" else label,
                )

    registers(root, [])
    probes = {c.get("label", ""): c["id"] for c in root["components"] if c["kind"] == "Probe"}
    order = IDEAL if board.ideal else REDIRECT if board.forwarding else BUBBLE
    parts: dict[str, list[int]] = defaultdict(list)
    for c in root["components"]:
        parts[c["kind"]].append(c["id"])
    targets: dict[Channel, sdk.SignalTarget] = {}
    for c in root["components"]:
        if c["kind"] in ("Pin", "RAM", "Clock", "Button", "Counter"):
            targets[c["kind"], c.get("label", ""), 0] = {"id": c["id"]}
    for name, target in regs.items():
        key = ("Register", "", IRQ_REGS.index(name)) if name in IRQ_REGS else ("Register", name, 0)
        targets[key] = target
    for i, name in enumerate(order.probes):
        targets["Probe", "", i] = {"id": probes[name]}
    labels = [stage + ".PC" for stage in STAGES]
    if board.prediction:
        labels.extend((EVENTS["good"], EVENTS["bad"]))
    if board.irq:
        labels.extend(
            (
                "IRQ.IE",
                "IRQ.Active",
                "IRQ.Depth",
                "IRQ.EPC",
                "IRQ.Drain",
                EVENTS["accepts"],
                EVENTS["returns"],
                EVENTS["drains"],
            )
        )
    for name in labels:
        targets["Probe", name, 0] = {"id": probes[name]}
    for i, stage in enumerate(order.stages):
        targets["Plugin component", "", i] = {"id": parts["Plugin component"][STAGES.index(stage)]}
    (display,) = parts["Hex Digit Display"]
    targets["Hex Digit Display", "", 0] = {"id": display}
    for i, led in enumerate(parts["LED"]):
        targets["LED", "", i] = {"id": led}
    return targets


# SHA-256 of the original four-state rows in (kind, label, occurrence, port)
# order, with one MSB-first display word, then RAM extent and words including holes.
# This keeps --verify useful in a release without the large reference traces.
FINGERPRINTS = {
    "ideal-pipeline": "3770e8afc71ad9308e365296f66de5fcd0963206de5d122d51448e6eb9440eec",
    "bubble-pipeline": "5e301136692d342e7d2973707f4de2e9d9d248c49a7bc3ae40756e0917dd1a91",
    "redirect-pipeline": "de54545ccc7b07d6b69f35efae5165927273ba040b039c6c52ff6547e829749b",
    "dynamic-branch-prediction": "3af8a436854c1f7aa5a4a97965338c60996424c0e8f092d6b04e82854ddb92fa",
    "pipeline-interrupt": "2008bd35c996ca838d11a1287025e8df4573b57203373010ecf530c863375fa3",
    "pipeline-interrupt-benchmark": "49915fd5c20dff8e7b377a2df85d93aa16a3d8aee0bf23cee91209e9f0143a9f",
}


def verify_fingerprint(project: sdk.Project, board: Board, targets: dict[Channel, sdk.SignalTarget]) -> None:
    watch: list[sdk.SignalTarget] = []
    for key, target in sorted(targets.items()):
        for port in range(7 if key[0] == "RAM" else 1):
            watch.append({**target, "port": port})

    trace = Trace(project, watch)
    advance, pulse = trace.advance, trace.pulse
    nested = board.stem == "pipeline-interrupt"
    if nested:
        advance(2048)
    pulse("总复位", 4 if nested else 0)
    advance(100 if nested else 1024)
    if board.irq:
        pulse("继续运行")
        for i in ("1", "2", "3"):
            pulse(i)
            advance(140)
        advance(4096 if nested else 1024)
    ram = targets["RAM", "", 0].get("id")
    if ram is None:
        raise ValueError("Missing data RAM")
    trace.check(board.stem, FINGERPRINTS[board.stem], ram)


def check_routes(board: Board, circuits: list[sdk.CircuitMetrics], project: sdk.Project) -> None:
    """Check the specific nets as well as the worst pair on each Commit sheet."""
    sheets = {c["name"]: c for c in circuits}

    def signal(sheet: str, label: str) -> sdk.LongestNetMetric:
        (net,) = (n for n in sheets[sheet]["nets"] if n["label"] == label)
        return net

    bus = signal(board.main, "LedData")
    if bus["crossings"] or bus["fanout"] != 3:
        raise ValueError(f"Display bus in {board.stem} {bus}")
    worst = sheets["Commit"]["max_detour_ratio"]
    if worst is None or worst > 1.5:
        raise ValueError(f"Commit detour in {board.stem} {worst}")
    if board.forwarding:
        ratio = signal("Forward", "MEM")["length_over_span"]
        if ratio is None or ratio > 1.5:
            raise ValueError(f"Forward MEM fanout in {board.stem} {ratio}")
    if board.irq:
        store = signal("Issue", "StoreEn")
        if store["wire_length"] > 1080 or store["bends"] > 4 or store["crossings"] > 5 or store["backtracks"]:
            raise ValueError(f"StoreEn detour in {board.stem} {store}")
    if board.prediction:
        squash = signal("Fetch control", "Squash")
        (control,) = project.snapshot("Fetch control", kinds=["Pin"], label_contains="Squash")["circuits"]
        (pin,) = control["components"]
        turns = [
            s
            for s in sheets["Fetch control"]["quality_samples"]
            if s["kind"] == "backtrack" and s["net_id"] == squash["id"]
        ]
        if (
            squash["wire_length"] > 1410
            or squash["crossings"] > 8
            or len(turns) != squash["backtracks"]
            or any(t["component_id"] == pin["id"] for t in turns)
        ):
            raise ValueError(f"Squash detour in {board.stem} {squash}")


def verify(project: sdk.Project, board: Board, golden: Path | None) -> None:
    snapshot = project.snapshot()
    targets = trace_targets(snapshot, board)
    if golden is not None:
        path = golden / f"{board.stem}.json"
        trace = json.loads(path.read_text(encoding="utf-8"))
        mapped = {
            s["id"]: targets[s["kind"], s["label"], s["index"]]
            for s in trace["signals"] if s["kind"] != "Hex Digit Display"
        }
        verify_golden(project, board.stem, targets=mapped, directory=golden)
    else:
        verify_fingerprint(project, board, targets)
    check_course_digits(project)


def build_all(ctx: sdk.Context, check: bool, golden: Path | None) -> None:
    for board in BOARDS:
        output = EXAMPLES / f"{board.stem}.lrs"
        totals = build_checked(
            ctx.client,
            output,
            board.main,
            partial(populate, board=board, output=output),
            verify=check,
            modules=("course",),
            libraries=LIBRARIES,
            display="LedData",
        )
        print(f"{output.name} {totals}", flush=True)
        if check:
            with open_project(ctx.client, output) as saved:
                verify(saved, board, golden)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--verify", action="store_true", help="Build twice and replay the course traces")
    golden_option(parser)
    args = parser.parse_args()
    with host() as ctx:
        build_all(ctx, args.verify, args.golden_dir)


if __name__ == "__main__":
    main()
