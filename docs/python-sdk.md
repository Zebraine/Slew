# Python SDK

[CLI guide](cli.md) · [Typed interface](https://github.com/Zebraine/slew/blob/main/crates/slew-cli/python/slew.pyi) · [Implementation](https://github.com/Zebraine/slew/blob/main/crates/slew-cli/python/slew.py)

Use Python 3.10 or newer. The SDK uses only the standard library. Each client makes synchronous calls to one headless host. Keep project contexts inside the client context so sessions close before the connection.

Use the matching Protocol 2 binary and SDK. The client asserts `serve --protocol 2` when spawning a process, sends integer `"protocol":2` on every service request and validates the reply envelope before reading data. Managed connections authenticate first and check the same version on the authentication reply. Mismatches raise `CliError` without retrying. External `slew-cli sim test` documents also require `"protocol":2` at the top level. The SDK supplies the marker for service calls.

The [example builders](../examples/scripts/) use the same SDK in standalone and managed mode. Run `slew-cli run examples/scripts/build_all.py -- --verify` from a writable checkout or extracted archive to rebuild the [shared libraries and boards](../examples/README.md).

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
slew-cli python api-index
```

`python api-index`, `python stubs` and `python sdk` print plain text without `--output` (an existing output directory receives `slew-api-index.md`, `slew.pyi` or `slew.py`). Use `python api-index` first for a compact overview of core classes, helpers and `slew.pyi` line numbers instead of reading the full stub; `slew.pyi` itself places core entry classes ahead of the Protocol 2 `TypedDict` schemas. Any other `--output` path names the output file, and existing files require `--force`. Use `python init DIR --force` only when you want to replace **all three** workspace files, including your script.

### Run the standalone recipes

Put `slew-cli` on PATH and run `slew-cli python sdk --output .` in an empty directory. Leave the [lock file](#guard-a-publication) beside the export. Save each block under the filename on its first line and run it with Python 3.10+ (for example, `python3 storage.py`). Try [a Frame annotation](#add-a-frame), [storage controls](#test-register-and-ram-controls), [instruction fields](#split-and-recombine-an-instruction), [a 32-bit data path](#build-a-32-bit-data-path), [clock phase](#restart-after-halt) or the [complete RAM store](#trace-a-store-from-synthesis-to-readback). Each builds its own project in memory.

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

**Reopening a saved project.** Numeric circuit and component IDs are session-local. After `client.create(...)`, `project.save()` and a later `client.open(...)`, the same number can identify a different object. Use a persistent `agent_id`, an exact circuit name or a fresh snapshot. For a PC interface Pin sharing its label with a Tunnel, watch `{"label": "PC", "kind": "Pin"}` to disambiguate it.

## Reuse a circuit library

Use `Client(library_config="preferences.json")` in a standalone script or `slew-cli --library-config preferences.json run build.py` for managed access to the [user store](cli.md#host-options). Direct file imports work without a store. To try this example, save it as `build.py` in an empty directory and run `slew-cli run build.py`.

```python
from slew import managed

with managed() as ctx:
    client = ctx.client
    with client.create("cells.lrs", main="Block") as source:
        with source.edit() as edit:
            helper = edit.add_circuit("Helper")
            helper.set_visibility("private")
            edit.circuit(1).add_subcircuit(helper, (100, 100))
        source.save()
    with client.create("board.lrs", main="Main") as board:
        imported = board.add_library("cells.lrs", circuits=["Block"])
        block = next(c for c in imported["circuits"] if not c["transitive"])
        with board.edit() as edit:
            edit.circuit(1).add_subcircuit(block["id"], (200, 100))
        board.export_bundle("board.lrsb", include_library_sources=True)
        board.save()
    print(client.bundle_inspect("board.lrsb")["circuits"])
    copy = client.import_bundle("board.lrsb", "copy")
    with client.open(copy["project_path"]) as project:
        print(project.check_library_updates()["libraries"])
```

`LibraryAddResult.import_ids` is a `dict[str, dict[str, int]]`. Use the source ID and upstream identity to select a local definition even when names collide.

```python
source_info = imported["library"]
assert source_info is not None
local = imported["import_ids"][source_info["id"]][block["source_circuit_agent_id"]]
assert local == block["id"]
```

Only reachable helpers bring in Wasm modules. Add the library before or after placing a device with the same verified source. Relative module hints remain portable during updates and `project.convert(output)`. A module at `../../plugins/input/input.wasm` relative to `examples/library/` becomes `../plugins/input/input.wasm` on a board in `examples/` with an empty fallback.

Run `slew-cli python api-index` to find these methods in `slew.pyi`. The [Protocol 2 examples](cli.md#reuse-and-update-libraries) show the underlying requests.

| Task | SDK methods |
| --- | --- |
| Browse | `Client.library_catalog()` searches host libraries. `Project.library_catalog()` searches the project directory first. Both accept `kind="circuit"` or `kind="plugin"`. |
| Choose exports | `CircuitBuilder.set_visibility("private")` hides a helper from consumers. `PatchBuilder.set_circuit_visibility("public", owner=2)` publishes a local definition by ID. |
| Add | `Project.add_library(path, circuits=["Block"])` selects circuits by public name or upstream agent ID. An empty selection imports every public circuit. A Wasm path registers the module directly. |
| Review | `Project.check_library_updates()` returns the revision and dependency status. Check the preview for changes to pins and parent contacts before calling `Project.update_library(library_id)`. |
| Edit independently | `Project.detach_library(circuit)` takes a snapshot’s ID, persistent ID or exact name, such as `cells::Block`. Helpers used only by that circuit become local too. |
| Transfer | `Project.export_bundle(output)` includes unsaved edits. `Client.bundle_inspect(path)` validates without writing. `Client.import_bundle(path, destination_dir)` returns the published `project_path` and per-file results. |

Add, update and detach support `dry_run=True` and a revision guard. For example, after reviewing `check = project.check_library_updates("cells")`, call `project.update_library("cells", guard={"revision": check["revision"]})`. For a breaking update, review `CliError.details["preview"]` before passing `allow_breaking=True`. Save explicitly after editing.

Use `project.snapshot(fields=["libraries", "dependencies"])` to read source locks, origins and Wasm status. Bundle import defaults to `mode="local"`. For a shared installation use `mode="global"` with a configured store or `store_dir="shared"`. Keep the store searchable when reopening. Both export and import accept `force=True` to replace [conflicting files](cli.md#install-libraries-and-transfer-projects).

## Measure before placing

`client.component_catalog()["kinds"]` lists names, aliases and writable properties. Use `client.catalog(kind="RAM", compact=True)` or `project.catalog(...)` for one built-in. Names and aliases ignore ASCII case. Compact schemas include functional defaults and omit `label`, `font` and `color`. Compare the default ports with the [separate RAM interface](cli.md#measure-a-component-before-placement) before wiring it.

```python
ram = project.catalog(kind="RAM", compact=True)["kinds"][0]
print(ram["behavior"], ram["properties"]["interface"])
for case in ram["conditional_ports"]:
    if case["when"]["interface"] == "separate":
        print(case["when"], case["ports"])
ports = project.geometry("RAM", properties={
    "interface": "separate", "simple": False, "select_high": True,
})["ports"]
assert any(port["name"] == "str" for port in ports)
```

Call `client.component_catalog(wasm="plugins/lumen-io/lumen-io.wasm")` or `project.catalog(wasm=path)` to read a module's `tools`. When declared, each tool provides `summary`, `reset_behavior`, `address_unit` and `registers`. Read `access`, `side_effects` and `example` alongside each register offset. Look up an action by `id` in `actions` and check its optional `description`, `validator` and `example`. Modules without the catalog metadata extension supply only manifest fields.

Each tool in `client.plugin_catalog(path)["tools"]` includes its unrotated manifest `bounds` and `size`. Use `component_geometry` on a client or project for the full rotated bounds, including ports. A project can also measure a circuit's current symbol by numeric ID, persistent ID or name after its edits have been applied.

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

Use `facing` directly from geometry, snapshots, symbol descriptions and placement changes. The `Facing` type covers `"east"`, `"south"`, `"west"` and `"north"`. This spelling also applies to label directions, circuit label `up`, port sides, layout and catalog enums. Buttons also accept `"center"` for the label. Leave labels and plugin property values unchanged. Geometry in a change describes the placement at that operation. Later edits can move the component.

For a Wasm tool, use `client.component_geometry(wasm=path, tool="keyboard", properties={"capacity": "8"})` with string values. For a child, use `project.component_geometry(circuit="Buffer", facing="west")`. The result's `size` is maximum minus minimum. Add a port's `offset` to the anchor to locate it, then use its outward `side` to choose a guide. Its `role` describes how it connects to the local net.

`PortSnapshot` uses absolute `position` and includes `index`, `name`, `bits`, `role` and `side`. Both `add_component` and `add_plugin` return these ports and absolute `bounds` in each `PatchChange`, including previews with `dry_run=True`. For `set_appearance`, `ports` echoes the requested placements when supplied. Read `slots` for the complete result. Netlist endpoints keep `port_name` for display and provide `routing_port` and `side` for routing.

Use `visual_bounds` and `visual_size` from `component_geometry()` to reserve space for a label. Subtract the minimum visual corner from the desired top left to get the anchor. The default `labels="estimated"` combines body and ports (`bounds`) with the external `label_bounds`, which is `None` without an external label. These estimates use `label_source="core_estimate"` and are independent of installed fonts. Snapshots and addition changes keep these estimates in absolute coordinates.

`Client.geometry()` and `Project.geometry()` are short names for their `component_geometry()` methods. Use `labels="measured"` to enclose all rendered label ink, including internal labels, captions and Text annotations. Add the anchor to each corner to compare with placed world bounds. The body and port offsets stay fixed.

```python
note = project.geometry("Text", properties={"text": "Status\nBus A"}, labels="measured")
assert note["label_source"] == "renderer_measured"
print(note["label_bounds"], note["visual_bounds"])
```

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
            NetSpec([a["io"], first["in0"]], style="wire"),
            NetSpec([first["out"], last["in0"]]),
            NetSpec([last[0], b[0]]),
        ]
        child.layout(nets, pinned=[b], config=LayoutConfig(origin=(80, 80), column_gap=150))
        child.route_nets(nets, policy=RoutingPolicy(tunnel_policy="never"))
        child.set_appearance(
            width=100, height=60, title="Buffer", pin_labels=True,
            ports=[AppearancePort(a, "west", 30), AppearancePort(b, position=(100, 30))],
        )
        child.partition([PartitionGroup("Pair", [first, last], appearance={})])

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

- `batch.circuit(1)` selects the initial definition. Strings in this builder refer to earlier patch aliases such as `"buf"`. Each `CircuitBuilder` appends to the same ordered patch. Pass `dry_run=True` to `project.edit` to preview. Session metadata includes `revision`, `dirty` and `has_baseline`. Only a project with a baseline has `source_sha256`. Unsaved edits leave this hash unchanged.
- `add` returns a `ComponentRef`. Explicit `label`, `bits`, `facing`, `output` and `value` override keys in `props`. Use `circuit.component(3)` for an existing local ID. Indexing returns a `PortRef` without a host call. Use zero-based indices or names from `project.snapshot()`. A Pin uses `io`, a gate uses `out` and `in0`, and subcircuits expose unique Pin labels.
- `add_plugin` accepts a source mapping with `plugin`, `version` and project-relative `path`, or a recorded plugin ID and `version=`. Inspect the module with `slew-cli inspect catalog --wasm FILE`. Keep the document fields `label`, `facing`, `font` and opaque RGBA `color` separate from string properties. Both `sheet.add_plugin` and `sheet.update_plugin` support these fields.
- Explicit aliases share a batch namespace and expire on exit. The host resolves references after preceding edits. Reuse the same `ComponentRef` only on its owning sheet and patch. For low-level operations, use `batch.patch` or submit a standalone `PatchBuilder` with `project.patch`.
- A clean exit sends one atomic `project_patch` and stores the reply in `batch.result`. A Python exception skips submission. A rejected operation rolls back the whole batch. Applied edits invalidate the current runtime. Saving remains explicit.

### Build and run a board with breakpoints

The constant drives eight hex digits. Its low byte lights the LED bar and a reduction gate tests whether any bit is set. A two-tick pulse releases the active-low breakpoint. Run this script once in a new directory using the [standalone SDK](#start-with-a-working-circuit).

```python
# instruments.py
from slew import Client

with Client() as client, client.create("instruments.lrs") as project:
    with project.edit() as batch:
        sheet = batch.circuit(1)
        data = sheet.add("Constant", (40, 180), bits=32, value=0x12345678)
        display = sheet.add("Hex Display", (120, 100),
                            properties={"digits": 8, "show_dp": False})
        low = sheet.add_bit_slice((220, 180), input_bits=32, bits=8, lsb=0)
        bar = sheet.add_led_bar((340, 180), bits=8, bit_order="msb_first")
        any_bit = sheet.add_reduction_gate((380, 260), bits=8, op="or")
        lamp = sheet.add("LED", (480, 260))
        reset = sheet.add_reset_pulse((40, 340), ticks=2, label="Boot")
        stop = sheet.add_breakpoint((220, 340), active_high=False,
                                    label="Ready", message="Reset released")
        sheet.add_callout((340, 360), dx=-80, dy=-20, elbow="hv", label="Stop here")
        sheet.connect_net([data[0], display["value"], low["in"]])
        sheet.connect_net([low["out"], bar["in"], any_bit["in"]])
        sheet.connect(any_bit["out"], lamp["in"])
        sheet.connect(reset["out"], stop["trigger"])
    project.save()
    sim = project.simulation
    sim.open()
    result = sim.run(10)
    assert result["stop_reason"] == "breakpoint" and result["fault"] is None
    assert result["ticks_advanced"] == 2
    assert result["breakpoint_hits"][0]["message"] == "Reset released"
    assert sim.tick()["breakpoint_hits"] == []
    sim.trigger_reset_pulse("Boot")
    assert sim.run(10)["breakpoint_hits"][0]["hit_count"] == 2
```

Both builders support `add_bit_slice`, `add_reduction_gate`, `add_reset_pulse`, `add_led_bar`, `add_hex_display`, `add_breakpoint` and `add_callout`. Each takes a position followed by keyword options and an optional alias. `PatchBuilder` accepts `owner=` and returns itself. `CircuitBuilder` returns a `ComponentRef`. For generic `add`, pass either `properties=` or `props=`. The matching TypedDicts are `BitSliceProperties`, `ReductionGateProperties`, `ResetPulseProperties`, `LedBarProperties`, `HexDisplayProperties`, `BreakpointProperties` and `CalloutProperties`. See [property ranges and port names](cli.md#inspect-native-v4-devices).

Use `sheet.add_breakpoint((400, 200), mode="assert_equal", bits=8)` for an eight-bit comparison. Connect `actual` and `expected`, and optionally `enable`. A low enable suppresses comparison. The simulator compares all four states. Both modes report a list of `BreakpointHit` records including `instance_path`, `component`, `label`, `message`, `mode`, `actual`, `expected` and `hit_count`. Each word has `bits`, `binary` and nullable `number`.

A live run returns `stop_reason == "breakpoint"` on a new hit, including at the initial settled boundary. A held condition stays visible in `sim.state()["active_breakpoints"]`. Control replies such as `sim.tick()` and `sim.step()` return `stop_reason` equal to `"breakpoint"` or `None` and a possibly empty `breakpoint_hits` list. Use `sim.run(10, stop_on_breakpoint=False)` to ignore hits. For a nested pulse, call `sim.trigger_reset_pulse({"path": ["Unit"], "label": "Boot"})` and inspect `sim.state(path=["Unit"])["reset_pulse_remaining"]` by string component ID. Tests and batches ignore stops and accept `step.trigger_reset_pulse("Unit/Boot")`.

### Add a Frame

Use `PatchBuilder.add_frame(position, ...)` to place a labeled rectangle behind a circuit. The position is its top-left `(x, y)` on the 10-unit grid. The helper accepts the same `alias` and `owner` selectors as `add_text` and returns the builder for chaining.

```python
# frames.py
from slew import Client, PatchBuilder

with Client() as client, client.create("frames.lrs") as project:
    patch = PatchBuilder().add_frame(
        (40, 60), width=320, height=180, label="Decode", alias="decode",
        color="#1758CB80", fill_alpha=41, font={"size": 14, "bold": True},
    )
    patch.set_property("width", 360, target="decode")
    project.patch(patch)
    frame = project.snapshot()["circuits"][0]["components"][0]
    assert frame["bounds"] == [[40, 60], [400, 240]]
    assert frame["color"] == [23, 88, 203, 128] and frame["fill_alpha"] == 41
    project.save()
```

`width` and `height` default to 200 and 140. Each accepts integers from 20 to 10,000. Both corners must stay within ±1,000,000 on each axis. A nonempty `label` adds a badge. Supply any of `family`, `size` (1–255), `bold` and `italic` in `font`. The default is Dialog 12 regular.

For `color`, pass RGB or RGBA bytes, `#RRGGBB` or `#RRGGBBAA`. The default is `#1758CB`. The `fill_alpha` byte multiplies color opacity for the interior only. It defaults to 41, with 0 for an outline and 255 for full color opacity. The same properties work with `sheet.add("Frame", (40, 60), props=...)` and `patch.update_component(...)`. A Frame has no ports and requires at least [native v3](formats.md#native-projects) on save.

`CircuitBuilder.add_frame(position, ...)` returns a `ComponentRef` for an explicit Frame. Both builders also offer `frame_around(project, components, *, wires=(), padding=20, label=None, color=None, fill_alpha=None, font=None, alias=None, labels="measured", guard=None) -> ComponentRef`. The patch form accepts `owner=`. Choose component and optional wire refs from one sheet in this patch. The helper previews the prefix, includes body bounds, static labels and surviving wire segments, allows room for the title pill above the top edge and rounds the enclosure outward on the 10-unit grid. Use `labels="estimated"` for host-independent construction. Call it after placement and routing since later moves leave the Frame fixed.

```python
with project.edit() as batch:
    sheet = batch.circuit(1)
    left = sheet.add("Pin", (40, 200), label="Input")
    right = sheet.add("Pin", (300, 200), label="Copy", output=True, facing="west")
    sheet.connect(left[0], right[0])
    frame = sheet.frame_around(project, [left, right], padding=30, label="Data")
print(batch.final(frame))
```

### Split and recombine an instruction

In the [standalone script](#run-the-standalone-recipes) `fields.py`, `mapping[i]` assigns bit *i* of `combined` to a branch, starting at the least significant bit. Each branch packs its bits in increasing order. Both Splitters number branches top to bottom, even when the second faces west. Connect branches with matching names.

| Port | Field | Word bits | Width | East offset | West offset |
| --- | --- | --- | ---: | --- | --- |
| `split0` | K | 7–0 | 8 | (20, −50) | (−20, 10) |
| `split1` | B | 9–8 | 2 | (20, −40) | (−20, 20) |
| `split2` | A | 11–10 | 2 | (20, −30) | (−20, 30) |
| `split3` | D | 13–12 | 2 | (20, −20) | (−20, 40) |
| `split4` | OP | 17–14 | 4 | (20, −10) | (−20, 50) |

The placement anchor is `combined` (port index 0). Add the table's port offsets to the anchors to get world positions. Here both `split0` ports land on y = 110. The geometry result's `anchor_offset` instead takes you from the top-left bound to the anchor.

```python
# fields.py
import slew

mapping = [0] * 8 + [1] * 2 + [2] * 2 + [3] * 2 + [4] * 4
props: slew.DocumentProperties = {"input_bits": 18, "fanout": 5, "mapping": mapping}
with slew.Client() as client, client.create("fields.lrs") as p:
    with p.edit() as batch:
        s = batch.circuit(1)
        word = s.add("Pin", (60, 160), label="Word", bits=18)
        split = s.add("Splitter", (200, 160), facing="east", props=props)
        join = s.add("Splitter", (400, 100), facing="west", props=props)
        copy = s.add("Pin", (540, 100), label="Copy", bits=18, output=True, facing="west")
        s.connect(word["io"], split["combined"])
        for i in range(5):
            s.connect(split[f"split{i}"], join[f"split{i}"])
        s.connect(join["combined"], copy["io"])

    placed = batch.final(split)
    assert "id" in placed and "ports" in placed
    assert [port["bits"] for port in placed["ports"]] == [18, 8, 2, 2, 2, 4]
    fields: list[slew.Watch] = [{"id": placed["id"], "port": f"split{i}"} for i in range(5)]
    sim = p.simulation
    sim.open()
    sim.set_input(0x29B5D, label="Word")
    state = sim.state(watch=[*fields, "Copy"])
    assert "watch" in state
    expected = [0x5D, 3, 2, 1, 0xA, 0x29B5D]  # K, B, A, D, OP, Copy
    assert [v["number"] for v in state["watch"]] == expected
```

Both builders expose `split_bus(position, *, width, slices, facing="east", appearance=None, bit_order="ascending", alias=None) -> BusHandle` and `pack_bus(...)` with west as its default. Accept a `BusSlice(lsb, width, name=None)`, an `(lsb, width)` pair or a `BusGroup` for each field. `gather_bus(position, *, width, groups, ...)` takes only groups. Patch methods also accept `owner=`. The optional `SplitAppearance` is `"left"`, `"right"`, `"center"` or `"legacy"`. Descending reverses the physical branch assignments together with their names. Each branch still packs its bits in ascending source order. Missing and discarded bits stay disconnected. Overlapping ranges, duplicate names and out-of-bus bits fail before submission.

```python
from slew import BusGroup

groups = [BusGroup([(0, 2), (6, 2)], "outer"),
          BusGroup([(2, 1)], discard=True), BusGroup([(3, 3)], "middle")]
bus = sheet.gather_bus((200, 100), width=8, groups=groups,
                       facing="north", appearance="center", bit_order="descending")
assert bus.branches["outer"] == bus.branches[1]
```

For direct component creation or updates, use `props={"input_bits": 8, "fanout": 2, "bit_order": "descending"}` or specify a custom `mapping`. A redistribution request replaces the mapping and cannot share an edit with an explicit mapping. Facing and appearance edits preserve the current groups. See [geometry and distribution](cli.md#compare-orientations-before-routing).

### Bind duplicate or blank interface labels

Use a full child snapshot with `instance.bind_port(definition, *, pin=None, index=None, direction, width) -> PortRef`. Select one local Pin ID, local or upstream Pin agent ID or explicit zero-based interface index. Direction is `"input"` or `"output"` as seen by the parent. This example selects a 32-bit output by its persistent identity, independent of the label. Use the definition that the instance targets.

```python
child = project.snapshot(circuit="IF_ID")["circuits"][0]
pin = child["interface_ports"][3]
stable = next(p["agent_id"] for p in child["appearance"]["ports"] if p["pin"] == pin["pin"])
with project.edit() as batch:
    instance = batch.circuit(1).add_subcircuit(child["id"], (400, 200))
    ir = instance.bind_port(child, pin=stable, direction="output", width=32)
    assert ir == instance.bind_port(child, index=3, direction="output", width=32)
```

### Build a 32-bit data path

For this [standalone recipe](#run-the-standalone-recipes), copy `plugins/lumen-io/lumen-io.wasm` from the distribution beside `ergonomics.py`. Run `python3 ergonomics.py` there. It splits and repacks four bytes, checks a duplicate driver before submission, sends a keystroke and verifies the same word in live and isolated RAM.

```python
# ergonomics.py
import slew as s

word = 0x80FE2301
labels = ["B0", "B1", "B2", "B3"]
fields = [s.BusSlice(8*i, 8, name) for i, name in enumerate(labels)]
with s.Client() as client, client.create("ergonomics.lrs") as p:
    with p.edit() as batch:
        patch, sheet = batch.patch, batch.circuit(1)
        patch.add_text(s.snap_point((103.5, 46)), "Bytes", color=s.color_rgba((20, 60, 90)))
        src = sheet.add("Pin", (60, 160), bits=32, label="Word")
        split = patch.split_bus((200, 160), width=32, slices=fields)
        join = patch.pack_bus((400, 110), width=32, slices=fields)
        dst = sheet.add("Pin", (740, 110), bits=32, label="Copy", output=True, facing="west")
        sheet.connect(src[0], split.combined)
        for i, name in enumerate(labels):
            sheet.connect(split.branches[name], join.branches[i])
            sheet.add("RAM", (200*i, 400), bits=8, label=name)
        nets = patch.net_domain()
        nets.register("Data", 32, join.combined)
        nets.sink("Data", dst[0], width=32)
        try:
            nets.register("Data", 32, src[0])
        except ValueError:
            pass  # The first driver still owns Data.
        else:
            raise AssertionError("accepted a second driver")
        nets.emit()
        assert nets.summary()["Data"]["tunnels"] == 2
        keys = sheet.add_plugin(
            {"plugin": "org.slew.lumen-io", "version": "1.0.0", "path": "lumen-io.wasm"},
            "ext_keyboard", (900, 300),
        )

    dep, = p.dependencies()
    assert dep["status"] == "loaded" and dep["tools"] == ["ext_keyboard"]
    keyboard = batch.final(keys)
    assert "id" in keyboard
    sim = p.simulation
    sim.open()
    sim.set_input(word, label="Word")
    sim.plugin_action("input", s.keyboard_text("A"), id=keyboard["id"])
    state = sim.state(["Copy", {"id": keyboard["id"], "port": "avail"}])
    assert "watch" in state and [v["number"] for v in state["watch"]] == [word, 1]

    bank = s.ByteLaneRam(labels)
    steps: list[s.TestStep] = []
    for name, data in zip(labels, bank.write_u32_words([word])):
        sim.memory_write(data, label=name, address=7)
        steps.append(s.step.memory_write(name, words=data, address=7))
    assert bank.read_u32(sim, 7) == word
    steps.extend(bank.assert_u32_steps(7, word))
    assert sim.batch([{"steps": steps}])["cases"][0]["passed"]
```

**Grid and color.** `snap_coord(value, step=10)` and `snap_point((x, y), step=10)` round to the nearest grid line, with ties away from zero. Use a positive integer step. A `Color` is an `RGB` or `RGBA` tuple or list of integer channels from 0 to 255. `color_rgba(color, alpha=255)` supplies missing alpha and preserves existing alpha. `patch.add_text(position, text, color=...)` and built-in component property edits accept either form. Text and Frame accept transparency. Use `color_rgb(color)` to drop alpha for symbol fills, strokes and circuit labels.

**Bus order.** `BusSlice(lsb, width, name=None)` and plain `(lsb, width)` pairs select contiguous fields in a 1–32 bit bus. Input list order sets the branch indices. Both helpers reject overlaps, duplicate names and out-of-range bits. Gaps produce unconnected mapping entries. `split_bus` faces east and `pack_bus` faces west by default. Both accept `alias`, `facing` and `owner`. Use the returned `BusHandle.component` with `batch.final`, and its `combined` and `branches` port references with `sheet.connect` or `patch.connect_ports`.

**Named nets.** `NetDomain(patch, owner)` and `patch.net_domain(owner)` share registrations for that sheet and patch. Omit `owner` for the default sheet. Register one driver with optional `sinks=[...]` or call `sink` before `emit()`. A second driver or a conflicting declared sink width raises `ValueError` immediately. Each net accepts 1–63 sinks. By default emission requests exact labels and explicit tunnel stubs in one `route_nets` operation. Use `sheet.net_domain()` for the same registry. `register(name, width, driver, *, sinks=(), style="tunnel", tunnel_name=None)` uses the first argument as a logical key. For example, `nets.register("decode / IR", 32, src[0], sinks=[dst[0]], style="wire")` emits a wire request without a CLI name. For a tunnel, `tunnel_name="IR"` overrides the default label derived from the key. `summary()` reports declared width, sink fanout and requested tunnel count by name. The host resolves physical widths and existing labels. Check the route result for actual counts when terminals already share wires. The registry only tracks nets declared through this helper.

**Byte addresses.** Lane 0 holds bits 7–0 and lane 3 holds bits 31–24. Pass four labels, numeric IDs or explicit `{"agent_id": ...}`, `{"id": ...}` or `{"label": ...}` selectors. Use `ByteLaneRam(labels, path=["CPU", "Memory"])` to scope reads and assertion steps to one instance. Supply that same path when writing. All four lanes use the same **word index**. `write_u32_words` returns four byte lists without editing RAM. `read_u32` checks for 8-bit RAM on each live read. `assert_u32_steps` returns four `step.assert_memory` operations. An isolated batch needs its own writes or a checkpoint.

**Keyboard input.** For bindings that accept text, pass `keyboard_text("A")`, `keyboard_special("ArrowLeft")` or `keyboard_ctrl("C")` directly as the argument to `sim.plugin_action` or `step.plugin_action(key_id, "input", argument)`. Each returns a JSON string. Text requires 1–256 UTF-8 bytes without NUL. `KeyboardSpecialKey` covers Enter, Backspace, Tab, Escape, Delete, Home, End and the four Arrow keys. `KeyboardCtrlKey` accepts uppercase A–Z. The plugin determines which characters it queues.

**Deployment.** `project.dependencies()` resolves all external Wasm modules across the project without starting simulation. Each `PluginDependency` gives the module `id`, `version`, `status`, `path` and sorted unique `tools` used in the project. Recorded sources with no remaining instances have an empty tool list. A loaded entry reports the resolved file. A missing or incompatible entry has status `"missing"`, an `error` and the recorded path or `None` if absent. Ship the required modules alongside the project and check resolution again after moving it.

### Preview final geometry and align by port

On a fresh project, align a rotated input with a port of a child created in the same batch. Use the snapshot revision for both the preview and any later commit.

```python
from slew import align, align_port, place

base = project.snapshot(circuit=1, fields=["components", "wires"])
with project.edit(dry_run=True, guard={"revision": base["revision"]},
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

`place(x=..., y=...)` also works with `sheet.move`, plugin placement, checked and raw wire endpoints, waypoints and trunk vertices. Choose each axis independently. For a component `src`, use `src.x` or `src.y` for its anchor, `src["out"].y` for a routing port, and expressions such as `src.bounds.left - 40` or `src.visual.right + 20`. Both boxes offer `left`, `right`, `top`, `bottom`, `center_x` and `center_y`. Targets must already exist on this sheet when the operation executes.

`align` attaches the specified feature of the rotated part. `align_port` attaches its named or numbered port. Without either helper the coordinate places the anchor. Only explicit `snap="ceil"`, `"floor"` or `"nearest"` rounds the anchor to the 10-unit grid after subtracting the rotated offset. Use `batch.change(ref)["alignment"]` for the requested target, achieved position and rounding delta. Invalid grid values report the axis and nearest legal coordinates in `CliError.details`.

After the block exits, `batch.final(ref)` follows the host's [identity journal](cli.md#follow-an-object-through-a-patch) through all normalization steps. A component with `status="present"` includes its final position, facing, ports, bounds and visual bounds even after layout. An extraction can return `"moved"` with a new owner and ID. Wires expose `survivors` and can be `"split"` or `"merged"`. A known object with no survivor is `"removed"`.

A lookup can also report `"unknown"` for a missing key, `"wrong_scope"` for a known item in another owner, `"ambiguous"` for a local ID spanning generations or `"not_projected"` for missing final geometry. Use `sheet.wire(agent_id=...)` to disambiguate an insertion. Edit batches request final geometry automatically. For low-level calls choose `inspect=["final"]` or request a [diff](cli.md#preview-and-guard-an-edit). The diff includes moved parent contacts and bounded document field changes. Check `diff["coverage"]["complete"]` before relying on the list of fields.

To commit the reviewed operations, reuse the builder. A stale revision raises `CliError` with `details["field"] == "revision"` and `expected` and `actual` values. Read a fresh snapshot and review the changes before deciding whether to resubmit.

```python
committed = project.patch(preview.patch, guard={"revision": base["revision"]}, inspect=("diff",))
print(committed["base_revision"], committed["revision"], committed["dirty"])
```

A dry run reports `projected_revision` and `projected_dirty` alongside the live `revision` and `dirty`. Check both `session_id` and `base_revision` before replay. A fork has a different session ID even when revisions match. Saving clears `dirty` and can advance the revision. Calling `snapshot()` without arguments gives the full snapshot. Filtering preserves session metadata and sheet identities.

### Try edits and restore the document

Start with a fresh project. Save an in-memory checkpoint, try two edits and restore using the revision from the last committed patch.

```python
saved = project.checkpoint(label="before wiring")
with project.edit(guard={"revision": saved["revision"]}) as first:
    sheet = first.circuit(1)
    sheet.add("Pin", (0, 0), label="Data")
    sheet.add("NOT Gate", (200, 0))
assert first.result is not None
with project.edit(guard={"revision": first.result["revision"]}) as second:
    sheet = second.circuit(1)
    sheet.connect(sheet.component(1)[0], sheet.component(2)["in0"])
assert second.result is not None

listing = project.checkpoints()
print(listing["count"], listing["total_bytes"])
restored = project.restore(saved["checkpoint_id"],
                           guard={"revision": second.result["revision"]})
assert restored["revision"] > second.result["revision"]
assert project.snapshot(1)["circuits"][0]["components"] == []
```

`ProjectCheckpointResult` includes `checkpoint_id`, `saved_revision` and estimated `bytes`. `ProjectCheckpointsResult` lists entries in creation order. Labels accept up to 128 characters. Each session retains up to 32 entries and 64 MiB until close, subject to the host memory budget. A fork starts with its own empty list.

`ProjectRestoreResult` reports a fresh revision and the dirty state against the current save baseline. Restore never writes to disk. It preserves retired agent IDs, invalidates prior cursors and plans, and discards the simulation and its runtime checkpoints. Reopen the simulation after restoring. Use `project.simulation.checkpoint()` for runtime state. See the [document checkpoint contract](cli.md#restore-a-document-checkpoint) for guards, limits and errors.

### Guard a publication

Pass a `Guard` mapping to `plan`, `edit`, `patch`, `restore`, `save` or `convert`. All supplied checks must pass. The optional `revision` protects unsaved changes and retired IDs. `source_sha256` checks the cached source baseline. Planning and editing do not reread disk or protect external ROM and plugin inputs. Saving checks the source under lock.

```python
from slew import Guard

snapshot = project.snapshot()
guard: Guard = {"revision": snapshot["revision"]}
if "source_sha256" in snapshot:
    guard["source_sha256"] = snapshot["source_sha256"]
saved = project.save(guard=guard)
copy = project.convert("copy.lrs", guard={"revision": saved["revision"]})
```

Use `project.convert(output)` to write a separate binary `.lrs` copy. The host rebases dependency paths to the destination directory and rejects other extensions. A first save or copy requires a new destination by default. To authorize replacing known bytes, include their digest as `destination_sha256` in that call's guard. The host rejects this field on a bound save, patch or plan. Conversion keeps the original session binding.

Leave empty `*.lock` siblings beside saved projects, conversions, renders and SDK exports. They give concurrent writers a stable file to lock during atomic publication. Removing one while a Unix writer has it open can split `flock` protection across two inodes. The file remains after the lock is released.

For reproducible generators, keep `id_seed` and the order of edits stable. Changes to the generated operations or their order can change persistent IDs even with the same seed.

### Build and replay typed operations

`PatchOp` is a closed union of operation dictionaries discriminated by `op`. `PlanOp` covers layout, synthesis, port and net connections, batch routing, selective disconnection and rerouting, extraction, partition and the three appearance operations. Pass a `PatchBuilder` or a sequence of `PatchOp` values to `project.patch`. The host checks unknown fields, selector exclusivity and component-specific schemas. Python permits booleans in some integer annotations, so the builder and host also check integer inputs at runtime.

```python
from slew import PatchBuilder, PatchOp

patch = PatchBuilder(owner=1)
patch.add_circuit("Cell", alias="child")
patch.add_component("Pin", (0, 0), owner="child", alias="data")
patch.add_component("Subcircuit", (180, 80), child="child", alias="unit")
patch.move_component((200, 80), owner=1, target={"alias": "unit"})
saved: tuple[PatchOp, ...] = patch.ops
preview = project.patch(saved, dry_run=True)
```

- `owner` and `child` accept local IDs, batch alias strings or `AgentId` values. `target` also accepts a dictionary with exactly one of `id`, `alias` or `agent_id`. Use labels only in supported selectors, such as endpoints. A later rename leaves earlier resolutions intact.
- `patch.append(operation)` accepts a complete typed operation. Appending takes a recursive snapshot of mappings and sequences, including tuples. `patch.ops` is immutable and supports slicing for selective replay. Keep the prerequisite operations for any aliases used in the slice.
- Use `DocumentProperties` for built-ins and string-valued properties for plugin tools. Supply exactly one of `words` and `hex_path` to `write_rom`. `program_pla` takes both complete planes and their dimensions. `edit_pla` accepts sparse AND cells with input codes and OR cells with booleans.

### Synthesize and compare circuits

Use `PatchBuilder.synthesize_circuit` to create a new definition with `name` and an optional batch `alias`. To rebuild a definition, pass `owner` and `replace=True` or call `CircuitBuilder.synthesize(replace=True, ...)`. This example builds a half adder on the fresh main sheet, reviews a NAND implementation and compares them using `circuit_equivalence` with `strategy="binary"`.

```python
from slew import PatchBuilder, managed

with managed() as ctx, ctx.client.create("synthesis.lrs", main="Reference") as project:
    with project.edit() as batch:
        batch.circuit(1).synthesize(
            replace=True, inputs=["A", "B"], outputs=["Sum", "Carry"],
            expressions={"Sum": "A ^ B", "Carry": "A & B"},
        )

    patch = PatchBuilder().synthesize_circuit(
        name="Nand", alias="adder", inputs=["A", "B"], outputs=["Sum", "Carry"],
        table={"Sum": "0110", "Carry": [0, 0, 0, 1]},
        form="sop", basis="nand", two_input_only=True, style="compact",
    )
    plan = project.plan(patch.pop_plan(), inspect=["diff", "check", "metrics", "netlist"])
    assert plan["session_id"] == project.session_id and "resolved_op" in plan
    assert "check" in plan and plan["check"]["ok"]
    result = project.patch([plan["resolved_op"]], guard={"revision": plan["base_revision"]})
    change = result["changes"][0]
    if change["op"] == "synthesize_circuit":
        for pin in change["outputs"]:
            print(pin["name"], pin["expression"], pin["agent_id"])
        print(change["counts"])

    proof = project.simulation.equivalence("Reference", "Nand", strategy="binary")
    assert proof["proof"] == "exhaustive" and proof["equivalent"]
    project.save()
```

`SynthesizeCircuitOp` belongs to both `PatchOp` and `PlanOp`. Narrow `PatchChange` by `op` to read `SynthesizeCircuitChange`. The result lists `SynthesisPin` and `SynthesisOutput` entries in declaration order. Replacement keeps unique matching one-bit Pin identities and rejects changes that would break parent bindings.

Both builders accept `style="compact"` to share negated inputs and common terms across outputs. `SynthesisStyle` defaults to `"standard"`. Style preserves ordered interfaces and the 4,096-item budget. Compare `estimated_crossings` and `estimated_wires` on the planning `proposal` and the applied change. These counts measure the generated layout. `shared_terms` and `shared_inverters` count distinct terms and input inverters that serve multiple consumers.

Declare every output exactly once in either `table` or `expressions`. The first input is the most significant bit of each truth-table row. For two inputs, `"0110"` gives XOR in order 00, 01, 10, 11. The [synthesis rules](cli.md#synthesize-a-combinational-circuit) allow up to 12 table inputs or 32 expression inputs. Choose `form="sop"` or `"pos"` only for a table. The minimizer may choose either binary value for `"x"`, `"X"` or `"-"`. An exhaustive binary comparison includes these choices. For partially specified functions, use `project.simulation.truth_table` to check the required rows. Four-state X and E behavior can differ even for circuits with identical binary results.

### Review chosen placements and cuts

On a fresh native project, build a prefix containing aliased components. `project.plan(op, after=...)` takes a `PlanOp` and a `PatchBuilder` or a sequence of preceding edits. `pop_plan()` removes the last plannable operation from the builder and returns it for review. Planning can read external inputs such as ROM files and plugin modules. It leaves the document, issued IDs, simulation and checkpoints unchanged.

```python
from slew import Boundary, CircuitBuilder, PatchBuilder

patch = PatchBuilder()
sheet = CircuitBuilder(patch, 1)
a = sheet.add("Pin", (0, 100), label="A", alias="src")
gate = sheet.add("NOT Gate", (200, 100), alias="inv")
y = sheet.add("Pin", (400, 100), label="Y", alias="out", output=True, facing="west")

sheet.layout(columns=[[gate], [y]], pinned=[a], keep_facing=[gate])
layout_op = patch.pop_plan()
layout = project.plan(layout_op, after=patch)
print(layout["proposal"].get("ordered_columns"), layout["proposal"].get("placements"))
```

Explicit columns cover every unpinned component once. The inner lists determine row order. Compare `inferred_columns` with `ordered_columns`, `empty_levels` and `displaced_edges`. For each placement, inspect `position`, `facing`, `rotated`, `reason`, `obstacle` and `fallback_reason`. Components outside the assigned ordering have `column=None` and `row=None` even if they had inferred indices. To accept selected placements, add `sheet.move(ref, placement["position"])` and any desired rotations with `sheet.update(ref, {"facing": placement["facing"]})` to the original prefix. Preview manual moves because they can reroute wires. For whole-sheet replay use the [layout wire policy](#tune-a-circuit).

Here we keep the original coordinates, route the three components and propose moving the gate to a child. Start the cut with a new builder for the unchanged layout prefix. The original aliases resolve when the host executes the combined patch.

```python
prefix = patch.ops
edits = PatchBuilder()
parent = CircuitBuilder(edits, 1)
src, inv, out = (parent.component(i) for i in ("src", "inv", "out"))
parent.connect(src[0], inv["in0"])
parent.connect(inv["out"], out[0])
parent.extract(
    "Cell", [inv], position=(140, 80),
    appearance={"width": 100, "height": 60, "title": "U"},
    boundaries=[
        Boundary(src[0], "D", pin_at=(100, 100), symbol_at=(0, 20),
                 bits=1, output=False,
                 inside_guide={"waypoints": [{"x": 150}]},
                 outside_guide={"waypoints": [{"x": 60}]}),
        Boundary(out[0], "Q", symbol_at=(100, 20)),
    ],
)
cut_op = edits.pop_plan()
before_cut = (*prefix, *edits.ops)
plan = project.plan(cut_op, after=before_cut)
cut = plan["proposal"]
print(cut.get("boundaries"), cut.get("moved_components"), cut.get("budget"))
assert project.session_id == plan["session_id"]
assert "resolved_op" in plan
ops = (*before_cut, plan["resolved_op"])
revision = plan["base_revision"]
preview = project.patch(ops, dry_run=True, guard={"revision": revision}, inspect=["diff"])
change = preview["changes"][-1]
assert change["op"] == "extract_subcircuit"
assert change["slots"] == cut.get("slots")
committed = project.patch(ops, guard={"revision": revision})
assert committed["changes"] == preview["changes"]
```

Review `proposal` for the selected components, exclusions, original ports, drivers, pulls, Splitter bit mappings and inferred fields. The `budget` separates selected components and generated Pins. Counts for future routes are unknown. A legal proposal can still fail during preview with `route_blocked` or a budget error. Inspect `change["child_after"]` and `change["routing"]` for the routed counts and results on each side.

Replay the returned `resolved_op` unchanged. Its approval covers the session, base revision, preceding operations, resolved edit and external inputs. Changing the prefix, membership, group order, package, routing policy or input files requires a fresh plan. A stale revision or mismatched approval raises `CliError` with code `conflict`. Preview and commit the same operations. Approval is an optimistic check that leaves external files unlocked.

Choose `appearance={"kind": "default"}` for a native interface or pass package fields such as `appearance={}` for a generated box. Supply this choice for each `extract` and `PartitionGroup`. Every group resolves against the same original sheet. The host places all instances on one staged parent in request order before routing. Use `proposal.get("extracted", [])` to inspect each group. The `parent_link` on a shared cut identifies the one group and boundary that routes the parent net. Only one outside guide may constrain that link.

- Choose one `Boundary` per constrained net using an original port. Supply `bits` for an unknown width and `output` when neither side drives. True means the child drives the parent. Known widths and drivers must agree with explicit choices. Conflicting drivers, duplicate bindings and ambiguous selectors reject the patch.
- `pin_at` uses child coordinates. `position` places the parent instance. Both use the 10-unit grid within ±1,000,000. `symbol_at` uses drawing coordinates on the box edge. Default symbols can have off-grid drawing positions. Leave these implicit or choose a custom package and explicit legal slots. For a partial set of slots, include `"require_all_pins": False` in the package.
- Supply literal guide mappings starting at the generated Pin in the child or the instance contact in the parent. Use a trunk for more than one other contact, up to 63 per side. A guide requires wires. Omitting the guides uses the same routing policy on both sides. The [protocol guide](cli.md#review-a-proposal-before-routing) lists the proposal fields and budgets.

### Edit an existing definition

Use `batch.circuit_by_agent_id(id)` for a persistent definition, `sheet.by_agent_id(id)` for a component and `sheet.wire(id=...)` or `sheet.wire(agent_id=...)` for an existing wire. `sheet.endpoint(net_endpoint)` converts a netlist record to a `PortRef` with the exact `routing_port`. It uses the endpoint’s persistent component ID. Ordinary strings remain aliases. Labels are available only on operations that accept them.

```python
from slew import RoutingPolicy

with project.edit(policy=RoutingPolicy()) as batch:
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

`batch.change(ref)` returns the unique creation in this patch, including generated objects. It raises `KeyError` if there is no unique creation. `batch.changes_for(ref, roles=None, follow=False)` lists direct references and effects once each in submission order. For example, `roles=("write", "remove")` selects mutations and removals. Other roles are `"create"`, `"read"` and `"constraint"`. Set `follow=True` to include later generations reached through moves, splits and merges. A polyline handle covers its emitted range.

The batch indexes the result once without another host call. An alias, local ID and `AgentId` for the same generation share a history within their owner. References from other batches are rejected. Inspect `change["op"]` to narrow `PatchChange`. `batch.result["changes"]` retains the original payload.

| Sheet method | Chainable `PatchBuilder` operation |
| --- | --- |
| `move(ref, at)`, `update(ref, props)` | `move_component`, `update_component` |
| `update_plugin(ref, props=...)` | `update_plugin` |
| `remove(ref)`, `remove_wire(wire)` | `remove_component`, `remove_wire` |
| `set_appearance(...)`, `update_appearance(bindings=...)` | `set_appearance`, `update_appearance` |
| `reset_appearance()`, `extract(name, refs, ...)` | `reset_appearance`, `extract_subcircuit` |
| `rename(name)`, `delete_definition()`, `set_main()` | `rename_circuit`, `remove_circuit`, `set_main_circuit` |

For example, `batch.patch.move_component((200, 60), owner=1, target=3)` uses the same host rerouting as `sheet.move`. Apply related properties in one `update`. Extraction returns the new child editor and accepts `alias`, `instance_alias` and `position`. The inline appearance determines the child geometry before routing. Any later appearance edit preserves existing parent wire coordinates, even in the same batch. The host rejects deletion of a referenced definition.

For Wasm values, select a tool explicitly from `client.plugin_catalog(path)["tools"]` and call `tool_properties(tool, {"capacity": 8})` for a tool declaring that integer. The helper checks exact booleans, integer ranges and choice strings against the catalog and returns only the supplied properties as strings. Booleans cannot stand in for integers. Pass that result as `props` or use raw strings directly. The host validates the merged values. Look for `property`, `expected`, `received` and `tool` in validation errors.

### Test Register and RAM controls

Run [`storage.py` standalone](#run-the-standalone-recipes) to drive one Pin per input in two independent projects. Both use 8-bit data and `select_high=True` (the default select is active low). On a rising edge with `sel=1`, Register captures `d` when `en=1` and separate RAM stores `in` when `str=1`. Setting the enable to zero holds the old value. The simple separate RAM omits `str`, `sel` and `clr` and writes on every rising edge.

The test leaves each output unpulled on purpose. With `sel=0` the released bus reads eight X bits, explaining the [tri-state warning](cli.md#inspect-electrical-evidence). Reselecting reveals the old byte. The last checks change the RAM read address or preset the Register without a clock edge. Active-high `clr` clears all RAM words and takes priority over Register `pre`.

```python
# storage.py
import slew


def exercise(p: slew.Project, kind, props: slew.DocumentProperties, data, enable, output):
    ports = p.geometry(kind, properties=props)["ports"]
    with p.edit() as batch:
        sheet = batch.circuit(1)
        unit = sheet.add(kind, (400, 200), label="Unit", props=props)
        nets = []
        for port in ports:
            if port["role"] == "input":
                name = port["name"]
                pin = sheet.add("Pin", (60, 60 + 60 * len(nets)), label=name, bits=port["bits"])
                nets.append([pin["io"], unit[name]])
        sheet.route_nets(nets, forbid_dangling=True)
    assert p.check()["ok"]
    sim = p.simulation
    sim.open()

    def drive(**levels):
        for name, level in levels.items():
            sim.set_input(level, label=name)

    def read():
        state = sim.state(watch=[{"label": "Unit", "port": output}])
        assert "watch" in state
        return state["watch"][0]

    drive(clk=0, sel=1, clr=0)
    if kind == "RAM":
        drive(addr=4)
    else:
        drive(pre=0)
    drive(**{data: 37, enable: 1})
    assert read()["number"] == 0
    drive(clk=1)  # Capture 37 on the rising edge.
    assert read()["number"] == 37
    drive(clk=0)
    drive(**{data: 5, enable: 0})
    drive(clk=1)  # Hold despite the changed input.
    assert read()["number"] == 37
    drive(clk=0, sel=0)
    drive(**{enable: 1})
    drive(clk=1)
    assert read()["binary"] == "XXXXXXXX"
    drive(sel=1)
    assert read()["number"] == 37
    if kind == "RAM":
        drive(addr=5)
        assert read()["number"] == 0
        drive(addr=4)
        assert read()["number"] == 37
    else:
        drive(pre=1)
        assert read()["number"] == 255
    drive(clr=1)
    assert read()["number"] == 0


with slew.Client() as client:
    with client.create("reg.lrs") as p:
        exercise(p, "Register", {"trigger": "rising", "select_high": True}, "d", "en", "q")
    with client.create("ram.lrs") as p:
        simple = p.geometry("RAM", properties={"interface": "separate", "simple": True})
        assert {port["name"] for port in simple["ports"]} == {"data", "addr", "in", "clk"}
        props: slew.DocumentProperties = {
            "interface": "separate", "simple": False, "select_high": True,
        }
        exercise(p, "RAM", props, "in", "str", "data")
```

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

`program_pla` sends one `update_component` with dimensions and both complete term-major planes. For sparse edits, use zero-based term rows and input or output columns. Plane `"and"` accepts `"disconnected"`, `"direct"` and `"inverted"`. Plane `"or"` accepts booleans. Errors identify the cell, plane and shape. `set_label` changes only supplied fields, including individual font properties. All four helpers are also chainable on `PatchBuilder`, with an optional `owner=` selector. See [document operations](cli.md#program-document-data) for host limits.

## Add a Pin to an existing symbol

Use `update_appearance` to edit bindings in place. The host retains custom shapes exactly, including any hand-drawn text. Adding a Pin automatically creates a binding without moving existing slots. This example opens the [Buffer project](#author-several-sheets-in-one-patch), moves the new input to the west edge and verifies that the drawing is unchanged. The new Pin is ready for wiring.

```python
from slew import AppearancePort, managed

with managed() as ctx, ctx.client.open("logic.lrs") as project:
    source = project.snapshot("Buffer", fields=["artwork"])
    circuit = source["circuits"][0]
    symbol = circuit["appearance"]
    assert symbol["kind"] == "custom"
    with project.edit(guard={"revision": source["revision"]}, inspect=["diff"]) as batch:
        child = batch.circuit(circuit["id"])
        extra = child.add("Pin", (0, 240), label="Extra")
        child.update_appearance(bindings=[AppearancePort(extra, position=(0, 50))])
    assert batch.result is not None
    for change in batch.result["changes"]:
        if "binding_changes" in change and "parent_contacts" in change:
            print(change["binding_changes"], change["parent_contacts"])
    updated = project.snapshot("Buffer", fields=["artwork"])["circuits"][0]["appearance"]
    assert "artwork" in updated and "artwork" in symbol
    assert updated["artwork"] == symbol["artwork"]
    assert updated["ports"][:-1] == symbol["ports"]
    project.save()
```

`fields=["artwork"]` requests the structural symbol with its ordered `ShapeSource` list. Without this opt-in, the standard snapshot reports `shape_count` and omits the shapes. Each port has a local `pin`, persistent `agent_id`, label, bits, direction, east-facing `offset`, actual `drawing` coordinate and `geometric_side`. The side describes the nearest edge. A snapshot cannot recover the generator's intent from rectangles or text.

### Move bindings without redrawing a symbol

Supply exact `position` values for one or more custom bindings. Omitted Pins stay in place. The anchor and final positions must be on the 10-unit grid within ±1,000,000. You can swap slots in one operation because the host checks uniqueness after applying all replacements. Use `reset_appearance()` to discard artwork and return to the default symbol.

Symbol edits keep parent wire coordinates fixed. Inspect `parent_contacts` on the plan or change for disconnections across all parents. The transaction journal links `binding_changes` and `parent_contacts` to Pins and instances. For the net effect, check `diff["coverage"]["complete"]` before interpreting absent `binding` or `artwork` deltas. A null `before` or `after` marks an added or removed binding.

### Materialize a default symbol

For a default symbol, `drawing` is the displayed position measured from the top left. Binding edits use `editable_drawing`, which adds `editable_anchor` to the local offset. A single centered Pin illustrates the difference. The displayed position is off grid, so you must explicitly confirm a legal editable position even when the proposed one is already on grid.

```python
from slew import PatchBuilder, managed

with managed() as ctx, ctx.client.create("default.lrs") as project:
    project.patch(PatchBuilder().add_component("Pin", (0, 0)))
    symbol = project.snapshot()["circuits"][0]["appearance"]
    port = symbol["ports"][0]
    assert port["drawing"] == [0, 15] and port["requires_replacement"]
    assert port["editable_drawing"] == symbol["editable_anchor"] == [100, 100]
    patch = PatchBuilder().update_appearance(
        materialize_default=True,
        bindings=[{"pin": {"agent_id": port["agent_id"]}, "position": [100, 100]}],
    )
    op = patch.pop_plan()
    plan = project.plan(op)
    assert plan["proposal"].get("materialized_default")
    assert plan["proposal"].get("default_appearance") == symbol
    project.patch([op], guard={"revision": plan["base_revision"]})
```

`materialize_default=True` fixes the editable rectangle and curve as custom artwork. Review every port flagged `requires_replacement`. The host never rounds positions or invents a title. If no Pin requires replacement, you can pass `bindings=[]` to materialize without moving Pins. See the [coordinate conventions](cli.md#inspect-a-symbol-before-placement).

### Save and reuse a generation recipe

Keep a `SymbolRecipe` from a `set_appearance` change or creation proposal in your script. The recipe contains the resolved style and exact side offsets for the current local Pin IDs. Use it only with the corresponding Pins. A blank title stays blank. To intentionally redraw existing shapes, opt in with `replace_artwork=True`.

```python
from slew import PatchBuilder, SymbolRecipe, managed

with managed() as ctx, ctx.client.create("recipe.lrs") as project:
    patch = PatchBuilder().add_component("Pin", (0, 0), alias="a")
    patch.set_appearance(width=120, height=60, title="", pin_labels=False,
                         ports=[{"pin": {"alias": "a"}, "side": "west"}])
    created = project.patch(patch)["changes"][-1]
    assert created["op"] == "set_appearance"
    recipe: SymbolRecipe = created["recipe"]
    redraw = PatchBuilder().set_appearance(**recipe, replace_artwork=True)
    op = redraw.pop_plan()
    plan = project.plan(op)
    assert plan["proposal"].get("slots") == created["slots"]
    replay = project.patch([op], guard={"revision": plan["base_revision"]})
    assert not replay["changed"]
```

Omit `ports` to generate all slots. Passing a list, even an empty one, requires every Pin by default. Use `require_all_pins=False` to allocate omitted slots automatically. A side without an offset also requests a free position. Inspect `generated_pins` and `slots` on the result. A rejected edit raises `CliError` with `details["field_path"]` and, where applicable, a selector, Pin ID or `missing_pins`.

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

On an empty sheet, route a vertical trunk with `NetSpec` and move it to a horizontal corridor with `SheetNetOverride`. Both accept a reusable `RouteGuide`.

```python
from slew import NetSpec, RouteGuide, SheetNetOverride, via_x, via_y

with project.edit() as batch:
    sheet = batch.circuit(1)
    a = sheet.add("Pin", (0, 0), label="A")
    b = sheet.add("Pin", (200, 100), output=True, facing="west", label="B")
    guide = RouteGuide(trunk=via_x(80))
    sheet.route_nets([NetSpec([a["io"], b["io"]], guide=guide)])
    override = SheetNetOverride(endpoint=a["io"], trunk=via_y(40))
    sheet.reroute_nets(endpoints=[a["io"]], net_overrides=[override])
```

`guide=via_x(80)` abbreviates `guide=RouteGuide(trunk=via_x(80))`. The same helpers and raw dictionaries such as `trunk={"x": 80}` work in `PatchBuilder` connections and `NetOverride` entries. Builders expand `guide` into ordinary protocol fields. Supply each field just once. The raw service takes the expanded fields directly.

- For a relative corridor use `via_x(src.visual.right + 20, snap="ceil")` or `via_y(src.bounds.bottom + 40, snap="ceil")`. Use `place(x=src["out"].x + 40, y=dst["in0"].y)` for a waypoint or trunk point. Each expression resolves when that routing operation executes.
- Use the 10-unit grid within ±1,000,000 for all guides. With `trunk=via_x(100)` or `trunk=via_y(40)`, the spine spans the outermost tap junctions. For a fixed path, use `trunk=[(100, 40), (100, 160), (260, 160)]`. Supply 2–32 points with at least two distinct locations. The router keeps both ends and targets the nearest point on the spine for each tap.
- Use up to 32 waypoints on a two-port net. A point fixes a location. `via_x(80)` moves horizontally to x = 80, then vertically toward the next anchor. `via_y(40)` works symmetrically. Together they meet at (80, 40). Separate parallel corridors with a point or a perpendicular corridor.
- With `route_mode="guided"` (default), A* visits every resolved point in order and can detour around obstacles. Automatic routing prefers a 10-unit step straight out of a port and avoids following component outlines. Fixed guides, tight channels and retries under search or sheet limits can still leave outline runs. `corner="auto"` leaves the initial direction open. `"hv"` or `"vh"` gives a small preference to a horizontal or vertical start on each leg.
- With `route_mode="direct"`, each leg runs straight or takes one elbow. `"hv"` and `"vh"` enforce that order. `"auto"` favors an elbow that clears outlines, then one that follows the port normals. Horizontal first breaks a tie. The desktop editor also compares both elbows for body collisions, outlines and port direction. Hold Shift to flip the preview and committed bend together. A turn or waypoint cannot land on a foreign wire. A straight segment can cross its interior perpendicularly.
- Guided taps and corridor segments can detour around obstacles. Direct mode requires clear taps and a clear spine. Use only one guide per net and omit `style="tunnel"` and `name`. Optimized batches pin guides before automatic nets. Both ordering modes return outcomes in request order.
- A blocked guide raises `CliError` even if the policy allows tunnels. Check `error.details` for the zero-based `waypoint_index` (also used for polyline points) and `conflict_point` when available. Explicit waypoints or trunks can add a second path between connected ports. Exact existing segments are reused.

### Place and route parallel signals

On a fresh project, place two banks of Pins at a 60-unit pitch. Each bank uses one pinned anchor. The signals run to progressively smaller X coordinates so the branches clear adjacent lanes.

```python
from slew import CircuitBuilder, PatchBuilder, RoutingPolicy

patch = PatchBuilder(policy=RoutingPolicy(avoid_labels="measured"))
sheet = CircuitBuilder(patch, 1)
left = [sheet.add("Pin", (0, i * 80), label=f"A{i}") for i in range(4)]
right = [
    sheet.add("Pin", (400, 240 + i * 80), output=True, facing="west", label=f"B{i}")
    for i in range(4)
]
sheet.layout(
    pinned=[left[0], right[0]],
    align=[{"axis": "x", "members": bank} for bank in (left, right)],
    distribute=[{"axis": "y", "spacing": 60, "members": bank} for bank in (left, right)],
    avoid_labels="measured",
    keepouts=[((100, 460), (300, 500))],
)
sheet.route_nets(
    bundles=[{
        "axis": "vertical", "coordinate": 200, "pitch": -10, "mode": "direct",
        "nets": [[a[0], b[0]] for a, b in zip(left, right)],
    }],
    explain=True,
)
op = patch.pop_plan()
plan = project.plan(op, after=patch, inspect=["metrics"])
assert plan["proposal"]["summary"]["total_crossings"] == 0
result = project.patch(patch.ops + (op,), guard={"revision": plan["base_revision"]})
assert result["changes"][-1] == plan["proposal"]
```

`sheet.layout` and `LayoutConfig` accept `SheetAlignment` and `SheetDistribution` with local handles. For `patch.layout_circuit`, use `AlignConstraint` and `DistributeConstraint` with selectors. Choose two or more distinct members, axis `"x"` or `"y"`, and an alignment edge of `"anchor"`, `"min"`, `"center"` or `"max"`. Distribution uses an exact anchor `"pitch"` by default. Choose `mode="gap"` for minimum clearance between bounds. Use a multiple of 10 from 10 to 1000 for either spacing.

`sheet.route_nets` accepts ordinary nets, `SheetRouteBundle` entries with port lists or `NetSpec` members, or both. For low-level `patch.route_nets(1, bundles=[...])`, use `RouteBundle` entries whose `nets` contain `BundleNet` dictionaries with `endpoints`. Each bundle takes 1–64 wire nets. `"vertical"` selects X and `"horizontal"` selects Y. The default `pitch` is 10. The default `mode="manhattan"` permits detours. Set `mode="direct"` and optionally `corner="hv"` or `"vh"` on the bundle to constrain all its lanes. Use member waypoints for the root approach and taps for exact junctions. Inspect `bundle_index`, `lane_index` and `lane_coordinate` on routed results or via `error.route_details()`.

Pass `keepouts` as a sequence of `KeepoutRect` corner pairs to layout, connections, batch routing or rerouting. Choose `avoid_labels="estimated"` for portable estimates or `"measured"` for host font geometry. Both options also work in `RoutingPolicy`. Explicit keywords override the corresponding policy fields. Defaults are no rectangles and `"none"`. A hard box touching a requested terminal is exempt for that net. Review [rectangle and lane rules](cli.md#reserve-space-and-avoid-labels) and check `project.metrics(labels="measured")` after routing.

### Compare routed orientations

`client.geometry_variants(kind=None, *, properties=None, facing=None, wasm=None, tool=None, labels="estimated", peers=(), locks=()) -> GeometryVariants` is read-only. The project form also accepts `circuit=` for a child symbol. Each `GeometryPeer` supplies a port index and a target offset from the proposed component anchor. Lock supported `OrientationField` values to keep them fixed. The first entry represents the input configuration. Remaining variants include applicable Splitter appearances, Pin label sides and mux `top_right` choices. Check `label_opposite_escape` on Pins. The [CLI geometry reference](cli.md#compare-orientations-before-routing) describes the limits and estimates.

```python
choices = project.geometry_variants(
    "Splitter", properties={"input_bits": 32, "fanout": 8}, locks=["appearance"],
    peers=[{"port": 0, "target": (0, 120)}, {"port": 1, "target": (-10, -120)}],
    labels="measured",
)["variants"]
for v in choices:
    print(v["facing"], v.get("peer_distance"), v.get("ordering_inversions"),
          v["ports"][1].get("source_bits"), v.get("captions"))
```

`project.compare_plans(candidates, *, metrics_options=None, guard=None) -> PlanComparison` accepts up to 32 pairs of a unique name and a `PatchBuilder`, `PatchOp`, sequence of patch operations or `None`. A single empty candidate names the saved baseline. Omitting it adds `current`. The helper uses one guarded revision. It calls `plan` for plannable final operations with the preceding edits as the prefix, and dry-runs other patches and the baseline. Each trial requests check and quality metrics for static and document text. Measured labels are the default. Estimates are supported. Omit pagination cursors.

```python
from slew import PatchBuilder

# Use IDs and coordinates from the open board.
trials = []
for variant in choices:
    patch = PatchBuilder()
    patch.reroute_nets(24, moves=[{"target": {"id": 125}, "position": (6220, 1950),
                                   "facing": variant["facing"]}],
                       order="optimized", explain=True, avoid_labels="estimated",
                       policy={"preset": "low_crossing"}, forbid_dangling=True)
    trials.append((variant["facing"], patch))
result = project.compare_plans(trials, metrics_options={"circuit": 24})
for trial in result["ranked"]:
    print(trial["name"], trial.get("failure"), trial.get("delta"))
winner = result["winner"]
if winner and winner["operations"]:
    preview = project.patch(winner["operations"], guard=result["guard"], dry_run=True)
```

`ranked` uses whole selected sheets, including frozen wires. Passing checks come first, then body violations, dangling ends, tunnels, static and document text conflicts, crossings, forward and total backtracks, bends, maximum detour, boundary contacts, wire length and summed sheet area. Input order resolves ties with the baseline first. Each successful trial includes `check`, static `metrics` and `totals`, document totals in `document`, `footprint`, `elapsed_ms` and numeric `delta` from the baseline. The time covers both previews and does not affect ranking. Inspect `proposal` when present. A rejected trial retains `failure` with code, message and details. A revision conflict aborts the comparison. No passing candidate gives `winner=None`. Publication requires a separate guarded patch.

Each move accepts the applicable `facing`, `appearance`, `label_facing` and `top_right` fields along with its target and position. A Splitter move with `branch_permutation=[1, 0]` exchanges two bit groups together with their net bindings. Omit it to preserve port indices. Mux inputs always keep their logical order. Nearby single-load ties use the consumer port’s outward side, including at corners.

### Preview tidy routing and soft labels

`RoutingPolicy.quality` accepts `"legacy"` (default) or `"tidy"`. The independent boolean `MetricsOptions.quality` enables measurements on the candidate. This example previews rerouting an existing net with a Pin at component ID 2 on sheet 1.

```python
from slew import MetricsOptions, PatchBuilder, RoutingPolicy

policy = RoutingPolicy(
    quality="tidy", preset="low_crossing",
    avoid_labels="estimated", label_policy="soft",
)
patch = PatchBuilder(policy=policy)
patch.reroute_nets(1, endpoints=[{"id": 2, "port": 0}], explain=True)
options: MetricsOptions = {
    "circuit": 1, "quality": True, "labels": "measured", "text_scope": "static",
}
preview = project.plan(patch.pop_plan(), inspect=["metrics"], metrics_options=options)
for net in preview["proposal"].get("nets", []):
    if isinstance(net, dict) and "explanation" in net:
        proof = net["explanation"]
        print(proof.get("score"), proof.get("label_hits"), proof.get("pops_used"))
```

Both builders accept the same overrides on `connect_net`, `route_nets` (alias `connect_nets`) and `reroute_nets`. Set `label_policy` only with estimated or measured labels. The default `"hard"` avoids inclusive document rectangles. `"soft"` prices static captions by entry and distance. The attached terminal may leave its own box once. Re-entry costs extra and other branches retain their own port bindings. Set `forbid_unrelated_label_hits=True` to reject unrelated text intersections on the final normalized physical net. Direct guides and user keepouts keep their geometric constraints.

Tidy routing considers length, turns, crossings, long two-terminal detours, forward reversals, boundary runs and soft text. It can spend one extra crossing for a strictly cheaper route within explicit caps. Inspect `score`, `losing_score`, `retries` and `failed_constraints` alongside the final `measured` values. The [routing objective](cli.md#choose-a-routing-objective) gives the integer weights and search budgets.

### Draw checked wires and polylines

```python
from slew import Tap

with project.edit() as batch:
    sheet = batch.circuit(1)
    src = sheet.add("Pin", (0, 400))
    dst = sheet.add("Pin", (160, 440), facing="west", output=True)
    handle = sheet.add_polyline(
        [(0, 400), (80, 400), (80, 440), (160, 440)],
        contacts=[Tap(src[0], at=(0, 400)), Tap(dst[0], at=(160, 440))],
    )

print(batch.changes_for(handle))
```

`sheet.add_wire(start, end, contacts=...)` draws one orthogonal segment. `sheet.add_polyline` draws one atomic path with 2–257 points and up to 256 segments. Diagonal pairs require `corner="hv"` or `"vh"`. Keep points on the 10-unit grid within ±1,000,000. Checked drawing rejects repeated neighbors, reversals, self-contact, overlaps, component bodies and unauthorized joins. It never detours.

Authorize a terminal with `Tap` or an existing wire with `WireTap(sheet.wire(id=7), at=(80, 420))`. Use an exact point on both the new path and the selected item. A perpendicular crossing of two interiors stays insulated unless a stop or terminal makes contact. The host checks the staged sheet and validates the normalized joins. `PatchBuilder` accepts equivalent `{"endpoint": ..., "at": ...}` and `{"wire": ..., "at": ...}` mappings.

For deliberate unchecked geometry, use `sheet.add_raw_wire` and `sheet.add_raw_polyline`. Both retain grid, range, elbow and segment checks. They bypass collision checks and can create electrical joins. The change reports `collision_checks=False`. An atomic polyline change lists insertion IDs in `segments` and normalized survivors in `wire_ids`. Use `sheet.add_raw_polyline(points, split=True)` to emit individual raw wire edits for literal coordinates. The returned `PolylineHandle` covers that whole range. Both forms work with `batch.changes_for(handle)`.

### Require exact junctions and final limits

On a fresh sheet, attach a branch at (100, 40) before routing a second, guided net. The tap uses relative axes and the source is the last endpoint in the list.

```python
from slew import HardLimits, NetSpec, Tap, place

limits: HardLimits = {"max_crossings": 0}
with project.edit() as batch:
    sheet = batch.circuit(1)
    src = sheet.add("Pin", (0, 40))
    a = sheet.add("Pin", (200, 40), facing="west", output=True)
    b = sheet.add("Pin", (100, 160), facing="north", output=True)
    c = sheet.add("Pin", (300, 40))
    d = sheet.add("Pin", (500, 40), facing="west", output=True)
    sheet.route_nets([
        NetSpec([a[0], b[0], src[0]], root=src[0],
                taps=[Tap(b[0], at=place(x=b.x, y=src.y))],
                tap_search="bounded", hard_limits=limits),
        NetSpec([c[0], d[0]], waypoints=[(400, 40)]),
    ], order="request", explain=True)

assert batch.result is not None
change = batch.result["changes"][-1]
assert change["routing_order"] == [0, 1]
evidence = change["nets"][0]["explanation"]
print(evidence["root"], evidence["wire_ids"], evidence["measured"])
```

`order="request"` preserves input order on every pass by default. Opt into `order="optimized"` to route guides first. Results always stay in input order. Endpoint reversal also requires explicit `allow_reverse=True`. The extraction and partition helpers accept both options for generated routes. With `explain=True`, inspect `request_index`, `pass_index`, `trial_index`, `policy`, `endpoint_order`, `costs`, `attempts`, `spine`, `junctions`, `mode`, `tunnel_trigger` and `tunnel_label`. Match `measured.id` and surviving `wire_ids` to `project.netlist(1, include_wires=True)`. If later edits remove or split an unconstrained route, `measured` is `None`. `sheet.connect` and `sheet.connect_net` accept the same per-net controls and provide the explanation directly on their change.

- Fixed roots and taps require wires. Select each terminal once. Pin each non-root branch at most once, using an exact point on a trunk or omitting the guide to build a spine through the taps in order. Multiple branches may share a tap. Omit waypoints with taps. A guide, fixed root, pinned tap or tunnel style rules out reversal.
- `tap_search="reject"` rejects a path that reaches another spine contact first. `"bounded"` allows up to eight retries across automatic or guided branches with the remaining leg budgets. The router excludes the observed alternate contact and preserves the spine and requested junctions. Direct routes reject this option.
- The host rechecks all first contacts after normalization, including existing paths and tunnel links. A missing or ambiguous spine, a later bypass or an altered exact tunnel label rolls back the patch. Inspect `constraint_op_index`, `op_indices` and `contact_proof`. Exact labels constrain only tunnels actually created.
- Each optional `HardLimits` field is an unsigned 32-bit integer. `max_crossings` counts foreign crossings, `max_wire_span` bounds box width plus height, `max_wire_length` limits summed lengths and `max_fanout_direct` counts non-tunnel terminals including drivers. Caps cover the whole physical net in the final normalized patch. A later route can cause an earlier request to fail atomically. Check `CliError.details` for `constraint_op_index`, `op_indices`, `net_index`, `field_path`, `actual`, `limit`, crossing and segment witnesses. The [protocol contract](cli.md#constrain-and-explain-a-route) describes route evidence and validation.

### Disconnect or reroute selected nets

For an existing wired gate with numeric ID 2, inspect a disconnect without committing it. The host returns all original terminals on each selected net, including branches and remote tunnel connections. A direct contact remains electrically connected even after its wire disappears.

```python
from slew import PatchBuilder, affected_net_endpoints

patch = PatchBuilder(owner=1).disconnect_net(endpoints=[{"id": 2, "port": "in0"}])
preview = project.patch(patch, dry_run=True)
change = preview["changes"][0]
if change["op"] == "disconnect_net":
    for group in affected_net_endpoints(change):
        print(group["net_id"], group["retained_abutments"])
        endpoints = group["endpoints"]
        if not group["retained_abutments"] and 2 <= len(endpoints) <= 64:
            patch.connect_net(endpoints, forbid_dangling=True)
    project.patch(patch, dry_run=True)
```

`affected_net_endpoints(change)` copies each endpoint list in selection order, adds surviving tunnels and groups retained contacts by original net ID. Each endpoint has a sheet-local numeric ID and port. Inspect coincident endpoints before rerouting. The example only previews groups with no retained contacts.

Use `sheet.disconnect_net(components=[gate])` inside an edit to select every port. Set `remove_tunnels=True` to delete associated tunnels and inspect `removed_tunnels`. Both builders preserve tunnels by default.

Move the same gate and turn it in one operation. The host captures its original connections, freezes unrelated wires, checks all new placements together and routes the selected nets. Review the final geometry before replaying the plan.

```python
from slew import CircuitBuilder, Guard, PatchBuilder, place

patch = PatchBuilder()
sheet = CircuitBuilder(patch, 1)
gate = sheet.component(2)
sheet.reroute_nets(
    moves=[{"target": gate, "position": place(x=gate.x + 40, y=200), "facing": "south"}],
    net_overrides=[{"endpoint": gate["in0"], "hard_limits": {"max_crossings": 1}}],
    policy={"preset": "low_crossing"},
    explain=True,
)
plan = project.plan(patch.pop_plan(), after=patch, inspect=["diff", "check", "metrics"])
assert "affected_nets" in plan["proposal"] and "diff" in plan
print(plan["proposal"]["affected_nets"], plan["diff"]["circuits"])
assert "resolved_op" in plan and project.session_id == plan["session_id"]
ops = (*patch.ops, plan["resolved_op"])
guard: Guard = {"revision": plan["base_revision"]}
preview = project.patch(ops, dry_run=True, guard=guard)
route = preview["changes"][-1]
if route["op"] == "reroute_nets":
    print(route["moved_components"], route["summary"], route["skipped_nets"])
    for net in route["nets"]:
        print(net["net_id"], net["mode"], net.get("explanation"))
# After review, commit with project.patch(ops, guard=guard).
```

For an in-place reroute, omit `moves` and select `endpoints=[gate[0]]` or `components=[gate]`. Combine lists to select their union. Omit unused lists. Each move adds all original nets touching its component. References in every move read the same pre-move geometry. `replace_tunnels=True` removes old tunnels and routes the remaining terminals under the supplied policy. Nets with fewer than two non-tunnel terminals lose their wires and appear in `skipped_nets`. A placement, routing or final constraint error rejects the entire patch.

`PatchBuilder.reroute_nets` takes protocol dictionaries such as `RerouteMove` and `NetOverride`. On a sheet, `SheetRerouteMove` and `SheetNetOverride` accept component and port handles. `DisconnectNetOp` and `RerouteNetsOp` belong to both `PatchOp` and `PlanOp`. Narrow `PatchChange` by `op` to read `DisconnectNetChange` or `RerouteNetsChange`. See the [selection and routing rules](cli.md#disconnect-or-reroute-selected-nets) for tunnel handling, ordering, guide limits and evidence.

## Tune a circuit

`project.edit(policy=...)` and `PatchBuilder(policy=...)` take a snapshot of the bound policy. Mutating the original later leaves every sheet’s defaults unchanged. A per-call policy or mapping replaces the full policy once. For example, passing `policy={"preset": "compact"}` to a connection restores the default `tunnel_policy="never"` even if the builder allows tunnels. Partition takes a full `AuthoringPolicy` with routing under `routing`. Extraction uses one routing policy for the child and parent. Layout takes a separate `LayoutConfig`.

| `tunnel_policy` | Choice for automatic routing |
| --- | --- |
| `never` (default) | Require wires. Also reject explicit tunnel requests. |
| `explicit` | Require wires unless the caller requests `style="tunnel"`. |
| `blocked` | Allow a tunnel only after a blocked wire search. Reject explicit tunnel requests. |
| `global_only` | Choose tunnels at the direct fanout threshold (default 8 distinct endpoints). |
| `congested` | Try wires first. Allow tunnels on blockage or when an explicit threshold is exceeded. |
| `auto` | Consider span, crossings, fanout and blockage. Defaults are 1600 units, 14 crossings and 10 endpoints. |

Choose `compact`, `balanced` (default), `low_crossing` or `zero_tunnel` as the preset. The last preset and `zero_tunnel=True` require `never`. Use `max_wire_span` (100–100000) and `max_crossings` (0–500) with `congested` or `auto`. Those policies and `global_only` accept `max_fanout_direct` (2–64). `congestion_passes` accepts 1–16 (default 4). With `quality="tidy"`, `max_crossings` also works under any tunnel policy and caps the final net. Other thresholds are soft. Unused thresholds fail validation.

Use `style="auto"` (default), `"wire"` or `"tunnel"`. For an explicit tunnel use `sheet.connect(a, b, style="tunnel", name="Bus", policy=RoutingPolicy(tunnel_policy="explicit"))`. A supplied `name` defaults to `name_mode="exact"`. Use 1–64 characters without surrounding whitespace or controls. `"automatic"` allows suffixes on collision. Omit the name on wire-only paths. An empty waypoint list with only `corner="auto"` has no effect. Direct mode without a trunk takes two endpoints.

Set `RoutingPolicy(forbid_dangling=True)` to reject newly open wire ends. The default is false. A connection, batch or reroute can override the policy with `forbid_dangling`. A value on an individual `NetSpec` or `NetOverride` takes priority. Route changes and batch outcomes report `new_dangling_ends` with each normalized `wire_id` and `point`, plus `dangling_ends_added`. The batch `RouteSummary` also counts additions. Clean results use an empty list and zero. Existing open points are exempt. On rejection, look for `reason == "dangling_wire_end"`, inspect `dangling_ends` and try the optional `suggested_trunk` in a dry run. An axis suggestion moves inside the port span and a polyline suggestion shortens the overrun ends.

Batch routes reserve two grid steps outside pending dense ports. With optimized order the router may move a blocked net earlier, up to twice. A `low_crossing` budget failure can retry with balanced crossing cost. Inspect `outcome.get("recovered", False)` and `outcome.get("recovery_strategy")` for `"promote_blocked_net"` or `"balanced_crossing_cost"`.

On blocked searches and stubs, `error.route_details()` includes a `blocker_summary` even if raw samples are truncated. Inspect its `reason`, `top_components` (up to eight by hit count), `blocked_port_directions`, `affected_neighbor_nets` (batch indices) and `suggestion`.

Use `error.route_details()` for a typed `RouteFailure`. A `route_blocked` error can identify a specific obstacle or a search limit. `error.placement_details()` returns `PlacementFailure` for `placement_blocked`. An explicit instance position is checked once. Automatic search considers up to 1,201 distinct positions. Review `field_path`, `group_index`, `boundary_index`, `side`, `net_index`, `endpoint_index`, `leg` or `bounds` as available. Pair errors preserve `from` and `to`. Inspect `attempts`, `windows`, `pops_used`, `rejected_alternatives`, `blockers`, `candidate_count`, `blocker_count` and `truncated`. A search destination alone gives no evidence of a collision.

On a tunnel failure, read the optional `stub` in `RouteFailure` first. Its `StubSummary` locates the `component`, `port` and `point`. Each entry in `directions` (`east`, `south`, `west`, `north`) is `"free"` or gives the blocker reason, point and available component or wire ID. `free_directions` covers the first grid step only. If the label needs more space, `min_clear_offset` and `clear_direction` can suggest a longer clear run.

**Layout protects wired sheets by default.** Choose `wire_action="clear"` to capture connectivity before deleting the wires. Keep your logical nets for rerouting. Choose `"keep_coordinates"` to retain wire segments and IDs. Check `wire_warning` and `contact_changes` for detachments and new connections, including contacts on wire interiors. Both operations leave routing to the caller.

Omit `nets` for physical connectivity. Pass lists of 2–64 endpoints or reuse `NetSpec` objects for explicit connectivity. Layout uses their endpoints only. `nets=[]` supplies zero edges. Use `connectivity="none"` to ignore connections or `"contacts_only"` to infer without wires. Only `"explicit"` accepts a list and it requires one.

On a fresh project, this proposal fixes the input, locks the gate's X coordinate and places it first in level 2.

```python
from slew import CircuitBuilder, LayoutConfig, PatchBuilder

patch = PatchBuilder()
sheet = CircuitBuilder(patch, 1)
a = sheet.add("Pin", (0, 100))
gate = sheet.add("NOT Gate", (200, 100))
policy = LayoutConfig(
    lock_x=[gate],
    partial_columns=[{"index": 2, "members": [gate]}],
    single_fanout={"mode": "nearby_or_flow", "distance": 50, "offsets": [0, 40], "rotate": False},
)
sheet.layout([[a[0], gate["in0"]]], pinned=[a], config=policy)
op = patch.pop_plan()
plan = project.plan(op, after=patch)
preview = project.patch(patch.ops + (op,), dry_run=True, guard={"revision": plan["base_revision"]})
assert preview["changes"][-1] == plan["proposal"]
```

`CircuitBuilder.layout` accepts component handles and `LayoutColumn` dictionaries. Explicit keywords override matching fields of the frozen `LayoutConfig`. Use `PatchBuilder.layout_circuit` with `Target` selectors and `PartialColumn` dictionaries for low-level operations. On missing column assignments, inspect `CliError.details["omitted"]` for every missing ID, kind and label, including Text and Frame. Read `details["hint"]` for alternatives. Choose either exhaustive `columns` or ordered prefixes in `partial_columns` with distinct indices from 0 to 4095. `lock_x` and `lock_y` preserve current anchor axes. `pinned` fixes both axes and facing outside flow. `keep_facing` blocks rotation independently.

The default origin is `(40, 40)`. Column and row gaps default to 100 and 60 and accept multiples of 10 from 20 to 1000. Unlisted Text, Frame and Callout annotations stay fixed unless you request `text="header"` or `"flow"`. Single-use Constant, Power and Ground sources stay in flow unless you request `single_fanout="nearby"` or `"nearby_or_flow"`. Required nearby placement fails if no offset fits. The second mode allows fallback. See [placement constraints](cli.md#constrain-placement) for grid limits, option defaults and failure evidence.

### Review automatic partitions

To specify mandatory membership, pass disjoint groups such as `sheet.partition([PartitionGroup("Pair", [first, last], appearance={})])`. Use `project.plan` for automatic selection. Inference is a `PlanOp` only. Both dry runs and commits require explicit groups. A builder can prepare inference with `sheet.partition(appearance=..., policy=...)` followed by `pop_plan()` before submitting the batch.

```python
from slew import PlanOp

request: PlanOp = {
    "op": "auto_partition", "circuit": 1,
    "appearance": {"kind": "default"},
    "policy": {"subcircuits": {"max_external_ports": 8}},
    "eligibility": {"include_kinds": ["LED"], "exclude_kinds": ["Clock"]},
}
review = project.plan(request)
proposal = review["proposal"]
print(proposal.get("limits"), proposal.get("inference"), proposal.get("exclusions"))
if "resolved_op" in review:
    trial = project.patch([review["resolved_op"]], dry_run=True,
                          guard={"revision": review["base_revision"]})
    print(trial["changes"])
```

`SubcircuitPolicy(auto_subcircuits=True)` or either limit triggers inference. Generated names start at `Block_1` unless you supply `name_prefix`. The effective limits default to 128 components and 32 external ports per child. Valid overrides are 16–2000 components and 2–128 ports. The host counts generated Pins and rechecks limits after routing adds Tunnels.

Use `include_kinds`, `exclude_kinds`, `include` and `exclude` to change the [safe defaults](cli.md#infer-groups-before-applying-a-partition). Inclusion allows a candidate to participate. Each attempt reports its seed, ordered candidates, scores and failed budgets. Review `impacts` for UI changes and relative instance paths when moving controls, displays or plugins. Text and Frame annotations need explicit group membership. Pins stay in their source and named Tunnels must remain together. An empty review lists exclusions and omits `resolved_op`.

## Inspect and simulate

`snapshot()` returns document geometry and definitions. Coordinates remain `[x, y]` pairs. Use `point_dict` and `bounds_dict` for named coordinates. `netlist()` reports logical endpoints, widths and tunnels. `metrics()` counts each definition once. `check()` reports electrical errors and warnings separately. These three inspections accept an optional numeric ID, persistent circuit ID or exact circuit name.

### Find components and follow their nets

On the counter example, find the counter by kind and inspect its immediate neighborhood. Use a persistent component ID returned by the first query.

```python
from slew import NeighborhoodQuery

matches = project.snapshot(1, detail="summary", fields=["components"],
                           kinds=["Counter"], region=((0, 0), (800, 400)))
sheet = matches["circuits"][0]
print(sheet["matched_components"], sheet["total_components"])
counter = sheet["components"][0]
query: NeighborhoodQuery = {
    "targets": [{"agent_id": counter["agent_id"]}],
    "hops": 1,
    "include_tunnels": False,
}
near = project.snapshot(1, detail="summary", fields=["components", "wires"],
                        neighborhood=query)["circuits"][0]
logical = project.netlist(1, components=query["targets"], hops=0,
                          include_wires=True, include_bits=True)["circuits"][0]
print(near["matched_wires"], len(logical["nets"]))
```

Use `project.snapshot(1, detail="topology", fields=["components", "wires"])` to wire a sheet. The resulting `TopologyProjectSnapshot` includes `visual_bounds` and exact `ports` on each component. It skips repeated property schemas and maps, styles and ROM contents. `detail="summary"` returns identity, bounds, placement, facing and bit width without ports. Both preserve labels, child circuit IDs and compact plugin identities where applicable. Use the default `detail="full"` to read editable properties.

Use `label_contains="data"` for a case-insensitive substring search. Both label and kind filters affect only components. An inclusive `region` filters components and wires. A neighborhood requires one circuit and one or more `{"id": ...}` or `{"agent_id": ...}` references. At zero hops it includes the targets and their incident wires. Each hop crosses one net (default 1, maximum 8). Named tunnels join by default. Request `fields=[]` with summary or filters to read counts without the arrays.

Scoped `netlist()` starts at the incident logical nets and accepts 0–4 additional hops. It includes sheet-wide and matched net counts. Bit aliases touching those nets keep their full membership. See [slice selection](cli.md#inspect-a-slice-of-a-sheet) for composition and identifiers.

### Check electrical evidence

Use `project.check(circuit=..., detail=..., scope=...)` to get a `CheckResult` with the effective `scope`, `ok`, `summary`, `tri_state_summary` and `diagnostics`. The default `CheckScope` is `"definition"`. It checks the selected definition or all definitions independently. Patch and plan inspections use that default. Choose `"hierarchy"` to follow instances from the selected circuit or main. Net findings appear once per reachable definition. Each feedback witness identifies the actual instances involved.

Use `project.plan(op, after=prefix, inspect=["check", "metrics"])` for a disposable candidate's `CheckResult` and `MetricsResult`. Select either inspection independently. Both plans and patches use default metrics on the normalized candidate unless you supply `metrics_options`. Extraction and partition proposals precede routing. To inspect completed routes, replay the prefix and resolved operation with `project.patch(..., dry_run=True, inspect=["check", "metrics"])`.

`CheckDetail` accepts `"ports"`, `"cycles"` or `"all"`. Omit it for compact results. Use `bit_indices` for affected local bits and `widths` for conflicting declarations. On `width_mismatch`, read `skipped_checks`. Physical pull conflicts still produce `opposing_pulls`. Port detail adds `endpoints` with positions, IDs, labels, declared widths and routing names. Mismatched and widthless nets use physical `pulls` without bit numbers. Other findings group driver, pull and sink evidence by logical bit in `aliases`.

`DriverWitness["release_capability"]` replaces the nullable release flag. `"never"` means continuous drive, `"possible"` means the output can release, and `"unknown"` covers opaque ABI 5 plugins and untraced interfaces. Definition checks treat child outputs as unknown. Hierarchy checks follow each backing output Pin through aliases and nested bridges. A pull or continuous drive holds the bit. Floating or wholly releasable sources can release it. Unresolved cycles, width barriers or conflicting instance summaries stay unknown.

With `detail="ports"` or `"all"`, inspect `diagnostic.get("release_controls", [])`. A `ReleaseControl` names the component and control port, its numeric active level and any directly driven `tied_constant`. For example, a Register with `select_high=True` and `sel` wired to Power reports `constant_enabled=True`. A variable select reports false and omits the tie. This evidence leaves the conservative warning in place.

Start with `project.check(scope="hierarchy")["tri_state_summary"]`. The `TriStateSummary` splits `total_warnings` into `tied_active_warnings` and `variable_or_unknown_warnings`. Review the latter first. The same warning can occur in several source groups. Each group includes up to eight sample nets.

```python
result = project.check(scope="hierarchy")
for group in result["tri_state_summary"]["groups"]:
    if group["classification"] == "variable_or_unknown":
        print(group["root_source"], group["warning_count"], group["sample_nets"])
```

On each unpulled or conditional contention diagnostic, read `release_classification`, `propagated` and `root_sources` even without port detail. Up to 64 distinct driver ports identify the origins across interfaces. A tie requires local proof at the source. Opaque drivers stay unknown.

Two continuous drivers trigger `multiple_drivers`. Multiple drivers including any possible or unknown release trigger `conditional_contention`. Only a nonempty set of all-possible drivers with no effective pull triggers `unpulled_tri_state`. See the [electrical evidence contract](cli.md#inspect-electrical-evidence) for the full rules and limits.

Inspect `project.metrics()["circuits"][i]["layout"]` after applying a patch. For example, on a sheet intended to have no overlaps or loose ends, check the results before saving.

```python
layout = project.metrics(1)["circuits"][0]["layout"]
assert not layout["overlapping_components"], layout["overlapping_components"]
assert not layout["dangling_wire_ends"], layout["dangling_wire_ends"]
for crossing in layout["crossing_points"]:
    print(crossing["point"], crossing["wires"])
```

Review `wire_body_collisions` and `unconnected_ports` against the snapshot. Each `BoundaryHuggingWire` in `layout["boundary_hugging_wires"]` identifies a wire and component that share a positive length of outline, including a run along its own port face. A perpendicular exit is clear. These are advisory findings. Highlight them with `overlays={"layout": ["boundary_hugging_wires"]}` in `project.render()`. Open ports can be intentional. To reroute a crossing, match its wire IDs to snapshot segments and choose a clear grid row beyond the obstacle. In one edit, remove the old segment with `batch.patch.remove_wire(owner=1, target=wire_id)` and reconnect the ports using `waypoints=[via_y(row)]` or a shared `trunk=via_y(row)`. Measure again to confirm the crossing is gone. The [layout report](cli.md#inspect-layout) is independent of `check()["ok"]`.

Run this from the repository or package root after building `logic.lrs` above.

```python
from slew import managed

with managed() as ctx:
    with ctx.client.open("examples/counter.lrs") as counter:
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

Use `state(watch=["Y"])` for an ordered watch list. If PC labels both a Pin and Tunnels, use `sim.state(watch=[{"label": "PC", "kind": "Pin"}])`. The optional `kind` in `SignalTarget` (also called `TargetDict`) accepts a catalog name or alias. Multiple remaining matches still raise `ambiguous_target`. A watch selector can include an instance `path` and a numeric `port` or routing name such as `"cin"`. Exact names win, followed by a unique case-insensitive match. Omit the port for single terminals and unique driven outputs. RAM, splitters and multi-output components require an explicit port. For example, use `{"id": 2, "port": "q"}` for counter Q. On `ambiguous_target`, inspect `CliError.details["candidates"]` for port indices, names, roles and widths or for matching component identities. Four-state signals expose `bits`, `binary` and `number`. An X or E bit makes `number` equal to `None`. For a bounded predicate, call `sim.run(16, until={"target": 3, "op": "eq", "value": 3})`. A run can write a new waveform with `vcd={"output": "wave.vcd"}` and watched signals.

If a Pin and Tunnel share a label, drive the root Pin with `sim.set_input(1, label="PC", kind="Pin")`. In a test or batch use `step.set_input("PC", 1, kind="Pin")`. On a missing label, inspect `CliError.details.get("suggestions", [])` for up to eight case-insensitive matches in the selected subtree or nearby spellings in the selected circuit. Each hint gives a root-relative `path`, `label`, `kind` and `target` such as `"CPU/IRQ/Trap"` for a watch or explanation. Driving an input requires that circuit to be the simulation root.

Checkpoints retain settled instance state in memory. A fork owns an independent project session. `test` and `batch` use isolated runtimes. Check `passed` for assertion failures. Truth tables and equivalence compile acyclic, width-matched combinational definitions with `bitslice64`. They leave live state and history untouched. [Plan the sweep](#filter-truth-rows-and-replay-mismatches) before comparing wide inputs. Binary coverage is the default at every width.

### Join nets, crossings and feedback

Use `net_id(entry)` for both `NetInfo` records with `net_id` and `LongestNetMetric` records with `id`. Join the same definition at one unchanged revision. Request wires to keep nets with no endpoints.

```python
from slew import net_id

sheet = project.netlist(1, include_wires=True, include_bits=True)["circuits"][0]
by_id = {net_id(net): net for net in sheet["nets"]}
metrics = project.metrics(1, labels="estimated", nets="all", sort="wire_length")["circuits"][0]
for ranked in metrics["nets"]:
    print(ranked["wire_length"], by_id[net_id(ranked)]["endpoints"])
layout = metrics["layout"]
for crossing in layout["crossing_points"]:
    for leg in crossing["legs"]:
        net = by_id[leg["net_id"]]
        print(crossing["point"], leg["wire_id"], net["endpoints"])
report = project.check(circuit=1, scope="hierarchy", detail="all")
for cycle in report.get("cycles", []):
    print(cycle["cross_sheet"], cycle["members"])
    for hop in cycle["path"]:
        src, dst = hop["from"], hop["to"]
        print(hop["kind"], src["instance_path"], src["net_id"], dst)
for gap in report.get("coverage_gaps", []):
    print(gap["instance_path"], gap["kind"], gap["net_id"])
```

Join IDs only within one sheet and revision. `include_wires` returns normalized wire IDs and endpoints per physical net, including nets without ports. `include_bits` adds LSB-first `bit_ids` for width-consistent nets. Look up shared logical bits in the sheet's `aliases` to navigate splitter branches.

Each `CycleWitness` includes a closed path of `CycleHop` records. Both `CycleEndpoint` objects identify the local circuit, component, port, bit and net. The root has `instance_path=[]`. Each descent appends the instance component ID. Use the endpoint's `circuit_id` when looking up a child net. Inspect `AnalysisBoundary` entries for intentional stops at state, interaction or plugins and `CoverageGap` entries for incomplete analysis. A structural cycle alone cannot establish runtime oscillation.

### Compare ranked nets and label boxes

`project.metrics()` defaults to `nets="all", sort="wire_length"`. Check the returned `query` before comparing reports. Each sheet's `nets` includes isolated contacts and sorts by descending length, descending span and ascending net ID. Use `sort="span"` to prioritize span or `nets="top10"` to restrict the selection to ten. `top_longest_nets` always summarizes the first ten of the ranking. Each net has `crossing_indices` into the complete sheet's crossing points.

Use the same `MetricsOptions` for `plan`, `patch` or `edit` with `"metrics"` in `inspect`. Pass the options to `metrics()` as keyword arguments after committing. A circuit selector resolves against the candidate, so it can refer to a definition added in the same batch.

```python
from slew import MetricsOptions

options: MetricsOptions = {
    "circuit": 1, "quality": True, "sort": "detour_ratio", "net_limit": 10,
    "labels": "measured", "text_scope": "static",
}
plan = project.plan(op, inspect=["metrics"], metrics_options=options)
preview = project.patch([op], dry_run=True, inspect=["metrics"], metrics_options=options)
print(preview["metrics"]["totals"])
for net in preview["metrics"]["circuits"][0]["nets"]:
    print(net["id"], net.get("detour_ratio"), net.get("detour_ineligible_reason"))
```

With `quality=True`, each sheet and `totals` report `bends`, `backtracks`, `forward_backtracks`, `non_normal_departures`, `eligible_pairs`, `high_detour_pairs`, `max_detour_ratio` and `max_length_over_span` before ranking limits. Review each sheet's `quality_samples` for port, wire and coordinate evidence. Sort by any of the four turn or departure counts, `detour_ratio` or `length_over_span` to enable quality automatically. The two ratios divide `wire_length` by `endpoint_span` and `span` respectively. Only wired, tunnel-free pairs with two distinct terminal positions have an endpoint span. A detour ratio of 2 or more counts as high. See the [measurement definitions](cli.md#inspect-layout).

For a bounded page, set `net_limit` from 1 through 4096. Continue with one circuit, its `next_cursor` and the same ranking, quality, label mode and text scope. The limit may change and defaults to 4096 on continuation. Keep the project revision fixed. For a given circuit, totals, layout findings and the summary repeat on each page.

```python
page = project.metrics(1, net_limit=50)["circuits"][0]
ranked = list(page["nets"])
while "next_cursor" in page:
    page = project.metrics(1, net_limit=50, net_cursor=page["next_cursor"])["circuits"][0]
    ranked.extend(page["nets"])
assert len(ranked) == page["nets_total"]
```

Omit `labels` or set `labels="none"` to skip collision analysis. Choose `labels="estimated"` for reproducible core estimates across machines or `labels="measured"` for shaped world-space ink at scale 1.0. The latter depends on host fonts. Check the report's `resolved_fonts` and use the same font versions when comparing results. Both modes exclude simulation values.

```python
layout = project.metrics(1, labels="measured")["circuits"][0]["layout"]
if "labels" in layout:
    print(layout["labels"]["source"], layout["labels"].get("resolved_fonts", []))
for overlap in layout.get("label_overlaps", []):
    print(overlap["a"]["label"], overlap["b"]["label"], overlap["bounds"])
for hit in layout.get("wire_label_collisions", []):
    print(hit["relation"], hit["net_id"], hit["owner"]["label"], hit["from"], hit["to"])
print(layout.get("self_width_caption_collisions"), layout.get("unrelated_wire_label_collisions"))
```

With labels enabled, `totals` includes counts for `wire_label_collisions` and `label_overlaps`. The default `text_scope="document"` keeps the original document inventory. Use `text_scope="static"` for Splitter branch captions, Frame and Callout badges, slice ranges, reduction operators, comparison captions, subcircuit pin text and static plugin text as well. Inspect `included`, `excluded` and `incomplete_kinds` in the label report. Measured static comparisons use clipped fractional scene bounds before rounding. The pass needs no PNG or simulation. For deterministic construction use estimates, then check the candidate with measured static text on a known font set.

For a Splitter caption, only the owner's specific `port_index` (one plus `branch_index`) counts as `"self_branch_caption"`. Wires on a different branch net are `"unrelated"`, as are hits on unbound artwork text of multiport devices. For document labels, a hit on a net connected to the label owner has relation `"self_width_caption"` for its width or `"self_label"` for other text. All other hits are `"unrelated"`. The renderer rounds each ink box outward to integer world coordinates. A box may cover whitespace in a multiline annotation. See the [layout contract](cli.md#inspect-layout) for inclusion, clipping and comparison rules.

### Observe selected instances

Full and compact states, controls, runs, RAM writes and checkpoint operations expose `fault: RuntimeFault | None`. A fault includes `reason`, numeric instance `path`, `message` and, when known, `component`. A topology fault includes `topology["reason"]`. Check `CliError.details` for the same fault and an `ExecutionReport` on runtime errors. Runs, observations and faulted results always include the report. Use `report=True` on other operations to inspect Stable batches, evaluations, sampling, plugin and memory work and pending status. Reads retain the previous counters.

For an open simulation with an instance named U, read the current subtree and page through its anomalous ports. Keep the state unchanged while paging.

```python
from slew import ObserveRequest

obs: ObserveRequest = {"issues": ["x", "e", "width_mismatch"], "scope": "subtree", "limit": 100}
while True:
    state = sim.state(path=["U"], observe=obs)
    for issue in state.get("issues", []):
        print(issue["path"], issue["net"], issue["driver"], issue["resolved"], issue["bit_indices"])
    page = state.get("observation")
    if page is None or "next_cursor" not in page:
        break
    obs["cursor"] = page["next_cursor"]
```

`ObservationPage` includes `limit`, `returned` and `truncated`. Only `sim.state` accepts a cursor. Reuse the same live session, root, instance path, scope and issue set. The page size may change. Any mutation, including reset or restore, invalidates previous cursors even when ticks and steps are unchanged. Malformed, stale and mismatched tokens raise `CliError` with code `invalid_arguments`. Remove `cursor` before starting another observation. Isolated tests and batch cases can return a bounded observation but their private runtimes cannot be paged after disposal.

Scope defaults to `"circuit"`. Width mismatches are separate from ordinary X values. Each issue also gives its component, port, tick, step and pending status. Watches retain their order and repeated values. Observation never advances simulation.

Use `sim.step(path=["U"], report=True)` for one pending batch or `sim.settle(path=["U"], report=True)` to finish pending work. In a clocked project, `sim.run(1, path=["U"], include_state=True)` returns the selected child in `state`. Pass `state_scope="root"` to include the root instead. Supplying `state_scope` without `include_state=True` raises `ValueError`. See the [observation contract](cli.md#scope-observations-and-read-stable-progress).

### Require a match by a deadline

`sim.run()` defaults to one tick. Without `until`, use 1–1,000,000 ticks. With `until`, supply 0–1,000,000 ticks explicitly. Zero tests only the initial settled boundary. A match is required by default. The SDK rejects either value of `require_match` without `until`.

```python
from slew import CliError

try:
    result = sim.run(16, until={"target": 3, "op": "eq", "value": 3}, watch=[3], trace_window=4)
except CliError as error:
    if error.code != "deadline_expired":
        raise
    print(error.details.get("deadline"), error.details.get("recent_trace"))
else:
    print(result["stop_reason"], result.get("matched_condition"), result["fault"])
```

The elapsed ticks remain committed on `deadline_expired`. The error retains the [final run evidence](cli.md#run-to-a-deadline). With `require_match=False`, expiration succeeds with `stop_reason="tick_limit"` and an expired `deadline`. Only a match adds `matched_condition`. A runtime fault or propagation limit takes precedence over expiration.

#### Restart after HALT

`sim.plugin_action("keys_hex", "41 0a", id=keyboard_id)` sends two bytes to the bundled external keyboard. A declared validator rejects malformed input with `CliError.code == "invalid_argument"` and `error.details["field_path"] == "argument"` before execution. The simulator keeps its previous state.

After a runtime `plugin_error`, inspect `error.details` for `enabled`, `fault`, `pending_count`, `settled` and `recovery_hints`. The full state is omitted by default. Use `sim.restore(checkpoint_id)` or `result = sim.reset()`. Both reset and plugin action results expose those four status fields directly. Reset can leave a paused simulator disabled. Use `sim.settle()` for pending work or `sim.set_enabled(True)` to resume.

Run [`phase.py` standalone](#run-the-standalone-recipes). The two-bit PC stops at 3 and asserts `Halted` on the third rising edge. The Clock keeps running. Driving the physical `Reset` Pin clears the PC while the Clock stays high. The next tick is a falling edge, so the restart takes six ticks. `sim.reset()` calls `simulation_reset` and restores the initial low phase, giving five ticks again.

Check that `Halted` falls before waiting for it to rise. With this clock, budget for N or N + 1 ticks and use a required `until` on each run. The exact counts below test the phase difference.

```python
# phase.py
import slew

with slew.Client() as client, client.create("phase.lrs") as p:
    with p.edit() as batch:
        s = batch.circuit(1)
        clock = s.add("Clock", (100, 300), label="Clock", props={"low_ticks": 1, "high_ticks": 1})
        reset = s.add("Pin", (400, 300), label="Reset", facing="west")
        pc = s.add("Counter", (300, 200), label="PC", bits=2,
                   props={"trigger": "rising", "counter_max": 3, "counter_overflow": "stay"})
        halt = s.add("Pin", (460, 210), label="Halted", output=True, facing="west")
        low = s.add("Constant", (80, 100), value=0)
        high = s.add("Constant", (280, 80), value=1, facing="south")
        zero = s.add("Constant", (80, 200), value=0, bits=2)
        s.route_nets([[clock["out"], pc["clk"]], [reset["io"], pc["clr"]],
                      [low[0], pc["load"], pc["up_down"], pc["pre"]],
                      [high[0], pc["en"]], [zero[0], pc["d"]], [pc["carry"], halt["io"]]])

    sim = p.simulation
    sim.open()

    def run_to_halt():
        run = sim.run(ticks=8, until={"target": "Halted", "op": "eq", "value": 1})
        assert run["fault"] is None and run["stop_reason"] == "condition_matched"
        return run["ticks_advanced"]

    def levels():
        state = sim.state(watch=["Clock", "Halted"])
        assert "watch" in state
        return [v["number"] for v in state["watch"]]

    first = run_to_halt()
    assert levels() == [1, 1]
    sim.set_input(1, label="Reset")
    assert levels() == [1, 0]
    sim.set_input(0, label="Reset")
    restart = run_to_halt()
    sim.reset()
    assert levels() == [0, 0]
    fresh = run_to_halt()
    assert (first, restart, fresh) == (5, 6, 5)
```

### Inspect recent changes

On `examples/counter.lrs`, capture the probe and the counter's Q output. The history is optional on `SignalExplanation`, so check for it before reading transitions.

```python
from slew import CaptureConfig, ExplanationOptions, step

sim = project.simulation
capture: CaptureConfig = {"window": 4, "watch": [3, {"id": 2, "port": "q"}]}
sim.open(capture=capture)
run = sim.run(6)
graph = sim.explain(3, history="recent")
if "history" in graph:
    history = graph["history"]
    print(history["capture_enabled"], history["truncated"])
    for change in history["target_transitions"]:
        print(change["tick"], change["before"], change["after"], change["node_ids"])

options: ExplanationOptions = {"selection": "strict", "history": "recent"}
steps = [step.run(3), step.assert_signal(3, "eq", 0)]
result = sim.test(steps, capture=capture, explain_on_failure=options)
failure = result["failure"]
if failure and "explanation" in failure:
    print(failure["explanation"].get("history"))
```

Pass `capture` to `sim.open`, `sim.run`, `sim.test` or `sim.batch`. A batch case may replace the default configuration. On a live runtime a new configuration starts a fresh window, and omission keeps recording. Checkpoints and forks retain the window. Reset keeps its configuration and starts a new baseline.

To look for anomalies without choosing signals in advance, use `sim.run(6, capture={"abnormal_changes": True, "scope": "subtree"})`. Read `capture["boundaries"]` and `capture["abnormal_changes"]` on the returned result, or get the current `CaptureSummary` from `sim.state().get("capture")`. An `AbnormalChange` records entry, changed bit positions or clearance of X, E or a width conflict. A null previous value identifies an abnormal baseline. See the [capture limits and timing rules](cli.md#capture-recent-committed-history).

The default `mode="incremental"` checks dirty nets after a baseline. Use `capture={"abnormal_changes": True, "mode": "full_scan"}` for a validation run over the same prefix of up to 16,384 ports. The summary echoes `mode`. Compare `total_ports` with `scanned_ports` and check `scope_instances` for the requested scope size. The counts are zero when anomaly scanning is disabled.

- `window` keeps 1–1024 frames (default 16). `max_changes` separately keeps 1–4096 abnormal changes (default 256). Quiet ticks can evict frames while preserving the anomaly log.
- `total_abnormal_changes` includes initial issues and any `changes_dropped` at the log limit. Oldest entries leave first. An oversized boundary retains its prefix in scan order.
- `truncated` combines `scan_truncated` (port or setup limit), `window_evicted` and `changes_dropped > 0`. Check the edge summary separately for dropped watch transitions.

`history="none"` omits history by default. With `history="recent"`, a disabled recorder reports `capture_enabled=False`. An enabled recorder can have no matching transitions. Recent history merges frames, retained anomalies and edges in time order, preferring the anomaly when evidence overlaps. Each `HistoryTransition` gives the `change_kind` and links a whole port to matching graph nodes through `node_ids`. Read `related_transitions` for other terminals in this graph. History is bounded observational evidence and can be incomplete even when the graph itself fits.

#### Keep sparse changes

Set `edge_summary=True` in a `CaptureConfig` with a nonempty `watch`. On a fresh counter simulation, tick six is quiet. This example retains just that frame and still finds the probe change at tick five.

```python
from slew import CaptureConfig, EdgeSummary

sim = project.simulation
config: CaptureConfig = {
    "watch": [3], "window": 1, "edge_summary": True,
    "max_edges": 2, "include_table": True,
}
sim.open(capture=config)
run = sim.run(6)
if "capture" in run and "edge_summary" in run["capture"]:
    edges: EdgeSummary = run["capture"]["edge_summary"]
    if "table" in edges:
        print(edges["table"])
    for event in edges["events"]:
        for change in event["changes"]:
            signal = edges["signals"][change["signal"]]
            print(event["tick"], signal["display_name"], change["before"], change["after"])
    print(edges["total_edges"], edges["dropped_edges"])  # 3 1
graph = sim.explain(3, history="recent")
if "history" in graph:
    print(graph["history"]["target_transitions"][-1]["tick"])  # 5
```

Each signal has a `display_name` even when you omit the table. The table uses that same name. Single-port labels such as `Clock` stay short. Multi-port components and shared labels use names like `Data.addr` and `Data.in` when unique. An unsafe or ambiguous name uses the watch index, such as `#2`. To override one name, use a `CaptureWatch` such as `{"id": 2, "port": "q", "alias": "counter:q"}` in `capture["watch"]` with `edge_summary=True`. Use a unique token of 1–32 alphanumeric characters or `_-.:`. Ordinary watch selectors reject aliases.

`EdgeSignalSummary` gives binary `initial` and `final` values and a `transitions` count since capture started or last reset. `boundaries_observed` includes the baseline and quiet ticks. Each `EdgeEvent` groups the `SignalEdge` entries for one changing boundary. `max_edges` bounds their combined count (1–4096, default 512). The recorder evicts whole events and clips an oversized event in watch order. Check `truncated` and `dropped_edges` before relying on a complete sequence.

Both `edge_summary` and `include_table` default to false. Only supply `max_edges` or enable `include_table` with edge summaries. The [table and event format](cli.md#keep-changes-across-quiet-ticks) also applies to `sim.state()`, isolated tests, individual batch cases and `CliError.details` on deadlines and runtime faults. Recent explanations combine retained edges with the frame window and report each terminal once per boundary.

### Follow one committed bit through an instance

On a fresh project, wire the high bit of a four-bit input through a splitter in a child definition. Explain the child output and check that the observed parent source is bit 3.

```python
from slew import step

with project.edit() as batch:
    main = batch.circuit(1)
    child = batch.add_circuit("Split")
    bus = child.add("Pin", (0, 0), bits=4, label="Bus")
    split = child.add("Splitter", (150, 0),
                      props={"input_bits": 4, "fanout": 2, "mapping": [0, 0, 0, 1]})
    hi = child.add("Pin", (320, 0), label="Hi", facing="west", output=True)
    child.connect(bus[0], split[0])
    child.connect(split[2], hi[0])
    a = main.add("Pin", (0, 200), bits=4, label="A")
    u = main.add_subcircuit(child, (240, 200), label="U1")
    main.connect(a[0], u["Bus"])

sim = project.simulation
sim.open()
sim.set_input(8, label="A")
graph = sim.explain("Hi", bits=[0], path=["U1"], max_depth=12, max_nodes=128)
assert any(n["path"] == [] and n["bit"] == 3 and n["drive"] == "1"
           for n in graph["nodes"])
print(graph["tick"], graph["step"], graph["pending_count"], graph["truncation"])

steps = [step.assert_signal("U1/Hi", "eq", 1)]
test = sim.test(steps, watch=["U1/Hi"], explain_on_failure=True)
assert not test["passed"]
failure = test["failure"]
if failure and "explanation" in failure:
    explanation = failure["explanation"]
    if "nodes" in explanation:
        print(explanation["nodes"][0]["resolved"])
cases = sim.batch([{"steps": steps}], explain_on_failure={
    "target": "U1/Hi", "bits": [0], "max_nodes": 32,
})
```

The isolated test starts from reset and sees zero. Its explanation and trace come from that case before disposal. The interactive input stays at eight. `sim.test` and `sim.batch` default to no explanation. Cases can override the batch setting. True selects the failed signal and differing bits, the only unmet deadline leaf or a single watch for a non-signal failure. An explicit `target` in `ExplanationOptions` takes priority. Use it when supplying a separate `path`. With several unmatched leaves the default `selection="strict"` returns `explanation_stop="ambiguous_deadline_leaves"` and indexed `explanation_candidates`. To choose the first unmatched leaf explicitly, pass `explain_on_failure={"selection": "first_unmatched_leaf"}`. Check `failure["explanation"]`, or `error.details["explanation"]` on runtime errors. Missing or ambiguous targets can produce `explanation_stop` or `explanation_error` without replacing the original failure.

Use ordinary watch targets. Supply a path once, as in `"U1/Hi"` or `path=["U1"]`. Select distinct LSB-based indices within the signal width (1–32 entries), or omit `bits` to inspect every bit. Depth accepts 0–32 and defaults to 12. The graph accepts 1–512 nodes and defaults to 128. Invalid targets, indices and budgets raise `CliError`. Follow `roots` and `edges` upstream by node ID. Node identity includes the numeric instance path, circuit, local net, component, port, bit and role. A canonical `bit_id` joins splitter aliases within a view. Read `resolved` separately from `drive` and `pull`.

`finding` distinguishes conflicting drives, floating inputs, width mismatches and plugin faults. A `possible_input` edge describes a structural dependency and cannot establish a unique cause. The typed `stop` field distinguishes `"rom"` for ROM or PLA ROM lookup, `"storage"` for mutable state including RAM and Random, and `"opaque_plugin"` for plugins. A node's `fault` is diagnostic text separate from the execution result's `RuntimeFault`. `cycle` identifies an ancestor and `shared` a previously completed node. Inspect `truncated` and `truncation` for omitted witnesses. Explanations read the committed view even with pending work. They never settle, execute a guest or advance a clock. See the [graph contract](cli.md#explain-committed-signal-bits) for field meanings and work limits.

#### Read a compact explanation

Use `sim.explain("U1/Hi", detail="summary", expand_budget=True)` for automatic retries. The same option works in `explain_on_failure={"expand_budget": True}` for tests and batch cases. The SDK type `OnFailure` accepts a boolean or `ExplanationOptions`. With expansion enabled, each supplied maximum is a ceiling. Omitted ceilings are depth 32 and 512 nodes. Start at depth 12 and 128 nodes or the respective ceiling if smaller. Only exhausted limits double, up to their ceilings. A work limit alone stops traversal. Check `budget_attempts` (including the first attempt), `max_depth`, `max_nodes` and `truncated` on the result. Without expansion, a single traversal uses the requested limits and omits the attempt count.

Pass `detail="summary"` to get a `SignalExplanationSummary`. The same option works in `explain_on_failure={"detail": "summary"}`. The default `"full"` returns a `SignalExplanation`. Both use identical traversal budgets. Recent history stays intact, so large transition lists can still dominate the reply.

```python
short = sim.explain("U1/Hi", bits=[0], detail="summary", history="recent")
print(short["node_count"], short["edge_count"], short["truncation"])
for boundary in short["boundaries"]:
    values = dict(zip(boundary["bits"], boundary["resolved_values"]))
    print(boundary["path"], boundary["component"], boundary["port"], boundary["stop"], values)
for finding in short["findings"]:
    print(finding["component"], finding["bit"], finding["finding"], finding.get("fault"))
if "suggested_budget" in short:
    limits = short["suggested_budget"]
    print(limits["max_depth"], limits["max_nodes"])
```

Each boundary groups stop nodes on one instance terminal by reason, including storage, ROM, plugin and budget stops. The suggested limits appear only on truncation and cap at depth 32 and 512 nodes. Use full detail at the same state and limits to inspect the nodes referenced by recent history.

### Filter truth rows and replay mismatches

Use the Top and Buffer definitions above. Check a `TruthTablePlan` or `EquivalencePlan` before allocating the results. Plans validate the definitions, pin pairing, fixed inputs and every supplied vector. They have `plan_only=True` and `evaluated_vectors=0`. Only `TruthTableResult` has rows and only `EquivalenceResult` gives a verdict. When passing a variable boolean, branch on `result["plan_only"] is False` to narrow the result type.

```python
from slew import managed

with managed() as ctx, ctx.client.open("logic.lrs") as logic:
    sim = logic.simulation
    plan = sim.equivalence("Top", "Buffer", plan_only=True)
    print(plan["free_input_bits"], plan["planned_vectors"], plan["work_estimate"])
    if plan["within_budget"]:
        proof = sim.equivalence("Top", "Buffer", max_counterexamples=4)
        print(proof["match"], proof["pairings"], proof["proof"], proof["vector_counts"])
        for example in proof["counterexamples"]:
            print(example["vector_index"], example["differences"])
            replay = sim.truth_table("Top", strategy="vectors", vectors=[example["inputs"]])
            print(replay["rows"])

    table = sim.truth_table("Buffer", rows="abnormal", issues=("x", "e"),
                            four_state_corners=True, max_rows=1)
    print(table["evaluated_vectors"], table["returned_rows"], table["truncated"])
```

`match="labels"` requires unique nonblank labels and equal-width pairs. Choose `match="order"` for ascending numeric component IDs within each direction. If names differ, pass `match="explicit"` and a complete `pin_map` such as `{"inputs": {"A": "D"}, "outputs": {"B": "Q"}}`. Decimal IDs work too. `PinPairing` gives each resolved pair's keys, IDs and width. Both circuits report `output_probes` when Probes provide the output columns.

- `strategy="binary"` tries every binary assignment of the free inputs. Use `fixed_inputs` to hold individual Pins constant. Generated X/E corners require `four_state_corners=True`.
- For comparisons, `strategy="sampled"` adds `samples` random assignments (default 16384) to the deterministic patterns and optional corners. The default `seed` is 1. Only this strategy accepts these two options.
- `strategy="vectors"` requires a nonempty sequence of assignments, each specifying all free inputs. Supply X/E values directly as full-width patterns. Omit generated corners. For example, use `sim.truth_table("Buffer", strategy="vectors", vectors=[{"A": "X"}])` for a one-bit input.

`planned_total` sums the `VectorCounts` fields `binary`, `corners`, `samples` and `explicit_vectors`. The SDK converts wide hexadecimal counts to Python integers. `max_evaluated` (1–262144) applies to the full plan. It defaults to 262144 for comparisons and abnormal tables. For `rows="all"` the default is `max_rows` (1–4096, default 1024) and all vectors must fit both limits. `rows="abnormal"` evaluates the full sweep and returns up to `max_rows` matches. `truncated` flags extra matches. If `within_budget` is false, inspect `within_work_budget` and the count limits. Execution of an oversized plan raises `CliError` with code `resource_limit`.

Inspect `proof` for `"exhaustive"` binary coverage, `"sampled"` or `"vectors"` coverage, or `"counterexample"`. The first mismatch is in `counterexample`. `max_counterexamples` accepts 1–256 and defaults to one. `vector_counts` covers the examined prefix. Each `Replay` in `counterexamples` includes `OutputDifference` entries with both output names and LSB-based differing bits. See [comparison results](cli.md#filter-rows-and-compare-interfaces) for the exact pattern counts and work limit.

### Require a deadline

```python
from slew import step

target = {"id": 3, "port": "in"}
stop = {"target": target, "op": "eq", "value": 3}
steps = [step.run(32, until=stop), step.assert_signal(target, "eq", 3)]
report = sim.test(steps, watch=[target], trace_window=16)
if not report["passed"]:
    print(report["failure"])
```

`step` builds ordinary mappings. Raw dictionaries still work. Use exactly one operation per step, including `step.tick()`, `step.step()` for pending batches, `step.settle()`, `step.set_input(...)`, `step.trigger_reset_pulse(...)`, `step.plugin_action(...)`, `step.memory_write(...)`, `step.assert_memory(...)` or `step.reset()`. A run step requires `ticks`. With `until`, missing the deadline fails the step by default. Inspect `failure` for the `TestFailure` and its `deadline`. Set `require_match=False` to continue after recording an expired deadline. Initial settled values count. Live `sim.run` returns `deadline` for a predicate unless a breakpoint or fault interrupts it. Test `deadlines` contains executed predicate outcomes, observed operands, `matched_leaves` indices and elapsed ticks.

A live `watch` alone returns final values. Opt into a periodic `trace` with `sample_every`. Capture and `edge_summary` operate independently. Use `sim.run(..., trace_window=16)` or `sim.test(..., trace_window=16)` with a watch list to retain recent samples in `trace`. Live `sample_every` keeps periodic samples there and the window in `recent_trace`. Each record includes absolute simulator `tick`, `relative_tick`, `batch`, `settled`, watch `values` and `step_index` (None for live or initial samples). Several unsettled records can share a tick. The window accepts zero to disable capture, up to 4096 samples and 65536 values. Failure traces default to 16 samples in tests.

A failed assertion includes the original step and available `resolved_target` evidence. Look for component, port and routing name, LSB-based `differing_bits` and `differing_mask`, or the first differing memory `address`. Runtime errors carry available context and recent samples in `CliError.details`. `sim.batch(cases, results="failures")` retains failed and errored cases with original indices. All counts, skipped cases in the summary and fail-fast scheduling are preserved.

## Render a PNG

`Project.render(output, ...)` captures the current native project, including committed edits before you save. Its `RenderResult` contains `path`, `sha256`, `bytes`, pixel `width` and `height`, `circuit_id`, `circuit_name`, `simulated`, `ticks` and `world_viewport`. The latter gives the outer pixel edges in world units as `[[min_x, min_y], [max_x, max_y]]`.

```python
from slew import managed

with managed() as ctx, ctx.client.open("examples/counter.lrs") as project:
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

### Inspect live text

For a live dashboard, `show_values=False` hides wire badges and Pin readings while keeping Probes, displays, LEDs, RAM and plugin graphics. It requires a simulated circuit. The default is `True`. Use `inspect_visuals=True` on a static or simulated circuit to inspect all recorded text at unit zoom, including splitter markings and plugin text. Both options leave the session unchanged. A symbol view rejects either nondefault option.

```python
frame = project.render("dashboard.png", include_simulation=True, show_values=False,
                       inspect_visuals=True,
                       overlays={"electrical": True, "electrical_scope": "hierarchy"})
if "visual_inspection" in frame:
    ink = frame["visual_inspection"]
    print(ink["text_count"], ink["text_overlap_count"], ink["wire_text_collision_count"])
    for collision in ink["wire_text_collisions"]:
        print(collision["wire_id"], collision["text"], collision["bounds"])
```

The optional `VisualInspection` covers the entire sheet independently of cropping and annotations. Both `text_overlaps` and `wire_text_collisions` contain at most 64 examples. Check `truncated` for omitted examples. A badge can intersect its own wire. See [inspection coordinates and fields](cli.md#inspect-circuit-text).

### Show RAM independently of the live address

For a live simulation with a RAM labeled `Data`, use the persistent component ID from a memory read. This example shows words 0–7 even if the CPU halted with address 13 on the port.

```python
from slew import MemoryView, Reference

ram = project.simulation.memory_read(0, 8, label="Data")
target: Reference = {"agent_id": ram["agent_id"]}
window: MemoryView = {"target": target, "address": 0}
project.render("ram.png", include_simulation=True, memory_views=[window],
               focus={"components": [target]}, zoom=3)
```

Supply one entry per selected RAM, with an in-range address and either an `id` or an `agent_id`. The window starts exactly there and ends after eight words or at capacity. For a child RAM, use matching `path` on the read and `instance_path` on the render. The next render follows the live address again. A static view or symbol cannot use `memory_views`.

### Crop and annotate a circuit

Pass a `RenderFocus` to fit the union of `components`, `endpoints`, a world `region` and any requested diagnostic markers. Padding applies before zoom. Omit `viewport` when using focus. A `RenderOverlays` object can also annotate a full sheet or explicit viewport. Both options require `appearance=False`.

```python
from slew import RenderEndpoint, RenderFocus, RenderOverlays, managed

with managed() as ctx, ctx.client.open("examples/counter.lrs") as project:
    output: RenderEndpoint = {"id": 2, "port": "q"}
    focus: RenderFocus = {"endpoints": [output], "diagnostics": True}
    marks: RenderOverlays = {
        "highlight_nets": [output],
        "highlight_components": [{"id": 2}],
        "highlight_boxes": [{"bounds": ((340, 145), (420, 175)), "label": "bus"}],
    }
    crop = project.render("count.png", focus=focus, overlays=marks, padding=16)
    print(crop["world_viewport"])
    if "overlay_counts" in crop:
        print(crop["overlay_counts"]["highlight_nets"])
    if "visible_overlay_counts" in crop:
        print(crop["visible_overlay_counts"]["highlight_nets"])
        print(crop.get("omitted_overlays"), crop.get("clipped_captions"))
    project.render("plain.png", focus={"region": crop["world_viewport"]}, padding=0)
```

Use `{"id": n}` or `{"agent_id": tag}` for a component in the selected definition. Add a port index or routing name to select the whole logical net through named tunnels. A `HighlightBox` accepts the same ordered corners as a keepout or the non-null `bounds` of a `RouteBlocker`.

With overlays, `overlay_counts` describes all generated markers and `visible_overlay_counts` counts those whose stroked bounds intersect the final crop. `omitted_overlays` counts wholly excluded markers. Check `clipped_captions` separately for badges partly or wholly outside the frame.

For a diagnostic crop, use `focus={"diagnostics": True}` with `overlays={"layout": ["label_overlaps", "wire_label_collisions"], "labels": "measured", "electrical": True}`. The label mode defaults to `"estimated"` and only applies to label diagnostics. Electrical checks default to `"definition"`. With `"electrical": True`, use `"electrical_scope": "hierarchy"` for checks rooted at main or, for a detached circuit, that circuit itself. Only the rendered definition's findings appear. The result includes `overlay_electrical_scope`. The scope badge stays outside marker and clipped-caption counts. If the sheet might be clean, omit diagnostic focus and inspect `overlay_counts["total"]` first. A diagnostic crop with zero markers raises `CliError`. See the [overlay fields and counts](cli.md#focus-on-a-net-or-diagnostic) for all eight `LayoutOverlayKind` values and the per-shape counting rules.

## Trace a store from synthesis to readback

Run [`store.py` standalone](#run-the-standalone-recipes) in a directory with no `store.png`. The compact decoder drives the RAM store input and an LED over a shared vertical trunk. Find `str` in the topology snapshot, then join the netlist endpoints to the wire lengths with `slew.net_id`. Use the same sheet and revision for both queries.

Preview a disconnect to check all three endpoints and any retained contacts. The preview leaves the live net intact. Reroute that net through a horizontal trunk using its terminal selector. Both routing operations reject new dangling ends. Open the simulation after editing, capture the first write and render words 0–7 while the live address is 4.

```python
# store.py
import slew

with slew.Client() as client, client.create("store.lrs") as p:
    with p.edit() as batch:
        batch.patch.synthesize_circuit(name="Control", alias="ctl", style="compact",
                                       inputs=["Stop"], outputs=["MemWrite"],
                                       expressions={"MemWrite": "!Stop"})
        s = batch.circuit(1)
        dec = s.add_subcircuit("ctl", (180, 320), label="Decode")
        ram = s.add("RAM", (500, 160), label="Data", props={
            "interface": "separate", "simple": False, "select_high": True,
        })
        addr = s.add("Constant", (180, 160), bits=8, value=4)
        byte = s.add("Constant", (180, 220), bits=8, value=37)
        select = s.add("Constant", (410, 400), value=1, facing="north")
        clear = s.add("Constant", (530, 300), value=0, facing="west")
        stop = s.add("Constant", (60, 320), value=0)
        clk = s.add("Clock", (460, 400), label="Clock", facing="north")
        led = s.add("LED", (340, 400))
        pull = s.add("Pull Resistor", (600, 160), props={"pull": "0"})
        s.route_nets([
            [ram["data"], pull["io"]],
            [addr[0], ram["addr"]], [byte[0], ram["in"]], [select[0], ram["sel"]],
            [clear[0], ram["clr"]], [clk[0], ram["clk"]], [stop[0], dec["Stop"]],
            slew.NetSpec([dec["MemWrite"], ram["str"], led["in"]], trunk=slew.via_x(260)),
        ], forbid_dangling=True)

    parts = p.snapshot(1, detail="topology")["circuits"][0]["components"]
    data = next(c for c in parts if c["kind"] == "RAM")
    pin = next(t for t in data["ports"] if t["name"] == "str")
    metrics = p.metrics(1)["circuits"][0]
    nets = p.netlist(1, include_wires=True)["circuits"][0]["nets"]
    lengths = {slew.net_id(m): m["wire_length"] for m in metrics["nets"]}
    ports = {(e["component_id"], e["routing_port"]): slew.net_id(n)
             for n in nets for e in n["endpoints"]}
    key = ports[data["id"], pin["name"]]
    print(pin["position"], lengths[key])

    end: slew.ByIdEndpoint = {"id": data["id"], "port": "str"}
    cut = slew.PatchBuilder(owner=1).disconnect_net(endpoints=[end])
    change = p.patch(cut, dry_run=True)["changes"][0]
    assert change["op"] == "disconnect_net"
    (group,) = slew.affected_net_endpoints(change)
    assert group["net_id"] == key
    assert len(group["endpoints"]) == 3 and not group["retained_abutments"]
    with p.edit() as batch:
        s = batch.circuit(1)
        store = s.component(data["id"])["str"]
        guide = slew.SheetNetOverride(endpoint=store, trunk=slew.via_y(260))
        s.reroute_nets(endpoints=[store], net_overrides=[guide], forbid_dangling=True)
    assert p.check(scope="hierarchy")["summary"] == {"errors": 0, "warnings": 0}
    assert not p.metrics(1)["circuits"][0]["layout"]["dangling_wire_ends"]

    sim = p.simulation
    sim.open()
    out: slew.SignalTarget = {"label": "Data", "port": "data"}
    run = sim.run(1, capture={"window": 4, "watch": ["Clock", out],
                              "edge_summary": True, "include_table": True})
    assert run["fault"] is None
    assert "capture" in run and "edge_summary" in run["capture"]
    edges = run["capture"]["edge_summary"]
    assert "table" in edges and "Data.data:0x0->0x25" in edges["table"]
    print(edges["table"])
    assert sim.memory_read(4, 1, label="Data")["words"] == [37]
    target: slew.Reference = {"id": data["id"]}
    p.render("store.png", focus={"components": [target]}, overlays={"highlight_nets": [end]},
             memory_views=[{"target": target, "address": 0}], zoom=3)
    why = sim.explain(out, bits=[0], detail="summary", history="recent")
    assert "history" in why and any(b["stop"] == "storage" for b in why["boundaries"])
    assert why["history"]["target_transitions"][0]["tick"] == 1
```

The table shows `Data.data` changing from `0x0` to `0x25` at tick 1. The memory read verifies the stored byte. The summary identifies the storage boundary and retains the observed transition. The highlighted net in `store.png` is the rerouted store enable.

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

`batch.operation_for(error)` returns a submitted operation only for `attribution="exact"` and a valid `op_index`. Otherwise it returns `None`. `batch.operations_for(error)` returns deduplicated contributors and any constraint owner in submission order. Inspect `op_indices` and `constraint_op_index` separately to distinguish those roles. A `"joint"` failure has multiple contributors. `"aggregate"` describes a combined failure and `"request"` leaves it unassigned. Check `truncated`, `subjects`, `actual` and `limit` in the [error details](cli.md#interpret-a-patch-failure).

Use `error.route_details()` for routing evidence when present. Depending on phase, inspect `field_path`, `net_index` in request order, `endpoint_index`, `ports`, `blocked_nets`, `leg`, `reason`, sampled `blockers` and search window and pop counts in `search`. A leg destination alone gives no evidence of a collision. These lookups leave the patch unchanged and never retry it.

Pass the tool name positionally to `client.call(tool, /, **arguments)` or `project.call(tool, /, **arguments)`. The latter supplies the session ID. For example, `client.call("component_geometry", wasm=path, tool="keyboard")` passes a plugin selector named `tool`. Use `client.component_catalog()` for built-ins.

Supply named mappings for operations, selectors, prefixes and policies. Omit unset fields in raw requests. Typed methods omit unset optional arguments, including routing and partition thresholds. Raw `None` sends JSON null, rejected except for explicitly nullable fields such as unassigned Splitter bits. See [replies and failures](cli.md#replies-and-failures) and the [stub](https://github.com/Zebraine/slew/blob/main/crates/slew-cli/python/slew.pyi) for exact return fields.
