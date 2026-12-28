# Python SDK

[CLI guide](cli.md) · [Typed interface](https://github.com/Zebraine/slew/blob/main/crates/slew-cli/python/slew.pyi) · [Implementation](https://github.com/Zebraine/slew/blob/main/crates/slew-cli/python/slew.py)

Use Python 3.10 or newer. The SDK uses only the standard library. Each client makes synchronous calls to one headless host. Keep project contexts inside the client context so sessions close before the connection.

## Start with a working circuit

```sh
slew-cli python init demo
slew-cli run demo/circuit.py
```

Open `demo` as the editor workspace. The starter places two Pins and an inverter, routes both nets in one transaction, checks the circuit, drives both input values and saves `demo/inverter.lrs`. Look in `data.stdout` for `A=0, Y=1` and `A=1, Y=0`. The first save protects an existing destination. Choose a new output filename for another build or open the saved project to edit it.

`pyrightconfig.json` selects standard checking and `typings/slew.pyi`. Pyright, Basedpyright and Pylance can show component names, argument types, result keys and method documentation before the first run. Enable the Ruff extension or `ruff server` in your editor for linting and formatting. To check locally, run `pyright` and `ruff check circuit.py` inside `demo` with those tools installed. The managed host supplies the implementation at runtime.

For an existing workspace, create its configured stub directory first. Refresh just the interface after upgrading the host.

```sh
slew-cli python stubs --output demo/typings --force
```

Both `python stubs` and `python sdk` print raw source without `--output`. An existing output directory receives `slew.pyi` or `slew.py`. Any other path names the output file. Existing files require `--force`. Use `python init DIR --force` only when you want to replace **all three** workspace files, including your script.

## Choose a host

**Managed.** Run trusted scripts with `slew-cli run build.py --timeout 60 -- --verify`. The host provides a temporary SDK, passes arguments after `--` to the script and captures stdout and stderr. Both `managed()` and `connect()` authenticate to its loopback bridge. The returned context has `client` and an optional `root` path.

The host sets `SLEW_CLI_ADDR` and `SLEW_CLI_TOKEN` for the SDK and supplies `SLEW_CLI_ROOT` when you use `--root`. Keep the token private.

```python
from slew import managed

with managed() as ctx, ctx.client.open("demo/inverter.lrs") as project:
    print(project.check()["summary"])
```

**Standalone.** Export `slew.py` beside your script with `slew-cli python sdk --output .` and run `python3 build.py`. `Client` starts `slew-cli serve` and reaps it on exit. Use an absolute `binary` path if the CLI is outside PATH. The optional `wasm_cache` takes a private absolute directory on Linux.

```python
from slew import Client

with Client(binary="slew-cli", root="demo", memory_limit_mib=256) as client:
    with client.open("inverter.lrs") as project:
        print(project.metrics()["totals"])
```

In both modes, relative service paths start at `--root` or the host working directory. Use `Path(__file__).with_name("board.lrs")` for a sibling output. Python itself retains your account’s filesystem access.

## Measure before placing

`client.component_catalog()["kinds"]` lists names, aliases and writable properties. Each tool in `client.plugin_catalog(path)["tools"]` includes its unrotated manifest `bounds` and `size`. Use `component_geometry` on a client or project for the full rotated bounds, including ports. A project can also measure a circuit's current symbol by numeric ID, persistent ID or name after its edits have been applied.

```python
from slew import managed

with managed() as ctx, ctx.client.create("layout.lrs") as project:
    props = {"inputs": 5, "size": "Wide"}
    gate = ctx.client.component_geometry("AND Gate", properties=props, facing="south")
    dx, dy = gate["anchor_offset"]
    at = (65 + dx, 50 + dy)  # Put the top left at (65, 50).
    with project.edit() as batch:
        batch.circuit(1).add("AND Gate", at, props=props, facing="south")
    assert batch.result is not None
    placed = batch.result["changes"][0]
    assert placed["op"] == "add_component"
    print(gate["size"], placed["bounds"], placed["ports"])
```

Use the lowercase `facing_key` from geometry, snapshots, symbol descriptions and placement changes directly in a new request. For a display value such as `"South"`, call `slew.facing_key("South")`. Geometry in a change describes the placement at that operation. Later edits can move the component.

For a Wasm tool, use `client.component_geometry(wasm=path, tool="keyboard", properties={"capacity": "8"})` with string values. For a child, use `project.component_geometry(circuit="Buffer", facing="west")`. The result's `size` is maximum minus minimum. Add a port's `offset` to the anchor to locate it, then use its outward `side` to choose a guide. Its `role` describes how it connects to the local net.

`PortSnapshot` uses absolute `position` and includes `index`, `name`, `bits`, `role` and `side`. Both `add_component` and `add_plugin` return these ports and absolute `bounds` in each `PatchChange`, including previews with `dry_run=True`. For `set_appearance`, `ports` still echoes the requested Pin placements. Netlist endpoints keep `port_name` for display and provide `routing_port` and `side` for routing.

Use `visual_bounds` and `visual_size` from `component_geometry()` to reserve space for a label. Subtract the minimum visual corner from the desired top left to get the anchor. The box combines body and ports (`bounds`) with the estimated `label_bounds`, which is `None` without an external label. Snapshots and addition changes return all three boxes in absolute coordinates. Label estimates are independent of installed fonts.

## Author several sheets in one patch

Save this as `build.py` and run `slew-cli run build.py` from a directory with no `logic.lrs`. The child uses a custom symbol. The parent connects to it through Pin labels.

```python
from slew import (
    AppearancePort, AuthoringPolicy, LayoutConfig, NetSpec,
    PartitionGroup, RoutingPolicy, SubcircuitPolicy, managed,
)

policy = AuthoringPolicy(
    routing=RoutingPolicy(tunnel_policy="auto"),
    subcircuits=SubcircuitPolicy(max_components_per_sheet=32, max_external_ports=4),
)
with managed() as ctx, ctx.client.create("logic.lrs", main="Top", id_seed="logic") as project:
    with project.edit(policy=policy) as batch:
        child = batch.add_circuit("Buffer", alias="buf")
        a = child.add("Pin", (0, 0), label="A")
        first = child.add("NOT Gate", (200, 0))
        last = child.add("NOT Gate", (400, 0))
        b = child.add("Pin", (700, 80), label="B", output=True, facing="west")
        nets = [
            NetSpec([a["io"], first["in0"]], name="start", style="wire"),
            NetSpec([first["out"], last["in0"]]),
            NetSpec([last[0], b[0]]),
        ]
        child.layout(nets, pinned=[b], config=LayoutConfig(origin=(80, 80), column_gap=150))
        child.route_nets(nets, policy=RoutingPolicy(tunnel_policy="never"))
        child.set_appearance(
            width=100, height=60, title="Buffer", pin_labels=True,
            ports=[AppearancePort(a, "west", 30), AppearancePort(b, position=(100, 30))],
        )
        child.partition([PartitionGroup("Pair", [first, last])])

        top = batch.circuit(1)
        src = top.add("Pin", (40, 80), label="A")
        sub = top.add_subcircuit(child, (180, 50), label="U")
        dst = top.add("Pin", (440, 80), label="B", output=True, facing="west")
        lamp = top.add("LED", (440, 160))
        top.connect(src[0], sub["A"])
        top.connect_net([sub["B"], dst[0], lamp["in"]])

    assert batch.result is not None
    print(len(batch.result["changes"]), project.metrics()["totals"])
    report = project.check()
    if not report["ok"]:
        raise RuntimeError(report["diagnostics"])
    print(project.save()["source_sha256"])
```

- `batch.circuit(1)` selects the initial definition. Strings in this builder refer to earlier patch aliases such as `"buf"`. Each `CircuitBuilder` appends to the same ordered patch. Pass `dry_run=True` to `project.edit` to preview, or `expected_sha256` to check the disk baseline. Unsaved edits leave this hash unchanged. Snapshot `saved` means a baseline exists.
- `add` returns a `ComponentRef`. Explicit `label`, `bits`, `facing`, `output` and `value` override keys in `props`. Use `circuit.component(3)` for an existing local ID. Indexing returns a `PortRef` without a host call. Use zero-based indices or names from `project.snapshot()`. A Pin uses `io`, a gate uses `out` and `in0`, and subcircuits expose unique Pin labels.
- `add_plugin` accepts a source mapping with `plugin`, `version` and project-relative `path`, or a recorded plugin ID and `version=`. Inspect the module with `slew-cli inspect catalog --wasm FILE`. Keep the document fields `label`, `facing`, `font` and opaque RGBA `color` separate from string properties. Both `sheet.add_plugin` and `sheet.update_plugin` support these fields.
- Explicit aliases share a batch namespace and expire on exit. The host resolves references after preceding edits. Reuse the same `ComponentRef` only on its owning sheet and patch. For low-level operations, use `batch.patch` or submit a standalone `PatchBuilder` with `project.patch`.
- A clean exit sends one atomic `project_patch` and stores the reply in `batch.result`. A Python exception skips submission. A rejected operation rolls back the whole batch. Applied edits invalidate the current runtime. Saving remains explicit.

### Preview final geometry and align by port

On a fresh project, align a rotated input with a port of a child created in the same batch. Use the snapshot revision for both the preview and any later commit.

```python
from slew import align, align_port, place

base = project.snapshot(circuit=1, fields=["components", "wires"])
with project.edit(dry_run=True, expected_revision=base["revision"],
                  inspect=("diff", "check", "metrics", "netlist")) as preview:
    child = preview.add_circuit("Unit")
    child.add("Pin", (0, 0), label="A")
    child.add("Pin", (0, 0), label="Y", output=True)
    sheet = preview.circuit(1)
    unit = sheet.add_subcircuit(child, (200, 100), facing="south")
    gate = sheet.add("NOT Gate", place(
        x=align_port("in0", unit["Y"].x),
        y=align("bounds.top", unit.visual.bottom + 41, snap="ceil"),
    ), facing="south")

assert preview.result is not None
print(preview.final(gate), preview.result["check"]["summary"])
print(preview.result["diff"]["circuits"])
```

`place(x=..., y=...)` also works with `sheet.move`, plugin placement, raw wire endpoints, waypoint points and trunk vertices. Choose each axis independently. For a component `src`, use `src.x` or `src.y` for its anchor, `src["out"].y` for a routing port, and expressions such as `src.bounds.left - 40` or `src.visual.right + 20`. Both boxes offer `left`, `right`, `top`, `bottom`, `center_x` and `center_y`. Targets must already exist on this sheet when the operation executes.

`align` attaches the specified feature of the rotated part. `align_port` attaches its named or numbered port. Without either helper the coordinate places the anchor. Only explicit `snap="ceil"`, `"floor"` or `"nearest"` rounds the anchor to the 10-unit grid after subtracting the rotated offset. Use `batch.change(ref)["alignment"]` for the requested target, achieved position and rounding delta. Invalid grid values report the axis and nearest legal coordinates in `CliError.details`.

After the block exits, `batch.final(ref)` returns `status="present"` with the resulting position, facing, ports, bounds and visual bounds even after layout or a move. Extraction returns `"moved"` with the destination circuit and ID. Deletion returns `"removed"`. This lookup uses the normalized candidate that produced all requested inspections. The [diff schema](cli.md#preview-and-guard-an-edit) includes surviving wire IDs and changes to parent contacts.

To commit the reviewed operations, reuse the builder. A stale revision raises `CliError` with `expected_revision` and `actual_revision`. Read a fresh snapshot and review the changes before deciding whether to resubmit.

```python
committed = project.patch(preview.patch, expected_revision=base["revision"], inspect=("diff",))
print(committed["base_revision"], committed["revision"], committed["dirty"])
```

A dry run reports the prospective revision and dirty flag. The session keeps its original revision until a mutation commits. Saving clears `dirty` and can advance the revision. The optional `expected_sha256` checks the separate disk baseline. Omitting `circuit` and `fields` gives the full snapshot. Filtering preserves session metadata and sheet identities.

### Edit an existing definition

Use `batch.circuit_by_agent_id(id)` for a persistent definition, `sheet.by_agent_id(id)` for a component and `sheet.wire(id=...)` or `sheet.wire(agent_id=...)` for an existing wire. `sheet.endpoint(net_endpoint)` converts a netlist record to a `PortRef` with the exact `routing_port`. It uses the endpoint’s persistent component ID. Ordinary strings remain aliases. Labels are available only on operations that accept them.

```python
from slew import RoutingPolicy

with project.edit(policy=RoutingPolicy(intent="strict")) as batch:
    sheet = batch.circuit(1)
    gate = sheet.add("NOT Gate", (200, 40))
    sheet.move(gate, (200, 60))
    sheet.update(gate, {"label": "Enable", "facing": "west"})
    handle = sheet.add_polyline([(0, 200), (100, 240)], corner="vh")

created = batch.change(gate)
assert created["op"] == "add_component"
print(created["id"], [change["op"] for change in batch.changes_for(gate)])
print(batch.changes_for(handle))
```

`batch.change(ref)` looks up a creation in this patch. `batch.changes_for(ref)` lists operations that refer to that selector in order. A polyline handle covers its entire emitted range. The index uses the supplied selectors, so different selectors for the same physical item remain distinct. Inspect `change["op"]` to narrow `PatchChange`. Layout reports a moved count and extraction returns a list of moved components. `batch.result["changes"]` retains the original payload.

| Sheet method | Chainable `PatchBuilder` operation |
| --- | --- |
| `move(ref, at)`, `update(ref, props)` | `move_component`, `update_component` |
| `update_plugin(ref, props=...)` | `update_plugin` |
| `remove(ref)`, `remove_wire(wire)` | `remove_component`, `remove_wire` |
| `reset_appearance()`, `extract(name, refs, ...)` | `reset_appearance`, `extract_subcircuit` |
| `rename(name)`, `delete_definition()`, `set_main()` | `rename_circuit`, `remove_circuit`, `set_main_circuit` |

For example, `batch.patch.move_component((200, 60), circuit=1, id=3)` uses the same host rerouting as `sheet.move`. Apply related properties in one `update`. Extraction returns the new child editor and accepts `alias`, `instance_alias` and `position`. An immediately following appearance edit can set the child geometry before parent reconnection. Resetting appearance preserves existing parent wire coordinates. The host rejects deletion of a referenced definition.

For Wasm values, select a tool explicitly from `client.plugin_catalog(path)["tools"]` and call `tool_properties(tool, {"capacity": 8})` for a tool declaring that integer. The helper checks exact booleans, integer ranges and choice strings against the catalog and returns only the supplied properties as strings. Booleans cannot stand in for integers. Pass that result as `props` or use raw strings directly. The host validates the merged values. Look for `property`, `expected`, `received` and `tool` in validation errors.

### Edit ROM, PLA and circuit labels

Use document operations in an edit batch. This example creates a small ROM and PLA, then changes just one word and one output cell.

```python
with project.edit() as batch:
    sheet = batch.circuit(1)
    rom = sheet.add("ROM", (600, 300), props={"address_bits": 3, "bits": 4})
    sheet.write_rom(rom, address=0, mode="replace", words=[2, 2, 2])
    sheet.write_rom(rom, address=1, mode="overlay", words=[5])
    pla = sheet.add("PLA ROM", (600, 500))
    sheet.program_pla(pla, inputs=2, terms=1, outputs=1,
                      input_plane=[["inverted", "direct"]], output_plane=[[False]])
    sheet.edit_pla(pla, cells=[{"plane": "or", "row": 0, "column": 0, "value": True}])
    sheet.set_label(text="Decoder", up="north", font={"size": 14}, color=[20, 35, 50])
```

The first three words are now 2, 5, 2. `replace` clears all unspecified addresses. `overlay` preserves them. Pass `hex_path="image.hex"` instead of `words` to load explicit runs from a host-side `v2.0 raw` file at the supplied address. Word literals can be unsigned integers, hexadecimal strings starting with `0x` or binary strings. A failed write reports the zero-based `word_index`, width and capacity when applicable. `sim.memory_write` operates only on live RAM.

`program_pla` sends one `update_component` with dimensions and both complete term-major planes. For sparse edits, use zero-based term rows and input or output columns. Plane `"and"` accepts `"disconnected"`, `"direct"` and `"inverted"`. Plane `"or"` accepts booleans. Errors identify the cell, plane and shape. `set_label` changes only supplied fields, including individual font properties. All four helpers are also chainable on `PatchBuilder`, with an optional `circuit=` owner. See [document operations](cli.md#program-document-data) for host limits.

## Add a Pin to an existing symbol

`project.snapshot()` includes each definition's `label`, `interface_bounds`, `interface_size` and `appearance` before any instances exist. The circuit label is independent of the package title and the label on a parent instance. Each `AppearancePortSnapshot` pairs an anchor-relative `offset` with a drawing `position` and outward `side`. Use `position` alone to replay a binding on a box created by `set_appearance`.

Run this script on the `logic.lrs` built above. It reserves the two existing positions and adds an input at a free point on the west edge. The new Pin is ready for wiring.

```python
from slew import AppearancePort, managed

with managed() as ctx, ctx.client.open("logic.lrs") as project:
    circuit = next(c for c in project.snapshot()["circuits"] if c["name"] == "Buffer")
    symbol = circuit["appearance"]
    if "width" not in symbol or "height" not in symbol:
        raise ValueError("Expected a rectangular package")
    with project.edit() as batch:
        child = batch.circuit(circuit["id"])
        extra = child.add("Pin", (0, 240), label="Extra")
        ports = [
            AppearancePort(child.component(p["pin"]), position=p["position"])
            for p in symbol["ports"]
        ]
        child.set_appearance(
            width=symbol["width"], height=symbol["height"], title=symbol.get("title", ""),
            fill=symbol.get("fill"), stroke=symbol.get("stroke"),
            pin_labels=symbol.get("pin_labels"),
            ports=[*ports, AppearancePort(extra, "west", 50)],
        )
    project.save()
```

Read the snapshot before starting the edit. Rebuild references with `child.component` in the new batch. An empty title produces no text shape, so pass `""` when the title is absent. With no named Pins, the drawing cannot reveal the `pin_labels` setting. Default positions can fall between grid points. Hand-drawn symbols can have different origins and artwork that `set_appearance` would replace.

## Guide a wire

Inside a `project.edit()` block, use `waypoints` to steer a two-port wire or `trunk` to share a spine across 2–64 endpoints. Both work with `connect`, `connect_net`, `NetSpec`, `PatchBuilder.connect_ports` and `PatchBuilder.connect_net`.

```python
from slew import NetSpec, via_x, via_y

sheet = batch.circuit(1)
a = sheet.add("Pin", (0, 0), label="A")
b = sheet.add("Pin", (300, 80), label="B", output=True, facing="west")
c = sheet.add("Pin", (0, 200), label="C")
d = sheet.add("Pin", (300, 280), label="D", output=True, facing="west")
sheet.connect(a[0], b[0], waypoints=[via_x(80), via_y(40), (200, 60)])
sheet.route_nets([
    NetSpec([c[0], d[0]], waypoints=[(120, 240)], route_mode="direct", corner="vh"),
])
```

For a clock and three registers already placed on the sheet, run the clock along y = 40. The batch below mixes a vertical data trunk with an automatic connection.

```python
sheet.connect_net([clk["out"], r0["clk"], r1["clk"], r2["clk"]], trunk=via_y(40))
sheet.route_nets([
    NetSpec([data["io"], r0["d"], r1["d"]], trunk=via_x(100)),
    [r2["q"], result["io"]],
])
```

- For a relative corridor use `via_x(src.visual.right + 20, snap="ceil")` or `via_y(src.bounds.bottom + 40, snap="ceil")`. Use `place(x=src["out"].x + 40, y=dst["in0"].y)` for a waypoint or trunk point. Each expression resolves when that routing operation executes.
- Use the 10-unit grid within ±1,000,000 for all guides. With `trunk=via_x(100)` or `trunk=via_y(40)`, the spine spans the outermost tap junctions. For a fixed path, use `trunk=[(100, 40), (100, 160), (260, 160)]`. Supply 2–32 points with at least two distinct locations. The router keeps both ends and targets the nearest point on the spine for each tap.
- Use up to 32 waypoints on a two-port net. A point fixes a location. `via_x(80)` moves horizontally to x = 80, then vertically toward the next anchor. `via_y(40)` works symmetrically. Together they meet at (80, 40). Separate parallel corridors with a point or a perpendicular corridor.
- With `route_mode="guided"` (default), A* visits every resolved point in order and can detour around obstacles. `corner="auto"` leaves the initial direction open. `"hv"` or `"vh"` gives a small preference to a horizontal or vertical start on each leg.
- With `route_mode="direct"`, each leg runs straight or takes one elbow. `"hv"` and `"vh"` enforce that order. `"auto"` tries horizontal first and falls back to vertical first. A turn or waypoint cannot land on a foreign wire. A straight segment can cross its interior perpendicularly.
- Guided taps and corridor segments can detour around obstacles. Direct mode requires clear taps and a clear spine. Use only one guide per net and omit `style="tunnel"` and `tunnel_name`. Batch routing pins guides before automatic nets and returns outcomes in request order.
- A blocked guide raises `CliError` even if the policy allows tunnels. Check `error.details` for the zero-based `waypoint_index` (also used for polyline points) and `conflict_point` when available. Explicit waypoints or trunks can add a second path between connected ports. Exact existing segments are reused.

For raw geometry use `sheet.add_wire((0, 400), (80, 400))` or `sheet.add_polyline([(80, 400), (140, 440), (200, 440)], corner="hv")`. A polyline needs at least two points, skips repeated neighbors and accepts `"hv"` (default) or `"vh"`. Both helpers bypass the router’s obstacle and contact checks. The patch normalizes touching wires.

## Tune a circuit

`project.edit(policy=...)` supplies batch defaults. Pass a `RoutingPolicy` to one `route_nets` call or a full `AuthoringPolicy` to one `partition` call to replace those defaults locally. Layout takes a separate `LayoutConfig` on each call.

| `tunnel_policy` | Automatic routing choice |
| --- | --- |
| `never` (default) | Require wires. A blocked route fails the patch. |
| `global_only` | Use tunnels at the direct fanout threshold (default 8 distinct endpoints). |
| `congested` | Try wires first, allowing tunnels on blockage or when explicit limits are exceeded. |
| `auto` | Apply defaults of 1600 units, 14 crossings and 10 endpoints unless overridden. |

Choose `compact`, `balanced` (default), `low_crossing` or `zero_tunnel` as the preset. In legacy batches the last preset and `never` force wires even for an explicit tunnel request. `max_wire_span` accepts 100–100000, `max_crossings` 0–500, `max_fanout_direct` 2–64 and `congestion_passes` 1–16 (default 4). Use `NetSpec` for per-net `auto`, `wire` or `tunnel` style and a preferred tunnel name. These thresholds influence routing decisions. Later routes can change crossing counts.

With `intent="legacy"` (default), `connect`, `connect_net` and `extract` capture fallback when the patch builder is created. It is `"tunnel"` for `auto` or `congested` outside `zero_tunnel`, otherwise `"error"`. Legacy `route_nets` and `partition` read the bound policy at call time. A legacy explicit tunnel bypasses fallback but needs `fallback="tunnel"` to specify a name. Supplying `corner="auto"` alone in legacy mode creates a two-endpoint guide.

With `RoutingPolicy(intent="strict")`, the patch and all sheet editors share one policy snapshot. Per-call `intent` and `policy` override the defaults. Single connections use the policy for fallback. Strict extraction without a fallback override uses the batch policy for both sides. Set `fallback` explicitly for per-leg extraction.

- `sheet.connect(a, b, style="wire")` forbids tunnel options. A guide always requires wires. Combining either with explicit `fallback="tunnel"` fails.
- `sheet.connect(a, b, style="tunnel", name="Bus")` requests a named tunnel directly. Use either `name` or `tunnel_name`. Omit waypoints, trunk, route mode and forced corners. The `zero_tunnel` preset requires `tunnel_policy="never"` in strict mode. For batch `NetSpec`, choose a tunnel-enabled policy before requesting tunnel style.
- `style="auto"` allows fallback only by explicit choice or an enabling policy. With no other guide fields, `corner="auto"` and empty or omitted waypoints leave routing priority unchanged. Check `field_path` for a rejected combination.

Layout accepts lists of 2–64 endpoints or the same `NetSpec` objects as routing. The default origin is `(40, 40)`. Column and row gaps default to 100 and 60 and accept multiples of 10 from 20 to 1000. Pin fixed components, or disable nearby placement of single-use constants with `place_single_fanout_constants=False`. Use `LayoutConfig(wire_action="reject")` to refuse wired sheets. `"keep_coordinates"` allows relocation with fixed wire coordinates, which can disconnect ports. `"clear"` removes wires before placement. Keep logical nets for explicit rerouting. Do not combine `wire_action` with `clear_wires`, even false. Omitting `wire_action` preserves legacy behavior. The default keeps old coordinates, and `clear_wires=True` clears after planning. Set child appearances before routing parents because later symbol edits preserve parent wire coordinates.

Partition explicit disjoint groups after routing. To infer groups, omit `groups` and set `SubcircuitPolicy(auto_subcircuits=True)` or a sheet limit. Generated names start at `Block_1` unless you supply `name_prefix`. Automatic budgets default to 128 components and 32 external ports per child. Valid overrides are 16–2000 components and 2–128 ports.

## Inspect and simulate

`snapshot()` returns document geometry and definitions. Coordinates remain `[x, y]` pairs. Use `point_dict` and `bounds_dict` for named coordinates. `netlist()` reports logical endpoints, widths and tunnels. `metrics()` counts each definition once. `check()` reports electrical errors and warnings separately. These three inspections accept an optional numeric ID, persistent circuit ID or exact circuit name.

Use `project.check(detail="ports")` for `endpoints` with declared widths, positions, IDs, labels and routing names. Inspect `widths` and `bit_indices` separately. Legacy `bits` can mean conflicting widths or floating local bits. `aliases` groups driver triples, release capability, weak pulls and sinks per logical bit across splitters. `can_release=None` means unknown for an opaque plugin. A floating-mode parity output can release a bit. One unpulled output warns with `unpulled_tri_state`. Two can trigger `conditional_contention` without a false continuous-driver error. `opposing_pulls` and `implicit_input_default` are also advisory. No pulls are inserted. The longest-net list ranks by bounding-box span, then wire length, then ID.

Inspect `project.metrics()["circuits"][i]["layout"]` after applying a patch. For example, on a sheet intended to have no overlaps or loose ends, check the results before saving.

```python
layout = project.metrics(1)["circuits"][0]["layout"]
assert not layout["overlapping_components"], layout["overlapping_components"]
assert not layout["dangling_wire_ends"], layout["dangling_wire_ends"]
for crossing in layout["crossing_points"]:
    print(crossing["point"], crossing["wires"])
```

Review `wire_body_collisions` and `unconnected_ports` against the snapshot. Open ports can be intentional. To reroute a crossing, match its wire IDs to snapshot segments and choose a clear grid row beyond the obstacle. In one edit, remove the old segment with `batch.patch.remove_wire(circuit=1, id=wire_id)` and reconnect the ports using `waypoints=[via_y(row)]` or a shared `trunk=via_y(row)`. Measure again to confirm the crossing is gone. The [layout report](cli.md#inspect-layout) is independent of `check()["ok"]`.

Run this from the repository or package root after building `logic.lrs` above.

```python
from slew import managed

with managed() as ctx:
    with ctx.client.open("examples/cli/counter.lrs") as counter:
        sim = counter.simulation
        sim.open()
        ckpt = sim.checkpoint("start")["checkpoint_id"]
        run = sim.run(6, watch=[3], sample_every=2)
        print(run["ticks_advanced"], run.get("trace"))
        with sim.fork(ckpt) as branch:
            print(branch.simulation.run(2)["ticks"])
        sim.restore(ckpt)
        suite = sim.batch(
            [{"name": "six", "steps": [
                {"tick": {"count": 6}},
                {"assert": {"target": 3, "op": "eq", "value": 3}},
            ]}],
            checkpoint=ckpt,
        )
        assert suite["passed"], suite["cases"]

    with ctx.client.open("logic.lrs") as logic:
        print(logic.simulation.truth_table("Buffer")["rows"])
        comparison = logic.simulation.equivalence("Top", "Buffer")
        assert comparison["equivalent"], comparison.get("counterexample")
        print(comparison["proof"])
```

Use `sim.open()` for the main circuit or `sim.open(circuit)` to select a root by name or ID. Both use Stable simulation. If you call `sim.set_enabled(False)`, finish pending input changes with `sim.settle()` before ticking. To inspect one Stable batch at a time, call `result = sim.step()` and check `result["state"]["pending_count"]`.

Use `state(watch=["Y"])` for an ordered watch list. A watch selector can include an instance `path` and a numeric `port` or routing name such as `"cin"`. Exact names win, followed by a unique case-insensitive match. Full state reports `error` and compact state reports `failure`. Four-state signals expose `bits`, `binary` and `number`. An X or E bit makes `number` equal to `None`. To stop early, pass `until={"target": 3, "op": "eq", "value": 3}` to `run` and inspect `stop_reason`. A run can write a new waveform with `vcd={"output": "wave.vcd"}` and watched signals.

Checkpoints retain settled instance state in memory. A fork owns an independent project session. `test` and `batch` use isolated runtimes. Check `passed` for assertion failures. Truth tables and equivalence use `bitslice64` on acyclic, width-matched combinational definitions. Equivalence exhausts binary assignments through 16 free bits, then uses deterministic sampling for wider designs. Inspect `proof` before interpreting a match. `samples` caps random samples and additional deterministic vectors can increase the total. Explicit truth-table vectors bypass `limit` and have their own 4096-row cap. Probe-based equivalence exposes `output_probes` on both circuit records.

### Join nets, crossings and feedback

```python
sheet = project.netlist(1, include_wires=True, include_bits=True)["circuits"][0]
by_id = {net["net_id"]: net for net in sheet["nets"]}
metrics = project.metrics(1, labels="estimated", nets="all", sort="wire_length")["circuits"][0]
layout = metrics["layout"]
for crossing in layout["crossing_points"]:
    for leg in crossing["legs"]:
        net = by_id[leg["net_id"]]
        print(crossing["point"], leg["wire_id"], net["endpoints"])
for cycle in project.check(1, detail="all")["cycles"]:
    print(cycle["components"], cycle["path"])
```

Use one sheet and revision for these joins. `include_wires` returns normalized wire IDs and endpoints per physical net, including nets without ports. `include_bits` adds LSB-first `bit_ids` for width-consistent nets. Look up shared logical bits in the sheet's `aliases` to navigate splitter branches. `detail="cycles"` reports cyclic groups and one closed path of port, bit and net edges per group. `"all"` adds port evidence too. Inspect `boundaries` for child, plugin and state elements and `coverage_gaps` for excluded nodes. A possible structural cycle alone cannot establish oscillation.

The default ranking is `nets="top10", sort="span"`. With `nets="all"`, each net lists `crossing_indices` into the sheet's crossing points. `labels="estimated"` adds world-space `layout["labels"]["items"]` including internal PLA labels and separate width captions. Inspect `label_overlaps` for owner pairs and intersection boxes and `wire_label_collisions` for owner, net, wire and clipped segment. The [estimate metadata](cli.md#inspect-layout) identifies excluded decorations.

### Observe selected instances

For an open simulation with an instance named U, read the current subtree and page through its anomalous ports. Keep the state unchanged while paging.

```python
obs = {"issues": ["x", "e", "width_mismatch"], "scope": "subtree", "limit": 100}
while True:
    state = sim.state(path=["U"], observe=obs)
    for issue in state["issues"]:
        print(issue["path"], issue["net"], issue["driver"], issue["resolved"], issue["bit_indices"])
    offset = state["observation"]["next_offset"]
    if offset is None:
        break
    obs["offset"] = offset
```

Scope defaults to `"circuit"`. Width mismatches are separate from ordinary X values. Each issue also gives its component, port, tick, step and pending status. Watches retain their order and repeated values. Observation never advances simulation.

Use `sim.step(observe=obs, report=True)` for one pending batch or `sim.settle(observe=obs, report=True)` to finish pending work. Both accept `path`. Reset the page offset after changing state. Read `report` for Stable batches, evaluations and pending work. A `fault` gives a reason, instance path and component when available. Check `CliError.details` for a rejected call. In a clocked project, `sim.run(1, path=["U"], observe=obs, include_state=True, state_scope="selected")` returns the selected child in `state`. The default `state_scope="root"` retains root state. See [observation fields](cli.md#scope-observations-and-read-stable-progress).

### Filter truth rows and replay mismatches

For the Top and Buffer definitions above, specify the pairing directly.

```python
table = sim.truth_table("Buffer", rows="abnormal", issues=("x", "e"))
print(table["evaluated_vectors"], table["rows"])
proof = sim.equivalence("Top", "Buffer", match="explicit",
                        pin_map={"inputs": {"A": "A"}, "outputs": {"B": "B"}},
                        seed=9, max_counterexamples=4)
print(proof["pairings"], proof["seed"], proof["vector_counts"])
for example in proof["counterexamples"]:
    print(example["vector_index"], example["differences"])
    print(sim.truth_table("Top", vectors=[example["inputs"]])["rows"])
```

`rows="all"` is the default. Filtering on any matching output bit keeps the original coverage. For equivalence, `match="auto"` uses labels unless a direction contains blank labels, then uses ID order for that direction. Force `"labels"` for unique, nonblank exact labels or `"order"` for ID order. `"explicit"` requires a complete A-to-B mapping of equal-width pins by unique labels or decimal IDs. You may use a flat map when inputs and outputs have distinct keys.

Inspect `planned_vectors` and `vector_counts` for binary, corner and sample counts even on mismatch. `max_counterexamples` defaults to one and accepts 1–256. The first mismatch remains in `counterexample`. Each example's `differences` lists both output names and LSB-based differing bits. Compilation refusal includes the affected path and available component evidence in `CliError.details`. See [comparison results](cli.md#filter-rows-and-compare-interfaces).

### Require a deadline

```python
from slew import step

target = {"id": 3, "port": "in"}
stop = {"target": target, "op": "eq", "value": 3}
steps = [step.run(32, until=stop, require_match=True), step.assert_signal(target, "eq", 3)]
report = sim.test(steps, watch=[target], trace_window=16)
if not report["passed"]:
    print(report["failure"])
```

`step` builds ordinary mappings. Raw dictionaries still work. Use exactly one operation per step, including `step.tick()`, `step.step()` for pending batches, `step.settle()`, `step.set_input(...)`, `step.plugin_action(...)`, `step.memory_write(...)`, `step.assert_memory(...)` or `step.reset()`. A run step requires `ticks`. The default `until` is an early stop and an unmatched limit can pass. Require a match to fail that step explicitly. Initial settled values count. Live `sim.run` returns `deadline` for a predicate. Test `deadlines` contains executed predicate outcomes, observed operands, `matched_leaves` indices and elapsed ticks.

Use `sim.run(..., trace_window=16)` or `sim.test(..., trace_window=16)` with a watch list to retain recent samples in `trace`. Live `sample_every` keeps periodic samples there and the window in `recent_trace`. Each record includes absolute simulator `tick`, `relative_tick`, `batch`, `settled`, watch `values` and `step_index` (None for live or initial samples). Several unsettled records can share a tick. The window accepts zero to disable capture, up to 4096 samples and 65536 values. Failure traces default to 16 samples in tests.

A failed assertion includes the original step and available `resolved_target` evidence. Look for component, port and routing name, LSB-based `differing_bits` and `differing_mask`, or the first differing memory `address`. Runtime errors carry available context and recent samples in `CliError.details`. `sim.batch(cases, results="failures")` retains failed and errored cases with original indices. All counts, skipped cases in the summary and fail-fast scheduling are preserved.

## Render a PNG

`Project.render(output, ...)` captures the current native project, including committed edits before you save. Its `RenderResult` contains `path`, `sha256`, `bytes`, pixel `width` and `height`, `circuit_id`, `circuit_name`, `simulated` and `ticks`.

```python
from slew import managed

with managed() as ctx, ctx.client.open("examples/cli/counter.lrs") as project:
    project.render("schematic.png", show_grid=False)
    project.simulation.open()
    project.simulation.run(6)
    frame = project.render("live.png", width=800, theme="dark", scheme="nord")
    print(frame["ticks"], frame["sha256"])
```

- With no simulation open, select a `circuit` by name or ID, or omit it for the main circuit. Use `appearance=True` for its symbol and port markers.
- An open simulation supplies live signals and Wasm graphics without advancing time. For a child instance, pass `instance_path=["U1", "U2"]` using labels, numeric IDs or persistent component IDs. A supplied circuit must match that instance. Set `include_simulation=False` to capture a static definition, or `True` to require a live session.
- `width` and `height` are pixel dimensions. Automatic framing includes `padding=40.0` world units. Set `zoom=1.5` for 150% or crop with `viewport=(x, y, width, height)` in zoomed logical points. A crop defaults to 1× zoom and ignores padding. Explicit pixel dimensions override the crop size. `scale` ranges from 0.25 to 8.0.
- Choose `theme="light"` or `"dark"`, any of the six color schemes, and `language="en"` or `"zh-CN"`. Set `force=True` to replace an existing PNG. [CLI rendering](cli.md#render-a-png) describes image limits.

## Handle failures

Successful methods return the typed `data` payload. A protocol failure raises `CliError`. Catch it outside `project.edit` so Python exceptions also cancel submission.

```python
from slew import CliError, managed

try:
    with managed() as ctx, ctx.client.open("logic.lrs") as project:
        with project.edit(dry_run=True) as batch:
            batch.circuit(1).add("Pin", (0, 0), bits=0)
except CliError as error:
    print(error.code, error.message, error.details.get("op_index"))
```

Use `batch.operation_for(error)` for a locally indexed operation and `error.route_details()` for routing evidence. Either can return `None`. `attribution="exact"` identifies a direct failure. `"prefix_candidate"` is an inferred index for the original aggregate error after normalization. Depending on phase, inspect `field_path`, `net_index` in request order, `endpoint_index`, `ports`, `blocked_nets`, `leg`, `reason`, sampled `blockers` and search window and pop counts in `search`. A leg destination alone gives no evidence of a collision. Neither helper changes the patch or retries it.

Use `client.call(tool, **arguments)` or `project.call(tool, **arguments)` for raw protocol access. The latter supplies the session ID. See [replies and failures](cli.md#replies-and-failures) and the [stub](https://github.com/Zebraine/slew/blob/main/crates/slew-cli/python/slew.pyi) for exact return fields.
