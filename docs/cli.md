# Headless CLI

[Project README](../README.md) · [Python SDK](python-sdk.md) · [Example walkthrough](../examples/cli/README.md)

Run `slew-cli --help` to discover commands. Append `--help` at any level, for example `slew-cli sim run --help`, for arguments, limits and examples. From an extracted package use `./slew-cli` on Linux or macOS and `.\slew-cli.exe` on Windows. With dependencies cached, build the CLI separately with `cargo build --release --locked --offline -p slew-cli`.

## Choose a command

| Command | Use it to |
| --- | --- |
| `inspect` | Read a file, check electrical diagnostics, list logical nets, measure a component or sheet, or browse component and Wasm catalogs. |
| `sim` | Run a circuit, execute a test or batch, enumerate a truth table or compare two files. Each invocation starts fresh. |
| `render` | Export a native schematic, symbol or live simulation frame as a PNG without a display server. |
| `python` | Create an editor workspace or export the embedded Python SDK and type stubs. |
| `run` | Execute a trusted Python 3.10+ script with the matching SDK and a private local connection. Pass script arguments after `--`. |
| `serve` | Retain unsaved projects, simulation state and checkpoints across newline-delimited JSON requests. |
| `convert` | Write a separate native `.lrs` or supported legacy `.circ` copy. Use `--migrate-legacy` for development-era JSON `.lrs` files. |
| `config` | List portable desktop settings, read preferences or preview and apply edits to a configuration file. |

From the repository or package root, try a counter, then build an inverter in a new workspace.

```sh
slew-cli inspect check examples/cli/counter.lrs
slew-cli inspect metrics examples/cli/counter.lrs --circuit Counter
slew-cli sim run examples/cli/counter.lrs --ticks 6 --watch '[3]'
slew-cli inspect catalog --wasm plugins/course/course.wasm
slew-cli python init demo
slew-cli run demo/circuit.py
```

The counter reaches 3. The starter prints both input/output pairs and saves `demo/inverter.lrs`. See [Python authoring](python-sdk.md) for layout, routing and partition policies, typed results and editor setup. Run only trusted scripts. Python runs with your account’s permissions.

## Measure a component before placement

`slew-cli inspect catalog` lists built-in names, aliases and writable properties. Add `--wasm FILE` for a plugin's tools, including each tool's unrotated manifest `bounds` and `size`.

```sh
slew-cli inspect geometry --kind 'AND Gate' --props '{"inputs":5,"size":"Wide"}' --facing south
slew-cli inspect geometry --wasm plugins/input/input.wasm --tool keyboard --props '{"capacity":"8"}'
slew-cli inspect geometry --project examples/cli/counter.lrs --circuit Counter
```

In `serve`, use `component_catalog` (also available as `project_catalog`) or `plugin_catalog` with `path`. The read-only `component_geometry` request takes exactly one of these argument sets.

| Arguments | What gets measured |
| --- | --- |
| `kind` | Built-in with optional `properties` as for `add_component` |
| `wasm`, `tool` | Module under the host path policy and a tool ID, with optional string-valued `properties` |
| `session`, `circuit` | Current default or custom symbol selected by numeric ID, persistent `agent_id` or exact name |

Specify `facing` once, either as a top-level direction (`east`, `south`, `west`, `north`) or in a rotatable built-in's properties. The result reports `kind`, normalized `facing` (such as `South`), inclusive `bounds` relative to the anchor at `[0,0]`, `size` (maximum minus minimum), `anchor_offset` and `ports`. Add `anchor_offset` to the desired top left to obtain the placement position. Add each port's `offset` to that position to get its world coordinates. Tool results include `plugin` identity. Symbols include `circuit_id` and `circuit_name`.

Each port has an `index`, routing `name`, `bits` (null for inferred width), outward `side` and electrical `role` (`input`, `output` or `bidirectional`). A circuit input Pin drives its local net, so its role is `output`. For placed components in `project_snapshot` and the `add_component` and `add_plugin` changes of `project_patch`, bounds are absolute and ports use absolute `position` in place of `offset`. A dry run returns the same placement data without applying edits. In `project_netlist`, use `routing_port` for connections and `side` for routing. The original `port_name` remains available for display.

`bounds` encloses the body and ports. `label_bounds` estimates an external label with an eight-unit gap, or is `null` for blank labels, Text, Tunnel, Joystick and centered Buttons. `visual_bounds` is the inclusive union of both boxes. `component_geometry` also returns `visual_size` as maximum minus minimum. These estimates use document font size and line lengths. They reserve space above PLA ROM even though the desktop draws its label inside.

## Simulation and combinational checks

`sim run`, `sim test`, live rendering and server sessions use the same Stable simulation as the desktop. Each tick settles the circuit before the next edge. Width errors are reported per net. Feedback that fails to converge stops simulation at the propagation limit.

`sim truth-table` and `sim equiv` use `bitslice64` to check up to 64 input combinations at a time. These checks require acyclic, width-matched combinational logic. Inspect `proof` in an equivalence result to distinguish exhaustive comparison from sampling.

## Desktop tick preferences

`slew-cli config catalog` lists `simulation.tick_hz` as an integer from 0 to 32,768 (default 4). A positive value sets the [desktop automatic clock](desktop.md#controls-and-shortcuts) in Hz. Use `0` for **Unlimited**. The CLI’s `--ticks` option still specifies a count.

Preferences v1–v20 require a positive rate. To set Unlimited in a valid older file, save this patch as `changes.json` and run `slew-cli config patch preferences.json --ops changes.json --apply`. The CLI validates the original file before writing v21.

```json
{"ops":[{"key":"simulation.tick_hz","value":0}]}
```

## Render a PNG

```sh
slew-cli render examples/cli/counter.lrs --ticks 6 --output counter.png
slew-cli render examples/cli/pipeline-interrupt/pipeline-interrupt.lrs --circuit ◆ALU --appearance --theme dark --output alu.png
```

The default is a static view of the main circuit. Select a definition by name or ID with `--circuit`. Add `--simulate` for its initial signals and Wasm displays, or `--ticks N` to simulate through tick N, including zero. A PNG is created atomically in an existing directory. Use `--force` to replace it.

The camera fits the content with `--padding 40` world units on each side. Specify `--width` or `--height` in pixels to derive the other dimension, or set both to center the circuit in a fixed box. `--zoom 150` fixes magnification at 150% and can crop a fixed box. `--scale` sets pixels per logical point (0.25–8, default 1). The limit is 32,768 pixels per side and 33,554,432 pixels total. Use `--no-grid`, `--theme`, `--scheme` and `--language` to customize the view. Document text uses system fonts.

## Host options

Put host options before the command, for example `slew-cli --root . --memory-limit-mib 256 serve --jobs 4`. Session requests cannot change these options.

- `--root DIR` selects an existing directory for relative service paths, including scripts, SDK exports, test files, memory images, PNGs and VCD outputs. Without it, paths start in the working directory. Absolute paths, symlinks and write sidecars are checked against the root. Choose a directory controlled by trusted processes. Python’s own filesystem calls remain unrestricted. Dependencies already recorded in projects retain their project-relative lookup and absolute fallback.
- `--memory-limit-mib N` sets a shared admission budget of 1–16384 MiB, default 512. It estimates runtime, checkpoint, batch, waveform and cache allocations. Actual process memory can differ. For `memory_limit` inspect `error.details.breakdown`, close unused sessions or reduce concurrency.

### Private Wasmtime cache

On Linux, `--wasm-cache DIR` enables cross-process reuse of compiled Wasm modules. Choose a private absolute path without `..`, independent of `--root`. The loader checks ownership, ancestors and permissions (directory `0700`, records `0600`). Cache failures fall back to compilation. The default cache is in memory. The host still checks module identity and saved definitions on every open.

## Replies and failures

Most commands return one protocol 1 envelope. Help and `python sdk` or `python stubs` without `--output` print plain text. File exports report `data.path` and `data.sha256`. Workspace creation reports `data.files` with those fields for each file. A successful `run` includes `data.stdout`, `data.stderr`, truncation flags and `data.exit_code`.

```jsonl
{"protocol":1,"ok":true,"data":{"session_id":"s1","closed":true}}
{"protocol":1,"ok":false,"error":{"code":"unknown_session","message":"Project session is not open in this process.","details":{}}}
```

Check the outer `ok` first. Then inspect `data.ok` for electrical checks, `data.passed` for tests and `data.equivalent` for equivalence. A completed `sim test` with a failing assertion still returns `ok:true` and exits nonzero.

| Common error codes | What to check |
| --- | --- |
| `invalid_json`, `invalid_arguments` | JSON syntax, duplicated keys, unsupported fields or out-of-range policy values |
| `invalid_edit`, `invalid_property`, `invalid_route`, `route_blocked`, `width_mismatch` | Zero-based `error.details.op_index`, catalog schemas, guide coordinates, terminal widths and placement |
| `invalid_settings` | Configuration version, value ranges and unknown fields in the [preferences file](desktop.md#frame-pacing-themes-and-preferences) |
| `conflict`, `path_outside_root`, `partial_project` | Existing target or changed revision, link destinations, import warnings |
| `unknown_session`, `simulation_not_open`, `not_settled` | Session lifetime, active simulation root and pending propagation |
| `plugin_unavailable`, `plugin_error` | Wasm source, tool definition and runtime diagnostics |
| `python_unavailable`, `script_failed`, `script_timeout` | Interpreter selection and captured output under `error.details` |

Branch on stable [error codes](https://github.com/Zebraine/slew/blob/main/crates/slew-cli/src/errors.rs) and display the message for context.

## Declarative tests

Save the following as `counter-test.json` and run `slew-cli sim test counter-test.json`. Paths inside specs start at the host root or working directory. An isolated test leaves interactive state untouched.

```json
{
  "path": "examples/cli/counter.lrs",
  "watch": [3],
  "steps": [
    {"assert": {"target": 3, "op": "eq", "value": 0}},
    {"tick": {"count": 6}},
    {"assert": {"target": 3, "op": "eq", "value": 3}}
  ]
}
```

Each step has one operation. Use `setup` to load RAM, drive inputs or invoke plugin actions before sampling. Use `vcd` with a new `output` path for a waveform. For a batch, replace `steps` with `cases` containing individual named step lists. `sim test suite.json --jobs 4` runs independent cases and returns them in input order. Give every waveform its own output path. See the [typed test and simulation interfaces](https://github.com/Zebraine/slew/blob/main/crates/slew-cli/python/slew.pyi) for step fields and result shapes.

## Stateful JSON protocol

Start `slew-cli serve`. Send one JSON object per line on stdin and read one envelope per line from stdout. Wait for `data.session_id` from the first request, then replace `SESSION` on subsequent lines in the same process.

```jsonl
{"tool":"project_open","arguments":{"path":"examples/cli/counter.lrs"}}
{"tool":"project_snapshot","arguments":{"session":"SESSION"}}
{"tool":"simulation_open","arguments":{"session":"SESSION"}}
{"tool":"simulation_run","arguments":{"session":"SESSION","ticks":6,"watch":[3]}}
{"tool":"project_render","arguments":{"session":"SESSION","output":"frame.png","width":800,"show_grid":false}}
{"tool":"project_close","arguments":{"session":"SESSION"}}
```

If you disable automatic propagation with `simulation_set_enabled`, use `simulation_settle` to finish pending input changes before ticking. For a closer look, `simulation_step` processes one pending Stable batch and returns `state.pending_count`.

The default server is sequential. With `serve --jobs N` (1–64), independent sessions can run concurrently. Commands in a session and all replies retain input order. EOF drains pending work. Close unused projects and forks to stay within 64 open sessions.

For a new native project, use `project_create` with a `path` ending in `.lrs` and optional `main` and `id_seed`. The parent directory must exist. For reproducible document IDs, keep the seed, main name, edit order and plugin definitions fixed. The initial definition has numeric ID 1. Snapshot numeric IDs are session-local. Use `agent_id` for persistent references.

Submit edits as `project_patch` with `session`, `ops` and `dry_run`. An operation can bind a temporary alias for later operations in the same patch. Errors discard the whole patch. A committed change invalidates the interactive simulation and checkpoints. Use `project_check`, `project_netlist` and `project_metrics` on unsaved edits. The [SDK guide](python-sdk.md) shows how to compose one patch across multiple sheets.

`project_render` uses the in-memory native document. It accepts the [Python render options](python-sdk.md#render-a-png) as named JSON fields, including `zoom` as a factor, `viewport` as `[x,y,width,height]` and `instance_path` as an array. An open simulation is included by default. Rendering does not advance the clock.

Call `project_save` explicitly before closing. First publication requires a new destination unless you supply its existing `expected_sha256`. Later saves check the previous disk revision and keep a `.bak` by default. A persistent `.lock` sidecar coordinates writers. `project_convert` writes a separate copy and keeps the current binding. Partial imports are read-only. Use native `.lrs` for new work.

### Inspect a symbol before placement

Each circuit in `project_snapshot` includes its own `label` (`text`, `up`, `font`, RGB `color`), anchor-relative `interface_bounds` and `interface_size` (maximum minus minimum). These match `appearance.bounds` and `appearance.size` even without a parent instance. The existing `custom_appearance` and `interface_ports` remain available.

`appearance` reports `custom`, `anchor`, `facing`, `shape_count` and `ports` in interface order. Each port adds its drawing `position` and nearest `side` to the existing Pin fields. Default positions start at the top left (`offset` minus the minimum bound). Custom positions use the original drawing coordinates. Only rectangular packages provide optional dimensions and styling.

For the [SDK guide's Buffer](python-sdk.md#author-several-sheets-in-one-patch), keep each old binding by Pin ID and let `set_appearance` choose a free slot for the new Pin. This example assumes an open `project`.

```python
from slew import AppearancePort

circuit = next(c for c in project.snapshot()["circuits"] if c["name"] == "Buffer")
box = circuit["appearance"]
assert "width" in box and "height" in box
with project.edit() as batch:
    child = batch.circuit(circuit["id"])
    child.add("Pin", (0, 240), label="Extra")
    child.set_appearance(
        width=box["width"], height=box["height"], title=box.get("title", ""),
        fill=box.get("fill"), stroke=box.get("stroke"), pin_labels=box.get("pin_labels"),
        ports=[AppearancePort(child.component(p["pin"]), position=p["position"])
               for p in box["ports"]],
    )
```

### Inspect layout

`inspect metrics` and `project_metrics` return a sorted `layout` report for each selected definition. IDs refer to that sheet's snapshot. Findings are advisory and leave `project_check` unchanged.

| List | What to inspect |
| --- | --- |
| `overlapping_components` | IDs `a`, `b` and the positive-area intersection `bounds`. Shared edges are allowed. |
| `wire_body_collisions` | `wire_id`, `from`, `to` and the unrelated `component_id` whose interior the segment enters. Wires ending at the component's own ports are excluded. |
| `dangling_wire_ends` | `wire_id` and endpoint `point` touching no port or other wire. |
| `unconnected_ports` | `component_id`, `port_index`, `port_name`, `role`, `side` and `position` of a port touching no wire or other port. |
| `crossing_points` | `point` and the two segment IDs in `wires` at an orthogonal crossing of different nets. Its count equals `wire_crossings`. |

The first two checks use body and port bounds, excluding Text and external labels. Wire interiors count as contacts for ends and ports. `totals` sums the first four lists by name and keeps `wire_crossings` for the fifth. After fixing overlaps and dangling ends, use crossing coordinates to choose a clear corridor for `waypoints` or a shared `trunk`.

### Guide a wire

Use `waypoints` for an ordered path between two ports or `trunk` for a shared wire with 2–64 endpoints. Set the guide on `connect_ports`, `connect_net` or an individual net in `route_nets`. These examples assume earlier operations created the aliases.

```jsonl
{"op":"connect_ports","circuit":1,"from":{"alias":"a","port":0},"to":{"alias":"b","port":0},"waypoints":[{"x":80},{"y":120},[200,160]],"route_mode":"direct","corner":"hv"}
{"op":"connect_net","circuit":1,"endpoints":[{"alias":"clk","port":"out"},{"alias":"r0","port":"clk"},{"alias":"r1","port":"clk"}],"trunk":{"y":40}}
{"op":"route_nets","circuit":1,"nets":[{"endpoints":[{"alias":"src","port":0},{"alias":"d0","port":0},{"alias":"d1","port":0}],"trunk":{"x":300}},{"endpoints":[{"alias":"c","port":0},{"alias":"d","port":0}]}]}
```

- All coordinates must be multiples of 10 within ±1,000,000. A `trunk` of `{"x":300}` runs vertically and `{"y":40}` runs horizontally. The spine spans the outermost taps. An explicit polyline such as `"trunk":[[80,40],[80,160],[200,160]]` keeps both ends and takes 2–32 points with at least two distinct locations. Taps target the nearest point along the routed spine.
- `waypoints` accepts up to 32 exact points `[x,y]`, vertical corridors `{"x":80}` or horizontal corridors `{"y":120}`. Each corridor runs to the next point, perpendicular corridor or destination. Separate parallel corridors with a point or a perpendicular corridor. Omit `waypoints` when using a trunk.
- `route_mode` defaults to `guided`. A* visits the resolved points in order. `corner` defaults to `auto`, while `hv` and `vh` favor horizontal and vertical starts respectively. In `direct` mode each leg runs straight or uses one elbow in the specified order. `auto` tries horizontal first, then vertical first if blocked.
- Guided taps and corridor segments start straight and can detour around obstacles. Direct routing rejects a blocked segment. Guides require wires and exclude `style:"tunnel"` and `tunnel_name`. Guided nets are planned first and stay fixed during batch retries. A blocked guide fails even with tunnel fallback enabled.
- Invalid trunks return `invalid_edit`. For this error, `invalid_route` and `route_blocked`, inspect `error.details` for `op_index`, `circuit`, resolved `ports` and, when applicable, `conflict_point`, `waypoint_index` and `net_index`. Indices are zero-based. For polylines, `waypoint_index` identifies the affected trunk point.

The [Python SDK](python-sdk.md) provides `via_x` and `via_y` for corridors. Its `add_wire` and `add_polyline` helpers emit raw `add_wire` edits without routing checks.
