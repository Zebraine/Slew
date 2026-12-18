#!/usr/bin/env python3
"""Route the course interrupt pipeline without tunnels using logisim-agent."""

import argparse
import hashlib
import json
import os
import subprocess
from collections import Counter, defaultdict
from contextlib import contextmanager
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
BINARY = "logisim-agent.exe" if os.name == "nt" else "logisim-agent"
AGENT = ROOT / BINARY if (ROOT / BINARY).is_file() else ROOT / "target/release" / BINARY
MODULE = ROOT / "plugins/course/course.wasm"
PROJECT = HERE / "pipeline-interrupt.lrs"
GOLDEN = ROOT / "examples/course/pipeline-interrupt.lrs"
MAIN = "◇流水多级中断"
SEED = "logisim-rs/pipeline-interrupt-minimal-tunnels/v1"


class RouteBlocked(ValueError):
    def __init__(self, index, op):
        super().__init__(f"Blocked route: {op}")
        self.index = index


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
                if error["code"] == "route_blocked":
                    raise RouteBlocked(index, op)
                raise ValueError(f"{tool}: {error} {op}")
            return reply["data"]

        yield call
        process.stdin.close()
        if process.wait():
            raise RuntimeError("Agent exited unsuccessfully")


@contextmanager
def session(call, path, *, create=False):
    if create:
        opened = call("project_create", path=str(path), main=MAIN, id_seed=SEED)
    else:
        opened = call("project_open", path=str(path))
    sid = opened["session_id"]
    try:
        if opened["partial"] or opened["warnings"]:
            raise ValueError(f"Incomplete import: {opened}")
        yield lambda tool, **args: call(tool, session=sid, **args)
    finally:
        call("project_close", session=sid)


def patch(run, ops):
    return run("project_patch", ops=ops, dry_run=False)["changes"]


class Layout:
    """Floor plans use the numeric IDs of the unmodified course snapshot."""

    def __init__(self):
        self.positions = {}
        self.headers = []
        self.facing = {}

    def row(self, x, y, *ids, pitch=200):
        for i, key in enumerate(ids):
            if key:
                if key in self.positions:
                    raise ValueError(f"Duplicate placement {key}")
                self.positions[key] = [x + i * pitch, y]

    def block(self, x, y, title, rows, dx=200, dy=140):
        if title:
            self.title(x, y - 30, title)
        for i, row in enumerate(rows):
            self.row(x, y + 100 + i * dy, *row, pitch=dx)

    def title(self, x, y, text):
        self.headers.append(
            {
                "op": "add_component",
                "kind": "Text",
                "position": [x, y],
                "properties": {
                    "text": text,
                    "halign": "left",
                    "valign": "center",
                    "font": {"size": 19, "bold": True},
                    "color": [33, 123, 157, 255],
                },
            }
        )


def dashboard(p):
    p.block(100, 50, "RESET     GO", [(1043, 318)], dx=140)
    p.block(100, 220, "IRQ      WAIT", [(63, 391), (439, 608), (39, 798)], dx=140, dy=90)
    p.title(390, 50, "LedData  /  32-bit display")
    p.row(420, 190, 998, 867, 182, 313, 1074, 276, 341, 100, pitch=70)
    p.row(650, 320, 139)
    p.row(910, 360, 678)
    p.title(560, 440, "Branch hits       Jumps")
    p.title(890, 440, "Bubbles        Load-use")
    p.block(390, 470, "Cycles", [(854, 344, 64, 245, 34)], dx=160)
    p.block(
        1230,
        50,
        "Clock  /  pause after N ticks",
        [(939, 292, 856), (734, 413, 1098), (833, 1020, 488)],
        dx=170,
    )
    p.block(1250, 500, "Cycle taps", [(190, 105, 480)], dx=150)
    stages = [
        ("IF", 404, 128, 5, 91, 242, 976),
        ("ID", 365, 931, 765, 909, 491, 1071),
        ("EX", 717, 646, 625, 542, 745, 970),
        ("MEM", 320, 925, 747, 908, 169, 180),
        ("WB", 358, 571, 635, 450, 1069, 378),
    ]
    for i, (name, a, b, c, d, probe, pin) in enumerate(stages):
        x = 1840 + 340 * i
        p.title(x, 50, f"{name}   /   PC + IR")
        p.row(x, 150, a, b, pitch=110)
        p.row(x, 330, c, d, pitch=110)
        p.row(x + 80, 450, probe)
        p.row(x + 50, 580, pin)
    p.block(3700, 50, "Commit", [(40, 185), (1072, 744)])
    p.block(3700, 370, "Interrupt status", [(1914, 1916, 1918), (1920, 1922)])
    p.block(4330, 50, "IRQ totals", [(1925,), (1927,), (1929,)])
    p.block(
        4700,
        50,
        "Retired cycles  /  data, control and load stalls",
        [(703, 799), (514, 879, 579), (932, 468), (522, 73)],
        dy=150,
    )
    p.block(
        5350, 50, "Branches  /  taken, jump, system", [(93, 462), (232, 835), (640, 510), (954, 157)], dy=150
    )
    p.block(
        5920, 50, "Interrupt accounting", [(1883, 1875), (1896, 1888), (1909, 1901), (1868, 1871)], dy=150
    )


def pipeline(p):
    p.block(
        140,
        910,
        "01   FETCH   /   program memory",
        [(362, 373, 414, 516), (195, 436, 1211, 337), (463, 1809)],
    )
    p.row(1020, 980, 523)
    p.block(140, 1520, "Fetch permission", [(531, 852, 332, 630), (1048, 1221, 1781, 1785), (1774, 1777)])
    p.block(
        1490,
        910,
        "02   DECODE   /   instruction fields",
        [
            (777, 609, 930, 430),
            (1019, 864, 1070, 1720),
            (840, 871, 492, 977),
            (829, 595, 342, 710),
            (85, 306, 855, 203),
        ],
    )
    p.block(1490, 1680, "Branch and jump immediates", [(599, 919, 1001, 317), (723, 133, 310, 968)])
    p.title(2320, 910, "Hardwired control")
    p.row(2350, 1010, 196)
    p.row(2790, 1080, 586, 804)
    p.row(2790, 1340, 515, 452)
    p.block(2320, 1600, "Register file  /  bypass", [(623, 0, 0, 1110), (916, 0, 0, 1115)])
    p.row(2490, 1680, 257)
    p.row(3340, 980, 636)
    p.block(3900, 910, "03   EXECUTE   /   ALU", [(129, 116, 0, 0, 649, 339), (1120, 9, 0, 0, 147, 1014)])
    p.row(4290, 1010, 1082)
    p.row(3900, 1320, 1124, 1129, 1041, 750)
    p.block(
        3900,
        1440,
        "Branch compare and redirect",
        [(218, 568, 727, 554, 111, 251), (913, 924, 1005, 665), (999, 550, 793, 153, 58)],
    )
    p.row(5160, 980, 115)
    p.block(
        5720, 910, "04   MEMORY   /   RAM", [(797, 1054, 186), (482, 417, 485), (1088, 1096)], dx=230, dy=200
    )
    p.block(5720, 1590, "Store enable", [(980, 1207, 1814)])
    p.row(6470, 980, 1053)
    p.block(7020, 910, "05   WRITE BACK", [(102, 25), (213, 59, 438), (587, 1091, 401), (708, 1077)])
    p.row(7440, 840, 1216)
    p.block(7020, 1610, "Pause and resume", [(1842, 1850, 1853), (1857, 1860, 1864), (249, 947, 127)])


def hazards(p):
    p.block(140, 2210, "Kill and hold", [(181, 158, 10), (92, 1233, 1797), (429, 1225, 1789), (1793,)])
    p.block(820, 2210, "Flush", [(385, 440, 146), (1229, 1801), (1237, 1805)])
    p.block(
        1490,
        2210,
        "Opcode and source use",
        [(99, 885, 846, 423), (655, 746, 1034, 772), (226, 321, 35, 500), (951, 86, 280), (997, 816)],
    )
    p.block(
        2370,
        2210,
        "RAW hazards   /   EX",
        [(915, 447, 1011), (637, 859, 766), (32, 289, 451), (231, 403, 705)],
    )
    p.block(3030, 2210, "MEM", [(443, 553, 619), (534, 732, 1055), (134, 629, 503), (888, 334, 617)])
    p.block(3690, 2210, "WB", [(927, 201, 219), (693, 459, 1044), (1056, 1102, 555), (689,)])
    p.block(
        4350,
        2210,
        "Forwarding   /   MEM before WB",
        [(1134, 1137), (1141, 1145, 1157, 1162), (1149, 1153), (1167, 1171, 1183, 1188), (1175, 1179)],
    )
    p.block(
        5260,
        2210,
        "Event counters   /   qualify commits",
        [
            (277, 560, 118, 1241, 1818),
            (296, 31, 14, 1245, 1822),
            (941, 1249, 1826),
            (96, 1253, 1830),
            (890, 1257, 1834),
            (161, 1261, 1838),
            (736, 26),
        ],
        dy=120,
    )
    p.block(
        6450,
        2210,
        "System and halt",
        [(1196, 1200, 548, 1204), (697, 410, 991, 631), (953, 56, 889, 205), (101, 1273)],
    )
    p.block(6450, 2910, "Spare constants", [(776, 712, 974, 187, 1269)])


def interrupts(p):
    for i in range(3):
        base = 1311 + i * 51
        p.block(
            160,
            3450 + 490 * i,
            f"IRQ {i + 1}   /   capture, acknowledge, pending",
            [[base + k for k in (0, 4, 8, 17)], [base + k for k in (21, 30, 34, 37, 41)]],
            dx=240,
            dy=190,
        )
    p.row(160, 4890, 1267)
    p.block(1480, 3450, "Priority arbitration", [(1463, 1467, 1471), (1474, 1478, 1482), (1486, 1490)])
    p.block(1480, 4030, "Eligibility and drain", [(1500, 1504, 1508), (1512, 1516, 1758)])
    p.block(1480, 4500, "Redirect and squash", [(1764, 1768, 1771)])
    p.block(2250, 3450, "Pipeline empty", [(1728, 1732, 1736, 1740), (1744, 1748, 1752)])
    p.block(
        2250,
        3920,
        "CSR   /   mask and unmask",
        [(1281, 1285, 1497, 1494), (1520, 1524, 1527, 1531), (1535, 1539)],
    )
    p.block(2250, 4500, "Return decode", [(1277, 1303, 1724, 1307)])
    p.block(3270, 3450, "Interrupt vectors", [(1560, 1565), (1570, 1575)], dx=280, dy=220)
    p.block(3270, 4100, "Next PC", [(1708, 1713)])
    p.block(3270, 4500, "Stack control", [(1289, 1293, 1580), (1296, 1300)])
    p.block(
        4210,
        3450,
        "EPC stack   /   push on accept, pop on return",
        [(1599, 1604), (1627, 1632), (1655, 1660)],
        dx=250,
        dy=260,
    )
    p.block(5210, 3450, "Interrupted service IDs", [(1613, 1618), (1641, 1646), (1669, 1674)], dx=250, dy=260)
    p.block(
        6090, 3450, "Active service and nesting depth", [(1584, 1589), (1687, 1692, 1697)], dx=250, dy=260
    )


def decode_logic(p, parts):
    # Preserve the source truth-table columns. Move the result pins to the right.
    columns = defaultdict(list)
    for key, c in parts.items():
        x, y = c["position"]
        if c["kind"] == "Pin":
            p.row(2180 if c["output"] else 120, y + 100, key)
        elif c["kind"] == "Splitter":
            p.row(370, y + 100, key)
        elif c["kind"] != "Constant":
            columns[x].append((y, key))
    for i, x in enumerate(sorted(columns)):
        for y, key in columns[x]:
            p.row(680 + 310 * i, y + 50, key)
    p.title(90, 50, "Opcode and function")


def stage_registers(p, parts):
    # The three register banks use the same row structure. Separate the
    # control-bus breakouts from the address and data lanes.
    p.title(240, 60, "Data in")
    p.title(590, 60, "Flush")
    p.title(810, 60, "Latch")
    p.title(1060, 60, "Data out")
    p.title(1530, 60, "Control bus")
    p.title(1510, 2770, "Spare splitters")
    for key, c in parts.items():
        x, y = c["position"]
        if x >= 1900:
            if y == 2960:
                x = 1510 + (x - 1980) * 2
            else:
                # Fan out inputs above outputs in ascending branch order.
                start = 920 if y < 1400 else 1440
                x, y = (
                    (2150 if c["kind"] == "Pin" else 1910),
                    (y - start) * 5 + (250 if start == 920 else 1400),
                )
        elif x == 1550:
            y = 810 if y == 1240 else 1960
        elif x < 500:
            x = 420 if c["kind"] == "Pull Resistor" else 260
        if y >= 2880 and x < 1000:
            if c["kind"] == "Pin":
                x = {"CLK": 1010, "气泡": 260}.get(c["label"], 700)
            elif c["kind"] == "Pull Resistor":
                x = 410 if y == 2940 else 610
        p.row(x, y, key)


def floor_plan(name, parts):
    p = Layout()
    if name == MAIN:
        dashboard(p)
        pipeline(p)
        hazards(p)
        interrupts(p)
    elif name.startswith("◇"):
        decode_logic(p, parts)
    elif name == "◆单周期硬布线控制器":
        p.block(120, 50, "", [(20, 32), (28, 8), (16,)], dy=190)
        p.row(320, 800, 25)
        p.row(320, 1080, 10)
        p.title(550, 50, "ALU control")
        p.row(550, 140, 26)
        p.row(1050, 300, 27, 4)
        p.title(550, 660, "Datapath control")
        p.row(550, 750, 1)
        p.block(1070, 570, "", [(3,), (30,), (12,), (21,), (17,), (24,), (29,), (7,), (15,)], dy=80)
        p.block(1350, 570, "", [(23, 34), (33, 2)])
    elif name == "◆ALU":
        p.block(120, 60, "Operands", [(27,), (41, 46), (55,)])
        p.block(630, 60, "Operation", [(k,) for k in (31, 16, 29, 17, 56, 39, 26, 40, 9, 53, 36, 47, 4)])
        p.row(940, 1700, 11)
        p.row(940, 1840, 34)
        p.title(1370, 70, "Result select")
        p.block(1370, 260, "", [(12, 22), (30, 14), (1, 24)], dy=540)
        p.row(1190, 560, 8)
        p.row(1190, 1100, 23)
        p.row(1190, 1640, 49)
        p.row(1570, 1660, 42, 18)
        p.title(540, 1630, "Compare")
        p.title(1520, 1550, "Flags")
        p.row(1570, 1830, 28)
        p.facing.update({22: "West", 14: "West"})
    elif name == "◆Regifile":
        p.row(160, 200, 4)
        p.row(160, 290, 9)
        p.row(500, 210, 1)
        p.row(670, 160, 3)
        p.row(670, 260, 6)
        p.row(240, 470, 7, 5, 2, 8, pitch=110)
    elif name == "◆IF/ID":
        p.block(190, 50, "", [(1, 15, 11, 9), (16, 18, 3, 20), (14, 10, 21, 2)], dx=240, dy=210)
        p.row(300, 230, 7)
        p.row(300, 440, 22)
        p.row(910, 430, 8)
        p.block(190, 740, "", [(12, 13, 19, 17), (6, 4, 5)])
    else:
        stage_registers(p, parts)
        if name == "◆ID/EX":
            p.title(220, 2170, "Destination and ALU")
    return p


def appearance(name, circuit, parts, ids):
    titles = {
        "◆单周期硬布线控制器": "Decode",
        "◇运算控制器自动生成": "ALU decode",
        "◇控制信号自动生成": "Control",
        "◆Regifile": "Registers",
    }
    order = [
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
    sides = defaultdict(list)
    for key, c in parts.items():
        if c["kind"] == "Pin":
            label = c["label"]
            side = "east" if c["output"] else "west"
            if label.upper() == "CLK":
                side = "south"
            elif label in ("气泡", "EN(低电平有效)", "AluOP", "WE"):
                side = "north"
            priority = order.index(label) if label in order else len(order)
            sides[side].append((priority, c["position"][1], key))
    width = 320
    height = 40 * (1 + max(len(sides["east"]), len(sides["west"])))
    ports = []
    for side, pins in sides.items():
        for i, (_, _, key) in enumerate(sorted(pins), 1):
            offset = 40 * i if side in ("west", "east") else width // (len(pins) + 1) // 10 * 10 * i
            ports.append({"pin": {"id": ids[key]}, "side": side, "offset": offset})
    return {
        "op": "set_appearance",
        "circuit": circuit,
        "width": width,
        "height": height,
        "title": titles.get(name, name[1:]),
        "ports": ports,
        "pin_labels": True,
    }


def nets(sheet):
    for net in sheet["nets"]:
        group = [(e["component_id"], e["port_index"]) for e in net["endpoints"] if e["kind"] != "Tunnel"]
        if group:
            yield group


def split_duplicate(sheets):
    parent = sheets[MAIN]
    (instance,) = [c for c in parent.parts.values() if c.get("circuit_name") == "◆IF/ID"]
    outputs = [
        (i, port["pin"])
        for i, port in enumerate(instance["interface_ports"])
        if port["label"] == "IR" and port["output"]
    ]
    a, b = outputs
    child = sheets["◆IF/ID"]
    if not any(
        (a[1], 0) in net
        and (b[1], 0) in net
        and any(child.parts[k]["kind"] == "Register" and port == 0 for k, port in net)
        for net in child.groups
    ):
        raise ValueError("Both IR outputs must share the register Q net")
    duplicate = instance["id"], b[0]
    (shared,) = [net for net in parent.groups if (instance["id"], a[0]) in net]
    shared.remove(duplicate)
    parent.groups.append([duplicate])


def clear_of_wires(bounds, wires, dx=0):
    (x, y), (u, v) = bounds
    for wire in wires:
        (a, b), (c, d) = wire["from"], wire["to"]
        if min(a, c) <= u + dx + 2 and max(a, c) >= x + dx - 2 and min(b, d) <= v + 2 and max(b, d) >= y - 2:
            return False
    return True


def finish_titles(run):
    # The router allows a wire along a body edge. Reserve slightly oversize
    # titles during routing, then inset the lettering off these edges.
    patch(
        run,
        [
            {
                "op": "update_component",
                "circuit": sheet["id"],
                "id": c["id"],
                "properties": {"font": {"size": 17}},
            }
            for sheet in indexed(run).values()
            for c in sheet["components"]
            if c["kind"] == "Text"
        ],
    )
    moves = []
    for sheet in indexed(run).values():
        for c in sheet["components"]:
            if c["kind"] != "Text":
                continue
            x, y = c["position"]
            for dx in (0, 10, -10, 20, -20, 30, -30, 40, -40):
                if clear_of_wires(c["bounds"], sheet["wires"], dx):
                    if dx:
                        moves.append(
                            {
                                "op": "move_component",
                                "circuit": sheet["id"],
                                "id": c["id"],
                                "position": [x + dx, y],
                            }
                        )
                    break
    if moves:
        patch(run, moves)


def check_bounds(sheet):
    occupied = []
    for c in sheet["components"]:
        (x, y), (u, v) = c["bounds"]
        for a, b, d, e, other in occupied:
            if x <= d and y <= e and a <= u and b <= v:
                raise ValueError(f"{sheet['name']}: collision {other} with {c['kind']} at {c['position']}")
        if c["kind"] == "Text" and not clear_of_wires(c["bounds"], sheet["wires"]):
            raise ValueError(f"Wire touches title {c['text']}")
        occupied.append((x, y, u, v, (c["kind"], c["position"])))


def tie_position(c, port):
    """Face a local constant into the nearest edge of its consumer."""
    x, y = c["ports"][port]["position"]
    (left, top), (right, bottom) = c["bounds"]
    _, facing, dx, dy = min(
        [
            (x - left, "East", -1, 0),
            (right - x, "West", 1, 0),
            (y - top, "South", 0, -1),
            (bottom - y, "North", 0, 1),
        ]
    )
    return [x + 40 * dx, y + 30 * dy], facing


class Sheet:
    def __init__(self, original, netlist):
        self.name = original["name"]
        self.parts = {c["id"]: c for c in original["components"] if c["kind"] not in ("Tunnel", "Text")}
        self.groups = list(nets(netlist))
        self.ids = {}
        self.component_count = sum(c["kind"] != "Tunnel" for c in original["components"])
        self.plan = floor_plan(self.name, self.parts)
        self.ties = {}
        for group in self.groups:
            if len(group) == 2:
                for i, (key, _) in enumerate(group):
                    if self.parts[key]["kind"] == "Constant":
                        self.ties[key] = group[1 - i]
        if set(self.plan.positions) != self.parts.keys() - self.ties.keys():
            raise ValueError(
                f"{self.name} placement mismatch: "
                f"{self.plan.positions.keys() ^ (self.parts.keys() - self.ties.keys())}"
            )

    def add(self, key, sheets, source):
        c = self.parts[key]
        pos = self.plan.positions[key]
        if "plugin" in c:
            plugin = c["plugin"]
            return {
                "op": "add_plugin",
                "source": source,
                "position": pos,
                "tool": plugin["tool"],
                "properties": plugin["properties"],
            }
        props = {k: c[k] for k in c["patchable_properties"] if k != "position"}
        if key in self.plan.facing:
            props["facing"] = self.plan.facing[key]
        op = {"op": "add_component", "kind": c["kind"], "position": pos, "properties": props}
        if "circuit_name" in c:
            op["circuit_id"] = sheets[c["circuit_name"]].id
        return op

    def place(self, run, sheets, source, instances=False):
        keys = [k for k, c in self.parts.items() if k not in self.ties and ("circuit_name" in c) == instances]
        ops = [self.add(k, sheets, source) for k in keys]
        if not instances:
            ops.extend(self.plan.headers)
        if ops:
            changes = patch(run, [dict(op, circuit=self.id) for op in ops])
            for k, change in zip(keys, changes):
                self.ids[k] = change["id"]

    def populate_ties(self, run, snapshot, sheets, source):
        parts = {c["id"]: c for c in snapshot["components"]}
        fanin = Counter(target for target, _ in self.ties.values())
        for k, (target, port) in self.ties.items():
            pos, facing = tie_position(parts[self.ids[target]], port)
            # Two ties on adjacent inputs need a small fan-out to clear their labels.
            if facing == "East" and fanin[target] >= 2:
                cy = parts[self.ids[target]]["position"][1]
                pos[1] += 20 if pos[1] > cy else -20
            self.plan.positions[k] = pos
            self.plan.facing[k] = facing
        if self.ties:
            ops = [dict(self.add(k, sheets, source), circuit=self.id) for k in self.ties]
            for k, change in zip(self.ties, patch(run, ops), strict=True):
                self.ids[k] = change["id"]

    def route(self, run, snapshot, sheets):
        check_bounds(snapshot)
        parts = {c["id"]: c for c in snapshot["components"]}
        for key, original in self.parts.items():
            if "circuit_name" in original:
                child = sheets[original["circuit_name"]]
                before = [child.ids[p["pin"]] for p in original["interface_ports"]]
                after = [p["pin"] for p in parts[self.ids[key]]["interface_ports"]]
                if before != after:
                    raise ValueError(f"Changed port order for {child.name}")

        def span(group):
            xs, ys = zip(*(parts[self.ids[k]]["ports"][i]["position"] for k, i in group))
            return max(xs) - min(xs) + max(ys) - min(ys)

        # Wire local paths first. Reserve exits from dense splitter banks
        # and long bus corridors before filling in interstage connections.
        def priority(group):
            distance = span(group)
            if self.name == MAIN and any(
                self.parts[k]["kind"] == "Splitter" and self.parts[k]["fanout"] >= 8 for k, _ in group
            ):
                return min(1000, distance), distance
            if self.name == MAIN and (distance >= 5000 or len(group) >= 12):
                return 1200, -distance
            return distance, 0

        ops = []
        for group in sorted(self.groups, key=priority):
            if len(group) > 1:
                endpoints = [{"id": self.ids[k], "port": i} for k, i in group]
                ops.append(
                    {"op": "connect_net", "circuit": self.id, "endpoints": endpoints, "fallback": "error"}
                )
        print(f"Routing {self.name}: {len(ops)} nets", flush=True)
        # A failed patch is atomic. Retain successful prefixes and try the
        # opposite search direction once, still requiring real wires.
        for start in range(0, len(ops), 64):
            pending = ops[start : start + 64]
            while pending:
                try:
                    patch(run, pending)
                    break
                except RouteBlocked as error:
                    i = error.index
                    pending[i]["endpoints"].reverse()
                    patch(run, pending[: i + 1])
                    pending = pending[i + 1 :]


def indexed(run, tool="project_snapshot"):
    return {c["name"]: c for c in run(tool)["circuits"]}


def construct(run, sheets, source):
    children = [s for s in sheets.values() if s.name != MAIN]
    sheets[MAIN].id = 1
    changes = patch(run, [{"op": "add_circuit", "name": s.name} for s in children])
    for s, change in zip(children, changes, strict=True):
        s.id = change["id"]
    for s in sheets.values():
        s.place(run, sheets, source)
    patch(run, [appearance(s.name, s.id, s.parts, s.ids) for s in children])
    for s in sheets.values():
        s.place(run, sheets, source, instances=True)
    snapshot = indexed(run)
    for s in sheets.values():
        s.populate_ties(run, snapshot[s.name], sheets, source)
    snapshot = indexed(run)
    for s in children + [sheets[MAIN]]:
        s.route(run, snapshot[s.name], sheets)
    finish_titles(run)


def inspect(run, sheets, source):
    project = run("project_snapshot")
    if project["plugin_sources"] != [source]:
        raise ValueError(f"Unexpected dependencies: {project['plugin_sources']}")
    netlist = indexed(run, "project_netlist")
    if sheets.keys() != netlist.keys():
        raise ValueError("Changed circuit definitions")
    for circuit in project["circuits"]:
        name = circuit["name"]
        sheet = sheets[name]
        check_bounds(circuit)
        if len(circuit["components"]) != sheet.component_count or any(
            c["kind"] == "Tunnel" or "plugin_error" in c for c in circuit["components"]
        ):
            raise ValueError(f"Unexpected components in {name}")
        if name != MAIN and not circuit["custom_appearance"]:
            raise ValueError(f"Missing symbol for {name}")
        # Opening a saved document allocates new numeric IDs. Match by our
        # unique anchors and check the complete terminal partition, including
        # floating pins, against the source netlist with the one IR split.
        by_pos = {tuple(c["position"]): c for c in circuit["components"] if c["kind"] != "Text"}
        if len(by_pos) != len(sheet.parts):
            raise ValueError(f"Component count changed in {name}")
        for k, pos in sheet.plan.positions.items():
            c, old = by_pos[tuple(pos)], sheet.parts[k]
            fields = set(old["patchable_properties"]) - {"position", "facing"}
            fields.update(("kind", "plugin", "circuit_name"))
            for field in fields:
                if c.get(field) != old.get(field):
                    raise ValueError(f"{name} component {k} changed {field}")
            sheet.ids[k] = c["id"]
        expected = {frozenset((sheet.ids[k], port) for k, port in group) for group in sheet.groups}
        actual = set(map(frozenset, nets(netlist[name])))
        if actual != expected:
            raise ValueError(f"{name} changed nets: {expected ^ actual}")
    result = run("project_check")
    if not result["ok"]:
        raise ValueError([d for d in result["diagnostics"] if d["severity"] == "error"])
    print(f"project_check: {result['summary']}")
    return project


def parity(original, rebuilt, main):
    observed = {"Pin", "Probe", "LED", "Register", "Counter", "Button", "Plugin component", "Clock"}
    keys = [k for k, c in main.parts.items() if c["kind"] in observed]
    status_indices = [keys.index(k) for k in (1916, 1918, 1925, 1927, 391, 608, 798)]
    sessions = [(original, keys), (rebuilt, [main.ids[k] for k in keys])]
    for run, _ in sessions:
        state = run("simulation_open", mode="stable")
        if state["engine"] != "stable" or state["fallback_reason"] or state["diagnostics"]:
            raise ValueError(f"Stable initialization failed: {str(state)[:500]}")
    transitions = []
    elapsed = 0

    def advance(ticks):
        nonlocal elapsed
        while ticks:
            count = min(ticks, 512)
            results = [
                run("simulation_run", ticks=count, sample_every=1, watch=watch) for run, watch in sessions
            ]
            for state in results:
                if (
                    state["engine"] != "stable"
                    or state["failure"]
                    or state["diagnostics"]
                    or state["ticks_advanced"] != count
                    or len(state["trace"]) != count
                ):
                    raise ValueError(f"Stable simulation failed at tick {elapsed}")
            for a, b in zip(results[0]["trace"], results[1]["trace"], strict=True):
                elapsed += 1
                if a["tick"] != elapsed or b["tick"] != elapsed:
                    raise ValueError("Out-of-order sample")
                if a["values"] != b["values"]:
                    raise ValueError(
                        f"Mismatch at tick {elapsed}: "
                        + str(
                            [
                                (k, x, y)
                                for k, x, y in zip(keys, a["values"], b["values"], strict=True)
                                if x != y
                            ]
                        )
                    )
                # Service, nesting depth, accepts, returns and wait LEDs.
                status = tuple(int(a["values"][i], 2) for i in status_indices)
                if not transitions or transitions[-1][1] != status:
                    transitions.append((elapsed, status))
            ticks -= count

    def pulse(key):
        for level in (1, 0):
            original("simulation_set_input", id=key, value=level)
            rebuilt("simulation_set_input", id=main.ids[key], value=level)
            advance(4)

    advance(2048)
    pulse(1043)  # RST
    advance(100)
    pulse(318)  # Go
    for button in (63, 439, 39):  # Preempt the previous handler after it re-enables interrupts.
        pulse(button)
        advance(140)
    advance(4096)
    # Equality would also pass with inactive stimuli. Check actual entry and return.
    levels = [(t, state) for t, state in transitions if state[2] + state[3]]
    if (
        not levels
        or max(s[1] for _, s in levels) != 3
        or levels[-1][1] != (0, 0, 3, 3, 0, 0, 0)
        or not any(s[4:] == (1, 1, 1) for _, s in levels)
    ):
        raise ValueError(f"Incomplete interrupt exercise: {transitions}")
    print(f"Stable: {elapsed} ticks x {len(keys)} signals, exact four-state match")
    print(f"IRQ transitions: {transitions}")


def verify_behavior(original, rebuilt, main):
    for name in ("◇运算控制器自动生成", "◆ALU", "◆单周期硬布线控制器", "◇控制信号自动生成"):
        result = rebuilt(
            "circuit_equivalence",
            circuit_a=name,
            circuit_b=name,
            other_path=str(GOLDEN),
            samples=65536,
            seed=1,
        )
        if not result["equivalent"]:
            raise ValueError(result)
        print(f"{name}: {result['proof']}, {result['evaluated_vectors']} vectors")
    parity(original, rebuilt, main)


def build(call, output, verify):
    output = output.resolve()
    if output.suffix != ".lrs" or output == GOLDEN or output.exists() and output.samefile(GOLDEN):
        raise ValueError("Choose a .lrs file distinct from the course project")
    destination = {}
    if output.exists():
        destination["expected_sha256"] = hashlib.sha256(output.read_bytes()).hexdigest()
    with session(call, GOLDEN) as original:
        project = original("project_snapshot")
        netlist = indexed(original, "project_netlist")
        sheets = {c["name"]: Sheet(c, netlist[c["name"]]) for c in project["circuits"]}
        split_duplicate(sheets)
        (dependency,) = project["plugin_sources"]
        source = dict(dependency, path=Path(os.path.relpath(MODULE, output.parent)).as_posix(), fallback="")
        with session(call, output, create=True) as run:
            construct(run, sheets, source)
            inspect(run, sheets, source)
            run("project_save", backup=False, **destination)
        with session(call, output) as run:
            saved = inspect(run, sheets, source)
            for c in saved["circuits"]:
                print(f"{c['name']}: {len(c['components'])} components, {len(c['wires'])} wires")
            print(f"{output}: {saved['source_sha256']}")
            if verify:
                verify_behavior(original, run, sheets[MAIN])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=PROJECT)
    parser.add_argument("--wasm-cache", type=Path)
    parser.add_argument("--verify", action="store_true")
    args = parser.parse_args()
    with agent(args.wasm_cache) as call:
        build(call, args.output, args.verify)


if __name__ == "__main__":
    main()
