#!/usr/bin/env python3
"""Rebuild and verify the course interrupt pipeline with the bundled CLI SDK."""

import argparse
import hashlib
import os
import sys
from collections import Counter, defaultdict
from collections.abc import Iterator, Sequence
from pathlib import Path
from typing import cast

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from showcase_sdk import MANAGED, ROOT, host, open_project, sdk

HERE = Path(__file__).resolve().parent
MODULE = ROOT / "plugins/course/course.wasm"
PROJECT = HERE / "pipeline-interrupt.lrs"
GOLDEN = ROOT / "examples/course/pipeline-interrupt.lrs"
MAIN = "◇流水多级中断"
SEED = "slew/pipeline-interrupt-minimal-tunnels/v1"


Endpoint = tuple[int, int]


def added_id(change: sdk.PatchChange) -> int:
    if "id" not in change:
        raise ValueError(f"Missing ID in {change['op']}")
    return change["id"]


class Layout:
    """Floor plans use the numeric IDs of the unmodified course snapshot."""

    def __init__(self):
        self.positions: dict[int, list[int]] = {}
        self.headers: list[tuple[int, int, str]] = []
        self.facing: dict[int, str] = {}

    def row(self, x: int, y: int, *ids: int, pitch: int = 200) -> None:
        for i, key in enumerate(ids):
            if key:
                if key in self.positions:
                    raise ValueError(f"Duplicate placement {key}")
                self.positions[key] = [x + i * pitch, y]

    def block(
        self, x: int, y: int, title: str, rows: Sequence[Sequence[int]], dx: int = 200, dy: int = 140
    ) -> None:
        if title:
            self.title(x, y - 30, title)
        for i, row in enumerate(rows):
            self.row(x, y + 100 + i * dy, *row, pitch=dx)

    def title(self, x: int, y: int, text: str) -> None:
        self.headers.append((x, y, text))

    def add_titles(self, patch: sdk.PatchBuilder, circuit: int) -> None:
        for x, y, text in self.headers:
            patch.add_component(
                "Text",
                (x, y),
                owner=circuit,
                properties={
                    "text": text,
                    "halign": "left",
                    "valign": "center",
                    "font": {"size": 19, "bold": True},
                    "color": [33, 123, 157, 255],
                },
            )


def dashboard(p: Layout) -> None:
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
    stage_readouts(p, 1840, 340)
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
        5350,
        50,
        "Branches  /  taken, jump, system",
        [(93, 462), (232, 835), (640, 510), (954, 157)],
        dy=150,
    )
    p.block(
        5920, 50, "Interrupt accounting", [(1883, 1875), (1896, 1888), (1909, 1901), (1868, 1871)], dy=150
    )


def stage_readouts(p: Layout, start: int, pitch: int) -> None:
    stages = [
        ("IF", 404, 128, 5, 91, 242, 976),
        ("ID", 365, 931, 765, 909, 491, 1071),
        ("EX", 717, 646, 625, 542, 745, 970),
        ("MEM", 320, 925, 747, 908, 169, 180),
        ("WB", 358, 571, 635, 450, 1069, 378),
    ]
    for i, (name, a, b, c, d, probe, pin) in enumerate(stages):
        x = start + pitch * i
        p.title(x, 50, f"{name}   /   PC + IR")
        p.row(x, 150, a, b, pitch=110)
        p.row(x, 330, c, d, pitch=110)
        p.row(x + 80, 450, probe)
        p.row(x + 50, 580, pin)


def pipeline(p: Layout) -> None:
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
        5720,
        910,
        "04   MEMORY   /   RAM",
        [(797, 1054, 186), (482, 417, 485), (1088, 1096)],
        dx=230,
        dy=200,
    )
    p.block(5720, 1590, "Store enable", [(980, 1207, 1814)])
    p.row(6470, 980, 1053)
    p.block(7020, 910, "05   WRITE BACK", [(102, 25), (213, 59, 438), (587, 1091, 401), (708, 1077)])
    p.row(7440, 840, 1216)
    p.block(7020, 1610, "Pause and resume", [(1842, 1850, 1853), (1857, 1860, 1864), (249, 947, 127)])


def hazards(p: Layout) -> None:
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


def interrupts(p: Layout) -> None:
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
    p.block(
        5210, 3450, "Interrupted service IDs", [(1613, 1618), (1641, 1646), (1669, 1674)], dx=250, dy=260
    )
    p.block(
        6090, 3450, "Active service and nesting depth", [(1584, 1589), (1687, 1692, 1697)], dx=250, dy=260
    )


def floor_plan() -> Layout:
    p = Layout()
    dashboard(p)
    pipeline(p)
    hazards(p)
    interrupts(p)
    return p


def appearance(circuit: sdk.CircuitBuilder, sheet: "Sheet") -> None:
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
    sides: dict[sdk.Facing, list[tuple[int, int, int]]] = defaultdict(list)
    for key, c in sheet.parts.items():
        if c["kind"] == "Pin":
            label = c.get("label", "")
            side: sdk.Facing = "east" if c.get("output") else "west"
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
            ports.append(sdk.AppearancePort(circuit.component(sheet.ids[key]), side, offset))
    circuit.set_appearance(
        width=width,
        height=height,
        title=titles.get(sheet.name, sheet.name[1:]),
        ports=ports,
        pin_labels=True,
    )


def nets(sheet: sdk.CircuitNetlist) -> Iterator[list[Endpoint]]:
    for net in sheet["nets"]:
        group = [(e["component_id"], e["port_index"]) for e in net["endpoints"] if e["kind"] != "Tunnel"]
        if group:
            yield group


def check_ir_outputs(sheets: dict[str, "Sheet"]) -> None:
    parent = sheets[MAIN]
    (instance,) = [c for c in parent.parts.values() if c.get("circuit_name") == "◆IF/ID"]
    if "interface_ports" not in instance:
        raise ValueError("Missing IF/ID interface")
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
    if [(instance["id"], b[0])] not in parent.groups:
        raise ValueError("The second IR output must be isolated in the parent")


def clear_of_wires(bounds: list[list[int]], wires: list[sdk.WireSnapshot], dx: int = 0) -> bool:
    (x, y), (u, v) = bounds
    for wire in wires:
        (a, b), (c, d) = wire["from"], wire["to"]
        if (
            min(a, c) <= u + dx + 2
            and max(a, c) >= x + dx - 2
            and min(b, d) <= v + 2
            and max(b, d) >= y - 2
        ):
            return False
    return True


def move_component(patch: sdk.PatchBuilder, circuit: int, key: int, position: sdk.Point) -> None:
    # Text has no writable position property. Use the dedicated move operation.
    patch.move_component(position, owner=circuit, target=key)


def finish_titles(project: sdk.Project) -> None:
    # Reserve oversized titles during routing, then inset lettering off the body edges.
    patch = sdk.PatchBuilder()
    for sheet in indexed(project).values():
        for c in sheet["components"]:
            if c["kind"] == "Text":
                patch.set_property("font", {"size": 17}, owner=sheet["id"], target=c["id"])
    project.patch(patch)
    moves = sdk.PatchBuilder()
    for sheet in indexed(project).values():
        for c in sheet["components"]:
            if c["kind"] != "Text":
                continue
            x, y = c["position"]
            for dx in (0, 10, -10, 20, -20, 30, -30, 40, -40):
                if clear_of_wires(c["bounds"], sheet["wires"], dx):
                    if dx:
                        move_component(moves, sheet["id"], c["id"], (x + dx, y))
                    break
    if moves.ops:
        project.patch(moves)


def check_bounds(sheet: sdk.CircuitSnapshot) -> None:
    occupied = []
    for c in sheet["components"]:
        (x, y), (u, v) = c["bounds"]
        for a, b, d, e, other in occupied:
            if x <= d and y <= e and a <= u and b <= v:
                raise ValueError(f"{sheet['name']}: collision {other} with {c['kind']} at {c['position']}")
        if c["kind"] == "Text" and not clear_of_wires(c["bounds"], sheet["wires"]):
            raise ValueError(f"Wire touches title {c.get('text')}")
        occupied.append((x, y, u, v, (c["kind"], c["position"])))


def tie_position(c: sdk.ComponentSnapshot, port: int) -> tuple[list[int], str]:
    """Face a local constant into the nearest edge of its consumer."""
    x, y = c["ports"][port]["position"]
    (left, top), (right, bottom) = c["bounds"]
    _, facing, dx, dy = min(
        [
            (x - left, "east", -1, 0),
            (right - x, "west", 1, 0),
            (y - top, "south", 0, -1),
            (bottom - y, "north", 0, 1),
        ]
    )
    return [x + 40 * dx, y + 30 * dy], facing


class Sheet:
    def __init__(self, original: sdk.CircuitSnapshot, netlist: sdk.CircuitNetlist):
        self.id: int
        self.name = original["name"]
        self.parts = {c["id"]: c for c in original["components"] if c["kind"] not in ("Tunnel", "Text")}
        self.groups = list(nets(netlist))
        self.ids: dict[int, int] = {}
        self.moved: dict[int, sdk.SignalTarget] = {}
        self.names = {
            (e["component_id"], e["port_index"]): net["tunnels"][0]
            for net in netlist["nets"]
            if net["tunnels"]
            for e in net["endpoints"]
        }
        self.plan = floor_plan() if self.name == MAIN else Layout()
        self.ties: dict[int, Endpoint] = {}
        if self.name != MAIN:
            return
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

    def add(
        self, patch: sdk.PatchBuilder, key: int, sheets: dict[str, "Sheet"], source: sdk.PluginSourceInfo
    ) -> None:
        # Preserve the original seeded IDs by placing components without new aliases.
        c = self.parts[key]
        pos = self.plan.positions.get(key, [0, 0])
        if "plugin" in c:
            plugin = c["plugin"]
            patch.add_plugin(plugin["tool"], pos, source=source, properties=plugin["properties"])
            return
        props = {k: v for k, v in c.items() if k in c["patchable_properties"] and k != "position"}
        if key in self.plan.facing:
            props["facing"] = self.plan.facing[key]
        target = sheets[c["circuit_name"]].id if "circuit_name" in c else None
        patch.add_component(c["kind"], pos, properties=cast(sdk.DocumentProperties, props), child=target)

    def place(
        self,
        project: sdk.Project,
        sheets: dict[str, "Sheet"],
        source: sdk.PluginSourceInfo,
        instances: bool = False,
    ) -> None:
        keys = [
            k for k, c in self.parts.items() if k not in self.ties and ("circuit_name" in c) == instances
        ]
        patch = sdk.PatchBuilder(self.id)
        for k in keys:
            self.add(patch, k, sheets, source)
        if not instances:
            self.plan.add_titles(patch, self.id)
        if patch.ops:
            changes = project.patch(patch)["changes"]
            for k, change in zip(keys, changes):
                self.ids[k] = added_id(change)

    def populate_ties(
        self,
        project: sdk.Project,
        snapshot: sdk.CircuitSnapshot,
        sheets: dict[str, "Sheet"],
        source: sdk.PluginSourceInfo,
    ) -> None:
        parts = {c["id"]: c for c in snapshot["components"]}
        fanin = Counter(target for target, _ in self.ties.values())
        for k, (target, port) in self.ties.items():
            pos, facing = tie_position(parts[self.ids[target]], port)
            # Two ties on adjacent inputs need a small fan-out to clear their labels.
            if facing == "east" and fanin[target] >= 2:
                cy = parts[self.ids[target]]["position"][1]
                pos[1] += 20 if pos[1] > cy else -20
            self.plan.positions[k] = pos
            self.plan.facing[k] = facing
        if self.ties:
            patch = sdk.PatchBuilder(self.id)
            for k in self.ties:
                self.add(patch, k, sheets, source)
            for k, change in zip(self.ties, project.patch(patch)["changes"], strict=True):
                self.ids[k] = added_id(change)

    def route(self, project: sdk.Project, policy: sdk.AuthoringPolicy) -> None:
        with project.edit(policy=policy) as batch:
            circuit = batch.circuit(self.id)
            requests = [
                sdk.NetSpec(
                    [circuit.component(self.ids[k])[port] for k, port in group],
                    name=self.names.get(group[0]) if policy.routing.tunnel_policy == "auto" else None,
                    name_mode="automatic",
                    allow_reverse=True,
                )
                for group in self.groups
                if len(group) > 1
            ]
            print(f"Routing {self.name} ({len(requests)} nets)", flush=True)
            if self.name != MAIN:
                circuit.layout(
                    requests,
                    config=sdk.LayoutConfig(
                        column_gap=180,
                        row_gap=80,
                        connectivity="explicit",
                        text="header",
                        single_fanout="nearby_or_flow",
                    ),
                )
            circuit.route_nets(requests, order="optimized")


def indexed(project: sdk.Project) -> dict[str, sdk.CircuitSnapshot]:
    return {c["name"]: c for c in project.snapshot()["circuits"]}


def extracted(batch: sdk.EditBatch) -> list[sdk.ExtractedGroup]:
    if batch.result is None or "extracted" not in batch.result["changes"][0]:
        raise ValueError("Missing partition result")
    return batch.result["changes"][0]["extracted"]


def partition(project: sdk.Project, main: Sheet, policy: sdk.AuthoringPolicy) -> None:
    """Extract the CPU and instrumentation, then order ports by their readouts."""
    root = indexed(project)[MAIN]
    print("Extracting processor and counters", flush=True)
    # Core still includes Interrupt during the first cut. Budget that full child.
    fixed = sdk.AuthoringPolicy(
        sdk.RoutingPolicy(preset="zero_tunnel"),
        sdk.SubcircuitPolicy(max_components_per_sheet=1024, max_external_ports=64),
    )
    with project.edit(policy=fixed) as batch:
        board = batch.circuit(main.id)
        core, counters, irq = [], [], set()
        for part in root["components"]:
            x, y = part["position"]
            if y >= 780:
                core.append(board.component(part["id"]))
                if y >= 3320:
                    irq.add(part["id"])
            elif x >= 4550:
                counters.append(board.component(part["id"]))
        board.partition(
            [
                sdk.PartitionGroup("Core", core, appearance={"pin_labels": True}, position=(1800, 1250)),
                sdk.PartitionGroup("Counters", counters, appearance={"pin_labels": True}, position=(3450, 1250)),
            ],
            order="optimized",
            allow_reverse=True,
        )
    cpu, stats = extracted(batch)
    moved = {
        part["source_id"]: ([group["name"]], part)
        for group in (cpu, stats)
        for part in group["moved_components"]
    }
    irq_ids = {moved[i][1]["id"]: i for i in irq}
    print("Extracting interrupt controller", flush=True)
    with project.edit(policy=fixed) as batch:
        processor = batch.circuit(cpu["circuit_id"])
        block = [processor.component(i) for i in sorted(irq_ids)]
        processor.partition(
            [sdk.PartitionGroup("Interrupt", block, appearance={"pin_labels": True}, position=(4200, 3300))],
            order="optimized",
            allow_reverse=True,
        )
    (nested,) = extracted(batch)
    for part in nested["moved_components"]:
        moved[irq_ids[part["source_id"]]] = ([cpu["name"], nested["name"]], part)
    for key, i in main.ids.items():
        if i in moved:
            path, part = moved[i]
            main.moved[key] = {"agent_id": part["agent_id"], "path": path}
    arrange_dashboard(project, main, policy, cpu, stats)


def arrange_dashboard(
    project: sdk.Project,
    main: Sheet,
    policy: sdk.AuthoringPolicy,
    cpu: sdk.ExtractedGroup,
    stats: sdk.ExtractedGroup,
) -> None:
    """Face the two banks of shared ports toward one another."""
    root = indexed(project)[MAIN]
    parts = {c["id"]: c for c in root["components"]}
    signals = list(nets(project.netlist(main.id)["circuits"][0]))
    patch = sdk.PatchBuilder(main.id, policy=policy)
    dashboard = sdk.CircuitBuilder(patch, main.id)
    dashboard.layout(
        pinned=[dashboard.component(i) for i in parts],
        config=sdk.LayoutConfig(wire_action="clear", connectivity="physical"),
    )
    # Keep the dashboard's controls and readouts. Redistribute them around
    # the two boxes so each stage's PC and instruction have short local runs.
    plan = Layout()
    plan.title(100, 70, "LedData  /  32-bit display")
    plan.row(100, 220, 998, 867, 182, 313, 1074, 276, 341, 100, pitch=70)
    plan.row(340, 380, 139)
    plan.row(550, 400, 678)
    plan.block(230, 660, "RESET         GO", [(1043, 318)], dx=210)
    plan.block(230, 860, "IRQ          WAIT", [(63, 391), (439, 608), (39, 798)], dx=210, dy=130)
    plan.block(
        160,
        1460,
        "Clock  /  pause after N ticks",
        [(939, 292, 856), (734, 413, 1098), (833, 1020, 488)],
        dx=190,
    )
    stage_readouts(plan, 900, 400)
    plan.block(3020, 670, "Commit", [(40,), (185,), (1072,), (744,)], dy=80)
    plan.block(3020, 1100, "Interrupt status", [(1914,), (1916,), (1918,), (1920,), (1922,)], dy=80)
    plan.title(1100, 670, "01    /    Five-stage processor")
    plan.title(2860, 1830, "02    /    Performance counters")
    plan.title(850, 2240, "Cycles           Branch hits        Jumps            Bubbles         Load-use")
    plan.block(850, 2080, "", [(854, 344, 64, 245, 34)], dx=200)
    plan.block(850, 2380, "Cycle taps", [(190, 105, 480)], dx=200)
    plan.title(1930, 2240, "Interrupts    /    accepted, returned, draining")
    plan.block(1930, 2080, "", [(1925, 1927, 1929)], dx=260)
    positions = {main.ids[k]: p for k, p in plan.positions.items()}
    cpu_id, stats_id = cpu["instance_id"], stats["instance_id"]
    positions[cpu_id] = [780, 730]
    positions[stats_id] = [780, 1740]
    for i, c in parts.items():
        if c["kind"] == "Text":
            patch.remove_component(target=i)
        else:
            move_component(patch, main.id, i, positions[i])
    plan.add_titles(patch, main.id)
    shared = []
    sides: dict[sdk.Facing, list[tuple[int, int]]] = defaultdict(list)
    for net in signals:
        ports = dict(net)
        if cpu_id in ports and stats_id in ports:
            # Include shared reset, clock and drain lines, ordered by the
            # associated readout so they can leave the bus on either side.
            xs = [positions[i][0] for i in ports if i not in (cpu_id, stats_id)]
            shared.append((sum(xs) // len(xs) if xs else 1800, ports[cpu_id], ports[stats_id]))
        elif cpu_id in ports:
            x, y = min(positions[i] for i in ports if i != cpu_id)
            side = "west" if x < 780 else "east" if x > 2780 else "north"
            sides[side].append((x if side == "north" else y, ports[cpu_id]))
        elif stats_id in ports:
            x = min(positions[i][0] for i in ports if i != stats_id)
            sides["south"].append((x, ports[stats_id]))
    children = {g["instance_id"]: sdk.CircuitBuilder(patch, g["circuit_id"]) for g in (cpu, stats)}
    bindings: dict[int, list[sdk.AppearancePort]] = defaultdict(list)

    def bind(i: int, port: int, side: sdk.Facing, offset: int) -> None:
        pin = parts[i].get("interface_ports", [])[port]["pin"]
        bindings[i].append(sdk.AppearancePort(children[i].component(pin), side, offset))

    for j, (_, a, b) in enumerate(sorted(shared)):
        offset = 100 + j * 150
        bind(cpu_id, a, "south", offset)
        bind(stats_id, b, "north", offset)
    for side, pads in sides.items():
        for j, (coordinate, port) in enumerate(sorted(pads)):
            if side == "north":
                bind(cpu_id, port, side, coordinate - 780)
            elif side == "south":
                bind(stats_id, port, side, coordinate - 780)
            else:
                bind(cpu_id, port, side, 50 + 80 * j)
    for group, height in ((cpu, 820), (stats, 210)):
        children[group["instance_id"]].set_appearance(
            replace_artwork=True,
            width=2000,
            height=height,
            ports=bindings[group["instance_id"]],
            title=group["name"],
            pin_labels=True,
        )
    # Face the LedData splitter toward the row of hex digits in bit order.
    patch.update_component({"facing": "north"}, target=main.ids[139])
    dashboard.route_nets(
        [sdk.NetSpec([dashboard.component(k)[i] for k, i in group], allow_reverse=True)
         for group in signals if len(group) > 1],
        policy=sdk.RoutingPolicy(
            preset="low_crossing", avoid_labels="estimated", forbid_dangling=True
        ),
        order="optimized",
    )
    print("Routing dashboard", flush=True)
    project.patch(patch)
    main.plan.positions.update(plan.positions)
    finish_titles(project)
    if set(map(frozenset, nets(project.netlist(main.id)["circuits"][0]))) != set(map(frozenset, signals)):
        raise ValueError("Dashboard connections changed")


def construct(
    project: sdk.Project,
    sheets: dict[str, Sheet],
    source: sdk.PluginSourceInfo,
    policy: sdk.AuthoringPolicy,
) -> None:
    children = [s for s in sheets.values() if s.name != MAIN]
    main = sheets[MAIN]
    main.id = 1
    patch = sdk.PatchBuilder()
    for child in children:
        patch.add_circuit(child.name)
    changes = project.patch(patch)["changes"]
    for s, change in zip(children, changes, strict=True):
        s.id = added_id(change)
    for s in sheets.values():
        s.place(project, sheets, source)
    with project.edit() as batch:
        for s in children:
            appearance(batch.circuit(s.id), s)
    for s in sheets.values():
        s.place(project, sheets, source, instances=True)
    main.populate_ties(project, indexed(project)[MAIN], sheets, source)
    for s in children + [main]:
        s.route(project, policy)
    finish_titles(project)
    for name, circuit in indexed(project).items():
        sheet = sheets[name]
        parts = {c["id"]: c for c in circuit["components"]}
        sheet.plan.positions = {k: parts[i]["position"] for k, i in sheet.ids.items()}
        for key, original in sheet.parts.items():
            if "circuit_name" in original:
                child = sheets[original["circuit_name"]]
                placed = parts[sheet.ids[key]]
                if "interface_ports" not in original or "interface_ports" not in placed:
                    raise ValueError(f"Missing interface for {child.name}")
                before = [child.ids[p["pin"]] for p in original["interface_ports"]]
                after = [p["pin"] for p in placed["interface_ports"]]
                if before != after:
                    raise ValueError(f"Changed port order for {child.name}")


def connections(netlist: dict[str, sdk.CircuitNetlist]):
    # Numeric IDs can change on save. Include every port, even floating ones.
    return {
        name: {
            frozenset((e["agent_id"], e["port_index"]) for e in net["endpoints"]) for net in circuit["nets"]
        }
        for name, circuit in netlist.items()
    }


def inspect(
    project: sdk.Project, sheets: dict[str, Sheet], source: sdk.PluginSourceInfo, hierarchy: bool = False
):
    snapshot = project.snapshot()
    if snapshot["plugin_sources"] != [source]:
        raise ValueError(f"Unexpected dependencies: {snapshot['plugin_sources']}")
    netlist = {c["name"]: c for c in project.netlist()["circuits"]}
    extra = {"Core", "Counters", "Interrupt"} if hierarchy else set()
    if sheets.keys() | extra != netlist.keys():
        raise ValueError("Changed circuit definitions")
    for circuit in snapshot["circuits"]:
        name = circuit["name"]
        check_bounds(circuit)
        if any("plugin_error" in c for c in circuit["components"]):
            raise ValueError(f"Unexpected plugin error in {name}")
        if name != MAIN and not circuit["custom_appearance"]:
            raise ValueError(f"Missing symbol for {name}")
        if name in extra:
            continue
        sheet = sheets[name]
        if hierarchy and name == MAIN:
            by_pos = {tuple(c["position"]): c for c in circuit["components"]}
            for k, pos in sheet.plan.positions.items():
                if k not in sheet.moved:
                    sheet.ids[k] = by_pos[tuple(pos)]["id"]
            continue
        by_pos = {
            tuple(c["position"]): c for c in circuit["components"] if c["kind"] not in ("Text", "Tunnel")
        }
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
    result = project.check()
    if not result["ok"]:
        raise ValueError([d for d in result["diagnostics"] if d["severity"] == "error"])
    print(f"project_check: {result['summary']}")
    return snapshot, connections(netlist)


def parity(original: sdk.Simulation, rebuilt: sdk.Simulation, main: Sheet) -> None:
    observed = {"Pin", "Probe", "LED", "Register", "Counter", "Button", "Plugin component", "Clock"}
    keys = [k for k, c in main.parts.items() if c["kind"] in observed]
    # Keep the original 85-signal trace and also sample both data and
    # decimal point pins of every hex display, including unconnected pins.
    displays = [
        (k, port["index"])
        for k, c in main.parts.items()
        if c["kind"] == "Hex Digit Display"
        for port in c["ports"]
    ]
    if len(keys) != 85 or len(displays) != 16:
        raise ValueError("Unexpected dashboard signal inventory")
    status_indices = [keys.index(k) for k in (1916, 1918, 1925, 1927, 391, 608, 798)]
    # Terminal zero selects Q on counters and the first read bus on the register file.
    source: list[sdk.Watch] = [{"id": k, "port": 0} for k in keys]
    target: list[sdk.Watch] = [
        {**main.moved[k], "port": 0} if k in main.moved else {"id": main.ids[k], "port": 0}
        for k in keys
    ]
    for k, i in displays:
        source.append({"id": k, "port": i})
        target.append({"id": main.ids[k], "port": i})
    sessions = [(original, source), (rebuilt, target)]
    for sim, _ in sessions:
        state = sim.open()
        if state["fault"] or state["limited"] or state["pending_count"] or state["diagnostics"]:
            raise ValueError(f"Stable initialization failed: {str(state)[:500]}")
    transitions: list[tuple[int, tuple[int, ...]]] = []
    elapsed = 0

    def advance(ticks: int) -> None:
        nonlocal elapsed
        while ticks:
            count = min(ticks, 512)
            traces: list[list[sdk.TraceSample]] = []
            for sim, watch in sessions:
                state = sim.run(count, sample_every=1, watch=watch)
                if (
                    state["fault"]
                    or state["diagnostics"]
                    or state["ticks_advanced"] != count
                    or "trace" not in state
                    or len(state["trace"]) != count
                ):
                    raise ValueError(f"Stable simulation failed at tick {elapsed}")
                traces.append(state["trace"])
            for a, b in zip(traces[0], traces[1], strict=True):
                elapsed += 1
                if a["tick"] != elapsed or b["tick"] != elapsed:
                    raise ValueError("Out-of-order sample")
                if a["values"] != b["values"]:
                    raise ValueError(
                        f"Mismatch at tick {elapsed}: "
                        + str(
                            [
                                (k, x, y)
                                for k, x, y in zip(source, a["values"], b["values"], strict=True)
                                if x != y
                            ]
                        )
                    )
                # Service, nesting depth, accepts, returns and wait LEDs.
                status = tuple(int(a["values"][i], 2) for i in status_indices)
                if not transitions or transitions[-1][1] != status:
                    transitions.append((elapsed, status))
            ticks -= count

    def pulse(key: int) -> None:
        for level in (1, 0):
            original.set_input(id=key, value=level)
            rebuilt.set_input(id=main.ids[key], value=level)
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
    print(
        f"Stable: {elapsed} ticks x {len(keys)} signals + {len(displays)} display inputs, exact four-state match"
    )
    print(f"IRQ transitions: {transitions}")


def verify_behavior(
    original: sdk.Simulation, rebuilt: sdk.Simulation, sheets: dict[str, Sheet]
) -> None:
    for name in ("◇运算控制器自动生成", "◆ALU", "◆单周期硬布线控制器", "◇控制信号自动生成"):
        # The hardwired controller has an unlabeled pin. Use the verified
        # reconstruction map for every sheet, including reordered pins.
        sheet = sheets[name]
        pin_map = {str(sheet.ids[k]): k for k, c in sheet.parts.items() if c["kind"] == "Pin"}
        sampled = name == "◆ALU"
        result = rebuilt.equivalence(
            circuit_a=name,
            circuit_b=name,
            other_path=GOLDEN,
            match="explicit",
            pin_map=pin_map,
            strategy="sampled" if sampled else "binary",
            samples=65536 if sampled else None,
            seed=1 if sampled else None,
            four_state_corners=True,
        )
        if not result["equivalent"] or result["proof"] != ("sampled" if sampled else "exhaustive"):
            raise ValueError(result)
        print(f"{name}: {result['proof']}, {result['evaluated_vectors']} vectors")
    parity(original, rebuilt, sheets[MAIN])


def build(client: sdk.Client, output: Path, verify: bool, policy: sdk.AuthoringPolicy) -> None:
    output = output.resolve()
    if output.suffix != ".lrs" or output == GOLDEN or output.exists() and output.samefile(GOLDEN):
        raise ValueError("Choose a .lrs file distinct from the course project")
    expected_hash = hashlib.sha256(output.read_bytes()).hexdigest() if output.exists() else None
    with open_project(client, GOLDEN) as original:
        snapshot = original.snapshot()
        netlist = {c["name"]: c for c in original.netlist()["circuits"]}
        sheets = {c["name"]: Sheet(c, netlist[c["name"]]) for c in snapshot["circuits"]}
        check_ir_outputs(sheets)
        (dependency,) = snapshot["plugin_sources"]
        source: sdk.PluginSourceInfo = {
            **dependency,
            "path": Path(os.path.relpath(MODULE, output.parent)).as_posix(),
            "fallback": "",
        }
        with client.create(output, main=MAIN, id_seed=SEED, seed_direction_case="display") as project:
            hierarchy = policy.subcircuits.auto_subcircuits
            # Extraction needs directional cuts. Keep the source nets wired
            # across boundaries and apply the selected policy on the dashboard.
            flat = sdk.AuthoringPolicy(sdk.RoutingPolicy(preset="zero_tunnel")) if hierarchy else policy
            construct(project, sheets, source, flat)
            _, expected = inspect(project, sheets, source)
            if hierarchy:
                partition(project, sheets[MAIN], policy)
                _, expected = inspect(project, sheets, source, True)
            project.save(guard={"destination_sha256": expected_hash} if expected_hash else None, backup=False)
        with open_project(client, output) as project:
            saved, actual = inspect(project, sheets, source, hierarchy)
            if actual != expected:
                raise ValueError("Saved project failed to preserve connectivity")
            report = project.metrics()
            total = report["totals"]
            root = next(c for c in report["circuits"] if c["is_main"])
            if policy.routing.tunnel_policy == "never" and total["tunnels"]:
                raise ValueError("Unexpected tunnel in a wire-only build")
            print(f"{output}: {saved.get('source_sha256')}")
            print(
                f"Project: {total['components']} components, {total['circuits'] - 1} subcircuits, "
                f"{total['tunnels']} tunnels, {total['wires']} wires, "
                f"{total['total_wire_length']} units, {total['wire_crossings']} crossings"
            )
            print(
                f"Main: {root['components']} components, {root['wires']} wires, "
                f"{root['total_wire_length']} units, {root['wire_crossings']} crossings"
            )
            if verify:
                verify_behavior(original.simulation, project.simulation, sheets)


def select_policy(mode: str) -> sdk.AuthoringPolicy:
    """Define routing and hierarchy inside the builder for either launch method."""
    routing = (
        sdk.RoutingPolicy(tunnel_policy="auto")
        if mode == "balanced-tunnels"
        else sdk.RoutingPolicy(preset="zero_tunnel")
    )
    return sdk.AuthoringPolicy(routing, sdk.SubcircuitPolicy(auto_subcircuits=mode == "hierarchical"))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path)
    if not MANAGED:
        parser.add_argument("--wasm-cache", type=Path)
    parser.add_argument(
        "--mode", default="hierarchical", choices=["zero-tunnels", "balanced-tunnels", "hierarchical"]
    )
    parser.add_argument("--verify", action="store_true")
    args = parser.parse_args()
    with host(None if MANAGED else args.wasm_cache) as ctx:
        policy = select_policy(args.mode)
        print(f"Authoring policy: {policy.to_dict()}", flush=True)
        build(ctx.client, args.output or PROJECT, args.verify, policy)


if __name__ == "__main__":
    main()
