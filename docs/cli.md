# Headless CLI

[Project README](../README.md) · [Python SDK](python-sdk.md) · [Example walkthrough](../examples/README.md)

Run `slew-cli --help` to discover commands. Append `--help` at any level, for example `slew-cli sim run --help`, for arguments, limits and examples. From an extracted package use `./slew-cli` on Linux or macOS and `.\slew-cli.exe` on Windows. With dependencies cached, build the CLI separately with `cargo build --release --locked --offline -p slew-cli`.

## Choose a command

The ten command groups share the same [host options](#host-options).

| Command | Use it to |
| --- | --- |
| `inspect` | Read a file, check electrical diagnostics, list logical nets, measure a component or sheet, or browse component and Wasm catalogs. |
| `sim` | Run a circuit, execute a test or batch, enumerate a truth table or compare two files. Each invocation starts fresh. |
| `library` | Browse local libraries, manage [plugin repositories](#fetch-plugins-explicitly) and install or verify ABI 5 plugins. |
| `bundle` | Export, inspect or import a portable `.lrsb` project with its dependencies. |
| `render` | Export a native schematic, symbol or live simulation frame as a PNG without a display server. |
| `python` | Create a workspace, export the SDK and type stubs, or list methods and stub line numbers with [`python api-index`](python-sdk.md#start-with-a-working-circuit). |
| `run` | Execute a trusted Python 3.10+ script with the matching SDK and a private local connection. Pass script arguments after `--`. |
| `serve` | Retain unsaved projects, simulation state and checkpoints across newline-delimited JSON requests. |
| `convert` | Copy a binary `.lrs` project to a separate `.lrs` path and rebase its dependencies. Use `--migrate-legacy` only for [v0 native JSON](formats.md#saving-recovery-and-conversion). |
| `config` | List desktop settings, read preferences or preview and apply edits to a configuration file. |

Release packages include the official modules. In a source checkout, run `slew-cli library sync --lockfile plugins.lock.json` from the repository root before using the plugin examples. See [Sync an official release](#sync-an-official-release) for offline verification.

From the repository or package root, try a counter, then build an inverter in a new workspace.

```sh
slew-cli inspect check examples/counter.lrs
slew-cli inspect metrics examples/counter.lrs --circuit Counter
slew-cli sim run examples/counter.lrs --ticks 6 --watch '[3]'
slew-cli inspect catalog --wasm plugins/course/course.wasm
slew-cli python init demo
slew-cli run demo/circuit.py
```

The counter reaches 3. The starter prints both input/output pairs and saves `demo/inverter.lrs`. See [Python authoring](python-sdk.md) for layout, routing and partition policies, typed results and editor setup. Run only trusted scripts. Python runs with your account’s permissions.

## Install libraries and transfer projects

Use `--library-config FILE` to enable the `libraries/` store beside a trusted preferences file. For an isolated store, create a fresh directory with a `preferences.json` containing `{"version":23}`. The [SDK example](python-sdk.md#reuse-a-circuit-library) creates `cells.lrs` and `board.lrs`. Supply your own module path for the plugin install example.

```sh
slew-cli --library-config preferences.json library paths
slew-cli --library-config preferences.json library install cells.lrs
slew-cli --library-config preferences.json library list --kind circuit
slew-cli library install plugins/input/input.wasm --store shared
slew-cli bundle export board.lrs --output transfer.lrsb --include-library-sources
slew-cli bundle inspect transfer.lrsb
slew-cli bundle import transfer.lrsb --output local
slew-cli --library-config preferences.json bundle import transfer.lrsb --output global --dependencies global --project-name copy.lrs
slew-cli library remove input.wasm --store shared
```

`library list` returns `libraries` in search order and per-file `errors`. Omit `--kind` for both types. Circuit entries list public definitions, Pin counts and plugin requirements. Plugin entries list validated tool IDs. Installation validates one file at a time. Install required modules separately. Removal accepts a regular filename without directory components.

A [portable bundle](formats.md#portable-bundles) contains embedded definitions and all required Wasm modules. Include original circuit library files only when they are available, match their saved hashes and use portable dependency hints. Inspection checks the 64 MiB limit, digests, native documents, ABI 5 and saved tools without installing anything. Import stages files before publishing the project.

- `--dependencies local` (default) puts dependencies in `plugins/` and `libraries/` beside the project. `--dependencies global` installs them in the selected store. Use `--project-name NAME.lrs` to change the imported filename.
- `--store DIR` selects the store for one install, removal or global import. Keep that store searchable on reopen. Removing a file from it affects all projects that use that file.
- Store writes and user-selected paths obey `--root`. Bundle export checks dependency reads against this boundary too. Use `--force` on install, export or import only to replace conflicting files.

## Fetch plugins explicitly

Only `library remote`, `library pull` and `library sync` can fetch repository data. Opening, resolving, inspecting, rendering and simulating projects stay offline. The Protocol 2 service (`serve`) has no repository download tools. Saving a reference never triggers a download.

The following commands print text by default. Add `--json` to get a [Protocol 2 envelope](#replies-and-failures). Errors return a JSON error and a nonzero exit status. Replace the example repository, tag, ID and version with values from a trusted publisher.

### Save repository references

```sh
slew-cli library repo add owner/repo --library-config preferences.json
slew-cli library repo add owner/repo@v1.0.0 --library-config preferences.json
slew-cli library repo list --library-config preferences.json --json
slew-cli library repo remove owner/repo --library-config preferences.json
```

Each operation requires an explicit preferences file. Use the [isolated settings file](#install-libraries-and-transfer-projects) above to start from defaults. A reference can be `owner/repo` for the latest GitHub release, `owner/repo@tag` for a specific release, or a direct HTTPS manifest URL. GitHub references select the release asset `slew-plugins.json`.

The result lists `repositories` in order with each original `reference` and normalized `url`. Adding an equivalent URL preserves the first spelling and returns `changed: false`. Removing a missing source fails. Updates atomically save up to 16 distinct sources in `libraries.repositories` in preferences v23 and preserve existing directories and other settings. Repository operations never select a desktop preferences file implicitly.

### Inspect a manifest and install modules

```sh
slew-cli library remote owner/repo@v1.0.0 --query input --json
slew-cli library pull owner/repo@v1.0.0 --id org.slew.input --version 1.0.0 --store shared
slew-cli library pull owner/repo@v1.0.0 --all --user-store --library-config preferences.json --json
slew-cli library remote file:///tmp/repo/slew-plugins.json --allow-local
```

Supply the reference directly even if you have saved it. HTTPS is the default. For local testing, `--allow-local` also permits HTTP on literal `127.0.0.1` and absolute `file://` manifests with assets confined to the manifest directory. These local references cannot be saved by `repo add`. HTTPS redirects and assets cannot switch to local access.

- `remote` reads the manifest only. Search with `--query TEXT` for a case-insensitive substring of the ID, base or localized name, filename or version. The result includes the final `source` URL and `entries` with `kind`, `id`, `version`, `name`, `abi`, `filename`, `sha256`, byte `size` and `compatible`. An incompatible entry has a `reason` with `kind: "requires_abi"` and `abi`, or `kind: "requires_slew"` and `version`.
- `pull` requires an exact case-sensitive `--id` and `--version` pair or `--all` for every compatible Wasm entry. An empty selection fails. Choose `--store DIR` or `--user-store`. The latter uses the sibling `libraries/` of an explicit `--library-config` file, otherwise the platform user configuration directory’s `slew/libraries/` without reading preferences.
- Each module must match the expected size and SHA-256, pass import-free Wasm validation and describe the expected identity through the ABI 5 host. The digest is only as trustworthy as the selected manifest. Publication is atomic per module under the store lock. `installed` reports the ID, version, path, SHA-256 and `changed` for each file. Identical bytes are reused. A conflict or failed verification stops the pull and preserves existing files. Earlier successful installations remain in place and appear in `error.details.installed`. No project is edited.

### Sync an official release

```sh
slew-cli library sync --lockfile plugins.lock.json --json
slew-cli library sync --lockfile plugins.lock.json --root stage
slew-cli library sync --lockfile plugins.lock.json --root stage --verify-only --json
```

Use a reviewed schema-1 lockfile for the seven official modules. The `--root` after `sync` sets the staging directory and defaults to the lockfile’s parent. A separate `--root` before `library` still confines caller-supplied paths. Sync rechecks every module, reuses verified files and atomically repairs missing or changed files at the locked paths. Results include `repository`, `tag`, `reused`, `downloaded` and `entries`.

`--verify-only` performs the same checks offline, writes nothing and fails for missing, altered or invalid modules. Local test locks require `--allow-local` even for offline verification. File assets for these locks must stay inside the staging root.

For release builds, pass the same `--plugins-lock FILE` to `.github/scripts/package.py` and `.github/scripts/test_package.py` to check the staged and extracted module paths, sizes, digests and CLI catalog identities. The packager reads the plugin tree beside the lockfile unless all seven `--plugin NAME=PATH` inputs are provided.

## Measure a component before placement

`slew-cli inspect catalog` lists built-in names, aliases and writable properties. Use `--kind NAME` for a single case-insensitive name or alias. An unknown kind returns `invalid_argument`. Add `--compact` to omit the generic `font`, `color` and `label` schemas and include each remaining property's `default`. For a plugin, use `--wasm FILE` alone to see the verified `abi`, `id`, `version`, `name` and tools with unrotated manifest `bounds` and `size`.

Compare the two RAM configurations with separate read and write ports, then check the Register's control pins.

```sh
slew-cli inspect catalog --kind RAM --compact
slew-cli inspect geometry --kind RAM --props '{"interface":"separate","simple":true}'
slew-cli inspect geometry --kind RAM --props '{"interface":"separate","simple":false,"select_high":true}'
slew-cli inspect geometry --kind Register --props '{"trigger":"rising","select_high":true}'
```

The equivalent catalog request in `serve` is `{"protocol":2,"tool":"component_catalog","arguments":{"kind":"RAM","compact":true}}`. Read `kinds[0].behavior` for control semantics. `ports` describes the default geometry. Each `conditional_ports` entry lists terminal names in index order for the property overrides in `when`. Use `component_geometry` for actual offsets and widths after configuring the component.

- With `interface:"separate"` and `simple:true`, RAM exposes only `data`, `addr`, `in` and `clk`. Every rising edge stores the input. Set `simple:false` to add `sel`, `str` and `clr`. With `select_high:true`, drive `sel=1`, `clr=0`, `addr=4`, `in=37` and `str=1`. Raise `clk` from 0 to 1 to store 37. Lower `clk`, set `str=0`, change `in` and raise `clk` again. The asynchronous read at address 4 still returns 37. Raising `clr` clears all words. The combined data interfaces are `shared_sync` (default) and `shared_async`. Both use `ld` for read/write direction.
- Register with `trigger:"rising"` and `select_high:true` captures known `d` on a 0 to 1 clock transition with `sel=en=1` and `pre=clr=0`. Hold with `en=0`. While selected, `pre=1` sets all bits and `clr=1` clears them with priority. Deselect to release `q` and hold state. Register, ROM and RAM default to active-low select.
- For arithmetic, inspect `behavior` for the signedness, fill and carry rules of Adder, Subtractor, Multiplier, Divider, Shifter and Comparator. Multiplier adds a full-width `cin` and emits the upper product word on `high`. Divider concatenates `upper` and `a`. At width 32 the dividend is signed 64-bit. Dividing by zero uses a divisor of one and leaves `rem` at zero.

Run the [Register and RAM checks](python-sdk.md#test-register-and-ram-controls) to verify each level independently. For a bus, the [18-bit instruction round trip](python-sdk.md#split-and-recombine-an-instruction) shows how to connect the named branches to a west-facing Splitter.

Other geometry queries can use the same command.

```sh
slew-cli inspect geometry --kind 'AND Gate' --props '{"inputs":5,"size":"Wide"}' --facing south
slew-cli inspect geometry --kind Text --props '{"text":"Status\nBus A"}' --labels measured
slew-cli inspect geometry --wasm plugins/input/input.wasm --tool keyboard --props '{"capacity":"8"}'
slew-cli inspect geometry --project examples/counter.lrs --circuit Counter
```

To read a module, run `slew-cli inspect catalog --wasm plugins/lumen-io/lumen-io.wasm`. In `serve`, call `component_catalog` with `wasm` alone or `plugin_catalog` with `path`. The optional ABI 5 catalog extension adds `summary`, `reset_behavior`, `address_unit` and `registers` to documented tools. Each register gives its offset, name, access (`r`, `w` or `rw`), description and optional side effects and example. Documented `actions` keep their manifest fields and add `action_id`, `description`, `validator` and `example`. Absent or unknown extensions leave the base catalog intact. Invalid version 1 metadata fails loading.

The read-only `component_geometry` request takes exactly one of these argument sets.

| Arguments | What gets measured |
| --- | --- |
| `kind` | Built-in with optional `properties` as for `add_component` |
| `wasm`, `tool` | Module under the host path policy and a tool ID, with optional string-valued `properties` |
| `session`, `circuit` | Current default or custom symbol selected by numeric ID, persistent `agent_id` or exact name |

Specify `facing` once, either as a top-level direction (`east`, `south`, `west`, `north`) or in a rotatable built-in's properties. The result reports `kind`, lowercase `facing`, inclusive `bounds` relative to the anchor at `[0,0]`, `size` (maximum minus minimum), `anchor_offset` and `ports`. Add `anchor_offset` to the desired top left to obtain the placement position. Add each port's `offset` to that position to get its world coordinates. Tool results include `plugin` identity. Symbols include `circuit_id` and `circuit_name`.

Each port has an `index`, routing `name`, `bits` (null for inferred width), outward `side` and electrical `role` (`input`, `output` or `bidirectional`). A circuit input Pin drives its local net, so its role is `output`. For placed components in `project_snapshot` and the `add_component` and `add_plugin` changes of `project_patch`, bounds are absolute and ports use absolute `position` in place of `offset`. Use lowercase `facing` directly in later requests. Geometry in a change describes that operation, even when a later move or layout changes the same component. A dry run returns the same placement data without applying edits. In `project_netlist`, use `routing_port` for connections and `side` for routing. The original `port_name` remains available for display.

`bounds` encloses the body and ports. All three selectors accept `labels` (`--labels` in the shell). The default `estimated` returns `label_source:"core_estimate"`. It reserves space for an external label using the document font size, line lengths and an eight-unit gap. This estimate includes space above PLA ROM. It returns `label_bounds:null` for blank labels, Text, Tunnel, Joystick and centered Buttons.

Choose `measured` for `label_source:"renderer_measured"`. The renderer uses host fonts to measure the [same document labels as metrics](#inspect-layout) at anchor `[0,0]`. Here `label_bounds` encloses all their ink, including Text, internal labels and width captions, or is null when there is no ink. Translate both corners by the placement position. In either mode `visual_bounds` combines the label box with the unchanged body and ports, and `visual_size` is maximum minus minimum. Snapshots and placement changes retain their deterministic estimates.

### Compare orientations before routing

A Splitter accepts `appearance` (`left`, `right`, `center` or `legacy`) and `bit_order` (`ascending` or `descending`) in `add_component`, `update_component` and geometry requests. The catalog lists both. Changing only facing or appearance preserves all bit assignments. Setting `bit_order` redistributes the complete bus, even if the order already matches. The first branches receive any extra bits. Descending reverses the resulting combined-bit mapping. Alternatively, supply `mapping` with one zero-based branch or null per source bit. Specifying both in one edit returns `invalid_property`. Snapshots report both the saved distribution preference and the actual mapping. Use the mapping alone when recreating sparse assignments.

```sh
slew-cli inspect geometry --kind Splitter --facing north --labels measured \
  --props '{"input_bits":32,"fanout":8,"appearance":"center","bit_order":"ascending"}'
slew-cli inspect geometry --kind Multiplexer --variants \
  --peers '[{"port":0,"target":[80,0]},{"port":1,"target":[-100,-20]}]'
slew-cli inspect geometry --kind Pin --variants --locks '["facing"]' --props '{"label":"Reset"}'
```

`component_geometry` reports Splitter ports in electrical index order. Index 0 is the combined port. Each entry includes its physical `offset`, `side`, `bits` and ascending `source_bits`. Subcircuit ports include the local definition Pin ID in `pin`. Splitter and Frame previews also expose `captions` separately from document `visual_bounds`. Each uses the static inspection fields relative to the anchor, including rounded `bounds` and measured `ink_bounds` when requested. North and south Splitters number the spaces beside the stubs and place the ranges beyond the vertical lanes. East and west ranges face outward.

`geometry_variants` accepts the same selectors as `component_geometry` plus optional `locks` and `peers`. The shell equivalent is `inspect geometry --variants`. The first of at most 40 `variants` has `current:true`. Lock a supported field from `facing`, `appearance`, `label_facing` and `top_right` to preserve its configured value. Unlocked directions try all four sides. Plexer control-side changes retain the truth input indices. Pin entries flag `label_opposite_escape`. These previews never choose a placement automatically.

```jsonl
{"protocol":2,"tool":"geometry_variants","arguments":{"kind":"Splitter","properties":{"input_bits":6,"fanout":2,"mapping":[0,1,null,1,0,0]},"locks":["appearance"],"peers":[{"port":0,"target":[-80,0]},{"port":1,"target":[80,-20]},{"port":2,"target":[80,10]}]}}
```

Supply up to 128 peer records using existing port indices and target offsets relative to the anchor. Include combined, data, select, enable and output peers when connected. `peer_distance` sums Manhattan distances. `ordering_inversions` counts pairs in reverse order along the axis with the larger terminal separation, using y for ties. Use these estimates to shortlist candidates. For each finalist, preview the actual routing with [project_plan](#review-a-proposal-before-routing) and compare full-sheet measured static and document metrics under the same revision guard. The SDK provides [compare_plans](python-sdk.md#compare-routed-orientations) for this step.

### Annotate a region with Frame

`Frame` is a Base annotation with no ports or rotation. Its top-left corner is the placement anchor. Run `slew-cli inspect catalog --kind Frame` for all six properties or try a geometry preview.

```sh
slew-cli inspect geometry --kind Frame --props '{"width":320,"height":180,"label":"Decode","color":"#1758CB80"}'
```

The preview returns `bounds:[[0,0],[320,180]]`, `ports:[]`, `annotation:true` and `opaque:false`. This last flag means the rectangle allows routing through it, regardless of fill. A placed Frame at `[x,y]` has bounds `[[x,y],[x+width,y+height]]`. Use the 10-unit placement grid and keep both corners within ±1,000,000 on each axis. A nonempty title appears above the top-left corner and contributes to `visual_bounds`.

| Property | Accepted values | Default |
| --- | --- | --- |
| `label` | Title string up to 65,536 UTF-8 bytes | Empty |
| `width`, `height` | Integers from 20 to 10,000 world units | 200 × 140 |
| `fill_alpha` | Integer byte from 0 (outline only) to 255 (full color opacity) | 41 |
| `color` | RGB or RGBA byte array, `#RRGGBB` or `#RRGGBBAA`. Missing alpha means 255. | `[23,88,203,255]` |
| `font` | Any subset of `family`, integer `size` from 1 to 255, and booleans `bold` and `italic` | Dialog 12 regular |

In a native session, add a Frame with `project_patch`. Use `update_component` to edit individual properties and `move_component` or `remove_component` to change the annotation without changing the wires.

```json
{"protocol":2,"tool":"project_patch","arguments":{"session":"SESSION","ops":[{"op":"add_component","kind":"Frame","circuit":1,"position":[40,60],"properties":{"label":"Decode","width":320,"height":180,"color":"#1758CB80","fill_alpha":41,"font":{"bold":true}}}]}}
```

`project_render` draws the rectangle and title badge behind wires and components. Fill opacity multiplies the color alpha by `fill_alpha / 255`. A full `project_snapshot` returns the six fields above with four color channels. `inspect file` shows the [native v3](formats.md#native-projects) representation with `properties.frame`, RGB `color` and separate `color_alpha`. See also the [Python helper](python-sdk.md#add-a-frame).

### Inspect native v4 devices

Use the catalog name or the alias in parentheses with `add_component`, `component_geometry` and `geometry_variants`. These commands show the actual terminals and bounds before placement.

```sh
slew-cli inspect geometry --kind BitSlice --props '{"input_bits":32,"lsb":8,"bits":8}'
slew-cli inspect geometry --kind ReductionGate --props '{"bits":8,"op":"xor"}'
slew-cli inspect geometry --kind ResetPulse --props '{"ticks":2,"active_high":true}'
slew-cli inspect geometry --kind LedBar --props '{"bits":8,"bit_order":"lsb_first"}'
slew-cli inspect geometry --kind 'Hex Display' --props '{"digits":8,"show_dp":false}'
slew-cli inspect geometry --kind Breakpoint --props '{"mode":"assert_equal","bits":8}'
slew-cli inspect geometry --kind Callout --props '{"label":"Data","dx":-60,"dy":30,"elbow":"hv"}'
```

| Component | Properties and terminals |
| --- | --- |
| Bit Slice (`BitSlice`) | `in` has `input_bits` bits. `out` copies `bits` bits from zero-based `lsb`, preserving X and E. Both widths are 1–32 and `lsb + bits <= input_bits`. |
| Reduction Gate (`ReductionGate`) | Reduce a 1–32 bit `in` bus to one `out` bit. Choose `and`, `or`, `nand`, `nor`, `xor` or `xnor` for `op`. XOR tests odd parity. |
| Reset Pulse (`ResetPulse`) | One `out` bit stays active for `ticks` (1–65,535, default 2). Set `active_high:false` for an active low pulse. |
| LED Bar (`LedBar`) | `in` accepts 2–32 bits. Choose `msb_first` or `lsb_first` for `bit_order`. Set polarity with `active_high`. Both displays accept RGBA byte arrays for `on_color`, `off_color` and `background`. |
| Hex Digit Display (`HexDisplay`, `Hex Display`) | `digits` (1–8) sets the input width to four times the digit count and defaults `show_dp` to true only for one digit. An explicit `show_dp` wins. The single digit with dot keeps `in` and `dp`. Other configurations use `value` and optional `dp` (one bit per digit). Both `in` and `value` address port 0. |
| Breakpoint | `mode:"trigger"` watches `trigger` with the configured `active_high`. `mode:"assert_equal"` compares `actual` and `expected` (1–32 bits) including X and E. Only a connected low `enable` disables comparison. Both modes accept `enabled`, `label` and `message`. |
| Callout | No ports or routing obstacle. `dx` and `dy` specify a nonzero vector from the label, each within ±10,000. Keep both ends within ±1,000,000 on each axis. Choose `straight`, `hv` or `vh` for `elbow` and `end`, `both` or `none` for `arrow`. Use Frame color syntax. |

Callouts can move across wires in `reroute_nets.moves`. Explicit extraction reports `annotation_in_child`. The [Python example](python-sdk.md#build-and-run-a-board-with-breakpoints) creates a complete board.

## Simulation and combinational checks

`sim run`, `sim test`, live rendering and server sessions use the same Stable simulation as the desktop. Each tick settles the circuit before the next edge. Width errors are reported per net. Feedback that fails to converge stops simulation at the propagation limit.

`sim truth-table` and `sim equivalence` (also `sim equiv`) check up to 64 input combinations at a time with `bitslice64`. Both tools compile acyclic, width-matched combinational definitions directly from the document. They neither read nor change live inputs, clocks, checkpoints or history. Start with [a plan](#filter-rows-and-compare-interfaces) to see the cost and pin choices before running a sweep.

### Stop at a breakpoint and re-arm a pulse

Run the [instruments.py example](python-sdk.md#build-and-run-a-board-with-breakpoints) first. The first command stops when Boot releases on tick 2. The second opens a fresh board, advances four ticks ignoring breakpoints, triggers Boot and reports two ticks remaining.

```sh
slew-cli sim run instruments.lrs --ticks 10
slew-cli sim inspect instruments.lrs --ticks 4 --trigger-reset-pulse '"Boot"'
```

Use `serve` to continue in one session. After opening the board and simulation, replace `SESSION` with its session ID.

```jsonl
{"protocol":2,"tool":"simulation_run","arguments":{"session":"SESSION","ticks":10}}
{"protocol":2,"tool":"simulation_tick","arguments":{"session":"SESSION"}}
{"protocol":2,"tool":"simulation_trigger_reset_pulse","arguments":{"session":"SESSION","target":{"label":"Boot"}}}
{"protocol":2,"tool":"simulation_state","arguments":{"session":"SESSION","watch":[{"label":"Boot","port":"out"}]}}
```

A new settled hit stops a live run before the next edge, even at tick zero or while waiting for a required predicate. The successful reply includes these fields.

```json
{"stop_reason":"breakpoint","ticks_advanced":2,"fault":null,"breakpoint_hits":[{"instance_path":[],"component":8,"label":"Ready","message":"Reset released","mode":"trigger","actual":{"bits":1,"binary":"0","number":0},"expected":{"bits":1,"binary":"0","number":0},"hit_count":1}]}
```

Hits cover the whole hierarchy. `instance_path` contains numeric instance IDs from the root. For a trigger, `expected` is its active bit. A step, settle, tick or other control returns the new `breakpoint_hits` once. State and render reads never consume hits. `active_breakpoints` lists the selected instance's active component IDs, and `reset_pulse_remaining` maps its decimal ID strings to counts. Continuing past a held level produces no repeat until the condition clears and fires again. Reset reloads the pulses and clears hit counts.

Trigger a child pulse with `"target":{"path":["Unit"],"label":"Boot"}`. The action settles its drive and returns the selected instance's state. Use `--ignore-breakpoints` or `"stop_on_breakpoint":false` to run to the normal tick or predicate limit. Isolated tests and batch cases also ignore stops and accept `{"trigger_reset_pulse":{"target":"Boot"}}` in setup or steps.

### Scope observations and read Stable progress

`simulation_state`, `simulation_run`, `simulation_step` and `simulation_settle` accept an instance `path` (up to 32 IDs, persistent IDs or names, relative to the simulation root) and an optional `observe` object. For example, after opening a simulation with an instance named U, these requests read the current subtree, then execute a single pending batch.

```jsonl
{"protocol":2,"tool":"simulation_state","arguments":{"session":"SESSION","path":["U"],"observe":{"issues":["x","e","width_mismatch"],"scope":"subtree","limit":100}}}
{"protocol":2,"tool":"simulation_step","arguments":{"session":"SESSION","path":["U"],"observe":{"issues":["e"]},"report":true}}
```

- Supply a nonempty subset of `x`, `e`, `width_mismatch`. Scope defaults to `circuit` for just the selected instance. `subtree` includes descendants. Observation reads the current values without settling or ticking. A pending snapshot can change on the next batch.
- Each `issues[]` record identifies the `issue`, numeric instance `path`, definition `circuit`, local `net`, `component`, `port`, `driver` (nullable), `resolved` signal, LSB-based `bit_indices`, `tick`, `step` and `pending`. Width conflicts are classified separately even when they produce X. A watch list retains its order, duplicates and unchanged values.
- Each `observation` page reports `limit` (1–4096, default 100), `returned` and `truncated`. For a truncated live page, copy the opaque `next_cursor` into `observe.cursor` on **`simulation_state` only**. The final page omits `next_cursor`. Page size and watches may change. The session, runtime generation, root, resolved instance path, scope, set of issues, ticks, steps and pending count must match. Filter order and repetition have no effect.
- A changed input or plugin action, RAM write, pause or resume, propagation, clock advance, reset, restore or runtime replacement invalidates previous pages. A restore invalidates them even when the counters are identical. A rejected memory allocation rolls the generation back with the state. Malformed, stale and mismatched cursors, continuation on a command and the old `offset` field return `invalid_arguments`.
- For `simulation_run`, `include_state:true` defaults to `state_scope:"selected"`. The nested `state` follows `path`. To include the root while observing the child, use `sim run FILE.lrs --path '["U"]' --observe '{"issues":["e"]}' --include-state --state-scope root`. Supplying `state_scope` without `include_state:true` is invalid.

Full and compact states, control results, runs, RAM writes and checkpoint metadata use `fault` throughout. A healthy boundary returns `fault:null`. A fault gives a numeric instance `path`, `message` and `reason` of `topology`, `hierarchy_requires_project`, `invalid_project`, `plugin` or `propagation_limit`. The host omits `component` when the engine has no component ID. A topology fault includes `topology.reason`, for example `width_mismatch` or `feedback`. Stable currently supplies no port index on this fault. Runtime tool errors carry the same `fault` and `report` in `error.details`.

Before `simulation_plugin_action` invokes Wasm, the host applies the tool's declared validator. Invalid input such as `keys_hex` with `argument:"zz"` on the bundled external keyboard returns `invalid_argument` with `field_path:"argument"` and leaves simulation unchanged. Both action and `simulation_reset` replies include `enabled`, `fault`, `pending_count` and `settled` at the top level.

A runtime `plugin_error` pauses simulation. Read these four fields in `error.details` and follow `recovery_hints`. Restore a healthy checkpoint (`restore_checkpoint`) or reset and inspect the result (`reset_then_settle_or_enable`). Reset can clear the fault while `enabled` remains false. Settle pending work or enable simulation to continue. Plugin faults omit the full state by default. Request `include_state:true` on a run when needed.

Use `report:true` on open, state, controls, RAM writes, checkpoint, restore, test or batch. Runs, observations and faulted results always include `report`. It records `batches`, `evaluations`, `instances`, `inlined_instances`, `compiled_nodes`, `folded_nodes`, `state_samples`, `sampled_components`, `evaluated_plugins`, `sampled_plugins`, `evaluated_memories`, `pending_count`, `pending`, `settled` and `limited`. A read returns retained counters. A step or settle with no work reports zero batches. A checkpoint saves the counters with the fault and state.

Open, tick, reset, input, plugin and enable controls observe the root. RAM writes observe the target instance. An isolated test observes its own root. A batch applies `observe` and `report` to each case unless overridden there. A private runtime is discarded after its result, so truncated test observations have no continuation cursor. Increase `limit` within the page budget to inspect more issues.

### Capture recent committed history

Use `capture` on `simulation_open`, `simulation_run`, `simulation_test` or `simulation_batch`. Supplying a configuration starts a new window at the current boundary. Omission keeps the existing recorder, if any. A fresh runtime has none. A batch uses the supplied defaults unless a case provides its own configuration. A checkpoint seed can supply an existing window.

```sh
slew-cli sim run examples/counter.lrs --ticks 6 --capture '{"window":4,"watch":[3,{"id":2,"port":"q"}]}'
```

```jsonl
{"protocol":2,"tool":"simulation_open","arguments":{"session":"SESSION","capture":{"abnormal_changes":true,"scope":"subtree","max_changes":64}}}
{"protocol":2,"tool":"simulation_run","arguments":{"session":"SESSION","ticks":6}}
{"protocol":2,"tool":"simulation_explain","arguments":{"session":"SESSION","target":3,"history":"recent"}}
```

| Field | Meaning |
| --- | --- |
| `window` | Keep the last 1–1024 boundaries, default 16. |
| `watch` | Up to 256 signal targets in order. This list is independent of the request's normal watches and trace. |
| `abnormal_changes` | Defaults to false. Set true to track X, E and width conflicts, even without watches. Enable this or supply a nonempty capture watch list. |
| `path` | Default instance for captured watches and starting point for the scan. Defaults to the run path or root. |
| `scope` | Scan the selected `circuit` (default) or its `subtree`. |
| `mode` | Default `incremental` reads only dirty nets after the baseline. Use `full_scan` to check every monitored net at each boundary for validation. |
| `max_changes` | Retain 1–4096 abnormal port changes across all boundaries, default 256. |
| `edge_summary` | Set true to retain changes across quiet intervals. Defaults to false. Requires a nonempty `capture.watch`. |
| `max_edges` | Keep 1–4096 individual signal transitions across all events, default 512. Supply only with `edge_summary:true`. |
| `include_table` | Set true with `edge_summary:true` for a plain-text table. Defaults to false. |

Read `capture` on open, state, run, test or individual batch results. Each entry in `boundaries` records the simulator `tick`, user-visible `step`, `generation`, `pending`, `settled` and binary `values` in resolved capture watch order. A run starts at relative tick zero when it configures capture. Each tick in a run or test tick group has its own `relative_tick`, starting at one. Other records use null. Many ticks can share one generation. A changed input, plugin action, RAM write, manual propagation batch, settle or single tick records its committed boundary, including pending work. Runs include a faulting boundary and never resample a predicate for evidence.

`abnormal_changes` lists port transitions in chronological order. Each includes the boundary counters and flags, numeric instance `path`, `circuit`, `component`, `port`, binary `before` and `after`, and `kind` of `entered`, `changed` or `cleared`. Initial abnormal ports enter with `before:null`. A change in X or E bit positions counts even if the bus remains abnormal. Width mismatch takes precedence over its X value. `issues_before` and `issues_after` give the complete sets. `issue` gives the first current issue (E before X), or the previous one on clearance.

Both modes scan the same deterministic prefix of up to 16,384 ports, with at most 16,384 net and hierarchy component visits during setup. Both record only committed boundary values. A net that returns to its previous issue mask within one interval produces no change. The anomaly log survives frame eviction. When it fills, the oldest individual changes leave first. If a single boundary exceeds `max_changes`, its first changes in scan order take precedence.

Read these fields on the `capture` summary.

- `mode` echoes the selected strategy. `scope_instances` and `total_ports` count the requested anomaly scope before limits. `scanned_ports` counts monitored contacts. All three counts are zero for watch-only capture.
- `scan_truncated` indicates omitted ports or exhausted setup work. `window_evicted` indicates that at least one frame left the rolling window.
- `total_abnormal_changes` counts all observed transitions, including baseline entries. Subtract `changes_dropped` to get the length of `abnormal_changes`.
- `truncated` is true if the scan was truncated, a frame was evicted or an abnormal change was dropped. The edge summary has its own truncation flag.

Checkpoints, restores and forks preserve the resolved configuration and records. Runtime and checkpoint budgets include retained history. Failed memory admission restores the previous window and state. Reset keeps the configuration and replaces the history with a new baseline. History stays outside the document.

#### Keep changes across quiet ticks

Use a small frame window with `edge_summary:true` when a long run changes only a few watched signals. For example, keep one frame and the last two changes of the counter probe.

```sh
slew-cli sim run examples/counter.lrs --ticks 6 --capture '{"window":1,"watch":[3],"edge_summary":true,"max_edges":2,"include_table":true}'
```

The first line of `capture.edge_summary.table` gives the baseline. Later lines show the retained changes and the number dropped.

```text
@0 init Count=0x0
@3 Count:0x1->0x2
@5 Count:0x2->0x3
# truncated: dropped 1 earlier edges
```

The baseline at `initial_stamp` counts as the first of seven `boundaries_observed`. Each `signals` entry gives its zero-based `index`, resolved terminal, `label`, `port_name`, `display_name`, `bits`, binary `initial` and `final`, and cumulative `transitions`. The example counts all three changes even though tick one has left both buffers.

Each chronological `events` entry carries the same time and status fields as a frame and a list of `changes`. Each change gives a `signal` index into `signals` and four-state binary `before` and `after` values. Quiet boundaries consume no edge slots. Repeated watches have separate indices. To stay within `max_edges`, the recorder drops whole oldest events. If a single event is too large, it keeps the first changes in watch order. `retained_edges + dropped_edges == total_edges`. The summary's `truncated` flag indicates dropped transitions independently of frame eviction.

The optional table uses absolute ticks, single bits, hexadecimal for known buses and binary for values containing X or E. The table and `signals[].display_name` use the same name. A unique single-port label stays short, such as `Clock` or `PC`. A multi-port component or shared label uses a unique `label.port_name`, such as `Decode.MemWrite`, `Data.addr` or `Data.in`. Missing, unsafe or ambiguous names fall back to `#` followed by the watch index.

With `edge_summary:true`, an object in `capture.watch` can override its name, for example `{"label":"Data","port":"in","alias":"store:byte"}`. Aliases and the individual parts of automatic names accept 1–32 characters drawn from letters, digits and `_-.:`. Aliases must be unique across the watch list, including automatic names. Omit unused aliases. Ordinary watches and other signal selectors reject `alias`.

Omit `include_table` to leave out the text. Reset starts fresh counts and values. Checkpoints, restores and forks preserve both buffers. On runtime faults or `deadline_expired`, inspect `error.details.capture.edge_summary`.

### Run to a deadline

A live `watch` list gives final readings. Use `sample_every` for a periodic `trace` or `trace_window` for recent samples. Capture and its edge summary operate independently of trace sampling.

A live run without `until` advances one tick by default and accepts 1–1,000,000 ticks. With `until`, supply `ticks` explicitly (0–1,000,000). The initial settled boundary counts. Zero checks that boundary alone. Supplying either value of `require_match` without `until` is invalid.

```sh
slew-cli sim run examples/counter.lrs --ticks 16 --watch '[3]' --until '{"target":3,"op":"eq","value":3}'
```

With `until`, `require_match` defaults to true. A match returns `stop_reason:"condition_matched"` and `matched_condition`. An unmet deadline returns `deadline_expired` after the elapsed ticks have committed. Inspect `error.details` for `deadline`, `ticks`, `ticks_advanced`, `stop_reason:"tick_limit"`, `fault`, `report` and final watches or pins and probes. Requested state, trace, observations and any published VCD metadata are retained there. Use `require_match:false` (shell `--require-match false`) for an optional early stop. Expiration then succeeds with `deadline.expired:true` and `stop_reason:"tick_limit"`. Only matched results include `matched_condition`.

Runtime faults take precedence over deadline checks. A propagation limit returns `stop_reason:"propagation_limit"` with fault evidence. A plugin execution error carries the fault in the tool error details. Neither outcome counts as an expired predicate.

**Restarting after HALT.** Driving a physical `Reset` Pin clears only what the circuit connects to it. A free-running Clock keeps its phase. With one tick high and one low, a rising-edge program that takes N ticks from low can take N + 1 from high. Check that Halted drops before running again, since an already high signal matches at tick zero. Use a bounded `until` on each run. To restart the whole simulator, including clock phase, call `simulation_reset`. The [counter example](python-sdk.md#restart-after-halt) demonstrates both paths in one session.

### Filter rows and compare interfaces

Use `simulation_truth_table` to read output rows and `circuit_equivalence` to compare two definitions. For comparison, select `circuit_b` in the current project or pass `other_path` and optionally `circuit_b` there. The default circuit in either project is its main definition. Without output Pins the tools use observable Probes and report `output_probes`. Comparison requires two Pin interfaces or two nonempty Probe interfaces.

```sh
slew-cli sim truth-table examples/adder.lrs --plan-only
slew-cli sim truth-table examples/adder.lrs --strategy vectors --vectors '[{"A":5,"B":3},{"A":"XXXX","B":0}]' --rows abnormal --max-rows 1
slew-cli sim equivalence before.lrs after.lrs --match explicit --pin-map '{"inputs":{"A":"D"},"outputs":{"Y":"Q"}}' --four-state-corners
slew-cli sim equivalence before.lrs after.lrs --strategy sampled --samples 4096 --seed 9 --max-evaluated 8192 --plan-only
```

#### Plan a sweep

Pass `plan_only:true` (`--plan-only`) to compile the chosen definitions, resolve pairings and fixed inputs, and validate every explicit vector without evaluating any assignment. A plan reports `plan_only:true` and `evaluated_vectors:0`. It omits rows, verdicts and counterexamples. Invalid options or interfaces still fail. For `not_combinational` inspect `error.details` for the circuit, instance path, reason and available component evidence.

`planned_total` sums the `binary`, `corners`, `samples` and `explicit_vectors` fields of `planned_vectors`. Compare `total_input_bits` with `free_input_bits` after `fixed_inputs`. Counts above the largest unsigned 64-bit integer use exact `0x` hexadecimal strings in JSON. The Python client decodes them to integers.

The **total** `max_evaluated` budget is 1–262144. It defaults to 262144 for comparisons and abnormal tables. All-row tables default to `max_rows`. The service checks the entire plan before execution, even if a comparison might stop early. `within_budget` includes the vector, applicable row and work limits. `work_estimate` charges each 64-lane batch at the largest planned batch size across the selected definitions, saturating at the host integer maximum. `within_work_budget` tests the 512000000 work limit. An over-budget plan succeeds with `within_budget:false`. Execution instead fails with `resource_limit` and the estimate in `error.details`. Memory admission remains separate.

#### Choose coverage

The response echoes `strategy` and `four_state_corners`. Let `b` be the number of free input bits and `n` the number of free input Pins.

| Strategy | Planned assignments |
| --- | --- |
| `binary` (default) | All `2^b` binary assignments. The first free input occupies the least significant bits. No automatic sampling occurs. |
| `sampled` (comparison only) | `5 + 2*b + n` deterministic binary patterns when `b > 0`, or one fixed assignment otherwise. After any corners, generate `samples` pseudo-random assignments using `seed` (default 1). Only this mode accepts `samples` (1–262144, default 16384) and `seed`. |
| `vectors` | Supply a nonempty `vectors` array. Each object must assign every free input exactly once and leave fixed inputs untouched. Use unique labels or decimal pin IDs from circuit A. Integers and full-width patterns such as `"00XE"` are accepted. Only this strategy accepts `vectors`. |

Generated four-state corners default to **off**. With `four_state_corners:true`, binary and sampled sweeps add all-X and all-E assignments, then each free Pin individually set to X and E with other free Pins zero. This adds zero vectors for no free Pins, two for one, or `2 + 2*n` for multiple Pins. Explicit vectors cannot request generated corners. Fixed inputs retain their supplied values throughout.

#### Bound truth-table output

`max_rows` (1–4096, default 1024) replaces `limit`. With `rows:"all"` (default), every vector must fit **both** budgets, including explicitly supplied vectors. With `rows:"abnormal"`, evaluation continues through the entire plan. Keep the first `max_rows` assignments with any output bit matching `issues` (default `["x","e"]`). The response gives `evaluated_vectors`, `returned_rows`, `max_evaluated` and `max_rows`. Only additional matching rows set `truncated:true`.

#### Match pins and read the verdict

`match` applies to both directions. The default `labels` requires unique, nonblank labels across each interface and exact matches within each direction. Blank, duplicate, missing or incompatible labels give `interface_mismatch`. `auto` is invalid. Choose `order` for ascending numeric component IDs within each direction. Only `explicit` accepts and requires a complete one-to-one `pin_map` from A to B, using unique labels or decimal IDs. Use separate `inputs` and `outputs` objects or a flat map with distinct keys. Every pair must agree in width.

Plans and results report `match`, `pairings.inputs` and `pairings.outputs`. Each pair has `a`, `b`, `id_a`, `id_b` and `bits`. Sampled checks also report the effective `seed`. Equal X or E bits compare equal. When `equivalent:true`, `proof:"exhaustive"` covers all binary assignments and any requested corners. The corners do not exhaust all four-state combinations. `proof:"sampled"` and `proof:"vectors"` cover only the selected assignments.

Any difference gives `equivalent:false` and `proof:"counterexample"`. Compare `vector_counts` with `planned_vectors` to see coverage through the stopping point. `max_counterexamples` defaults to 1 and accepts 1–256. `counterexample` gives the first mismatch. Each `counterexamples[]` entry includes a zero-based `vector_index`, replay `inputs` in A's naming, `outputs_a`, `outputs_b`, `differing_outputs` and `differences[]` with paired names and LSB-based `bit_indices`.

## Desktop tick preferences

`slew-cli config catalog` lists `simulation.tick_hz` as an integer from 0 to 32,768 (default 4). A positive value sets the [desktop automatic clock](desktop.md#controls-and-shortcuts) in Hz. Use `0` for **Unlimited**. The CLI’s `--ticks` option still specifies a count.

To set Unlimited, save this patch as `changes.json` and run `slew-cli config patch preferences.json --ops changes.json --apply`. Use `--dry-run` in place of `--apply` to preview the change. The CLI validates the preferences and writes changes as v23.

```json
{"ops":[{"key":"simulation.tick_hz","value":0}]}
```

## Render a PNG

```sh
slew-cli render examples/counter.lrs --ticks 6 --output counter.png
slew-cli render examples/library/course-core.lrs --circuit ◆ALU --appearance --theme dark --output alu.png
```

The default is a static view of the main circuit. Select a definition by name or ID with `--circuit`. Add `--simulate` for its initial signals and Wasm displays, or `--ticks N` to simulate through tick N, including zero. A PNG is created atomically in an existing directory. Use `--force` to replace it. Leave the [empty lock file](#save-and-reopen-a-project) beside the PNG.

The camera fits the content with `--padding 40` world units on each side. Specify `--width` or `--height` in pixels to derive the other dimension, or set both to center the circuit in a fixed box. `--zoom 150` fixes magnification at 150% and can crop a fixed box. `--scale` sets pixels per logical point (0.25–8, default 1). The limit is 32,768 pixels per side and 33,554,432 pixels total. Use `--no-grid`, `--theme`, `--scheme` and `--language` to customize the view. Document text uses system fonts. On Linux, standalone CLI builds search standard font directories. Desktop builds also read Fontconfig settings, so custom font locations can affect rendering.

### Inspect circuit text

In Protocol 2, `project_render` accepts `show_values` (default `true`) and `inspect_visuals` (default `false`). Use `show_values:false` only with a live circuit view. It hides wire badges and Pin readings for this PNG. Wire colors, splitter bit markings, Probes, LEDs, displays, RAM windows and Wasm graphics remain live. The service rejects it for a symbol or when `include_simulation` resolves to false.

```jsonl
{"protocol":2,"tool":"project_render","arguments":{"session":"SESSION","output":"dashboard.png","show_values":false,"include_simulation":true,"inspect_visuals":true,"overlays":{"electrical":true,"electrical_scope":"hierarchy"}}}
```

Set `inspect_visuals:true` on a static or live circuit to include `visual_inspection`. A symbol view rejects this option. The renderer measures the entire selected sheet at unit zoom in a separate pass without overlays, independently of focus and viewport. Measurement uses the scene's shaped ink and clip rectangles, including rotated text, splitter markings, interface text, plugin text shapes and enabled runtime values. It skips raster image content.

- `text_count` counts nonempty text boxes. `text_overlap_count` counts pairs with positive intersection area. Each `text_overlaps` example gives `a_text`, `b_text` and intersection `bounds`.
- `wire_text_collision_count` counts positive-length intersections with wire segments, including a badge over its own wire. Each `wire_text_collisions` example gives `wire_id`, `text`, clipped endpoints `from` and `to`, and the text box in `bounds`.
- Coordinates are fractional world units. Each list holds up to 64 examples. `truncated` indicates that either count exceeds its sample length. Font choice and enabled values can change these counts. Use [layout metrics](#inspect-layout) for document-only comparisons.

### Select a RAM window

Use `--memory-views` with `--simulate` or `--ticks` to show up to eight consecutive words on a RAM body. For a RAM with component ID 7, use `--memory-views '[{"target":{"id":7},"address":0}]'` to show words 0–7. The left column shows the first four words and the right column shows the next four. The window starts at the exact requested address and stops at capacity. The active address is highlighted only if known and visible.

For an already running or halted session, supply `memory_views` on `project_render`. It requires a live circuit view with simulation included. Select a child with `instance_path`. Each entry in the nonempty list names one distinct RAM in that definition by `id` or `agent_id`. Its unsigned `address` must be below capacity. The window applies only to this PNG. Ports, memory, clocks and the next render stay unchanged. Omit the option for the usual four-word page following the address port.

```jsonl
{"protocol":2,"tool":"project_render","arguments":{"session":"SESSION","output":"ram.png","include_simulation":true,"memory_views":[{"target":{"id":7},"address":0}],"focus":{"components":[{"id":7}]},"zoom":3}}
```

### Focus on a net or diagnostic

Use `--focus` to crop in world coordinates and `--overlays` to annotate the PNG. Each takes a JSON object. The same objects work as `focus` and `overlays` in `project_render`. Both require a circuit view. Omit unused fields, supply nonempty lists and use at least one source per object.

```sh
slew-cli render examples/counter.lrs --output count-net.png --padding 16 \
  --focus '{"endpoints":[{"id":2,"port":"q"}]}' \
  --overlays '{"highlight_nets":[{"id":2,"port":"q"}]}'
slew-cli render examples/single-cycle.lrs --output findings.png --theme dark \
  --focus '{"diagnostics":true}' \
  --overlays '{"layout":["unconnected_ports","wire_label_collisions"],"labels":"measured"}'
```

Focus combines the following sources before applying padding, zoom and pixel dimensions. A fixed zoom and fixed dimensions can still clip the result. Use either `focus` or the service's zoomed `viewport`. You can use overlays with either one. With neither crop, automatic framing includes annotations.

| Focus field | Area included |
| --- | --- |
| `components` | Component bodies, ports, estimated visual bounds and measured document labels. Each reference has exactly one of `id` and `agent_id` in the rendered definition. |
| `endpoints` | All wires and terminal components on the selected logical nets, including connections through matching named tunnels. Add `port` to each component reference using an index or routing name. |
| `region` | Ordered world corners `[[min_x,min_y],[max_x,max_y]]`. Equal coordinates are allowed. |
| `diagnostics` | Set to `true` to include every generated overlay, including manual highlights and badges. Requires at least one actual marker, even when another focus source is present. |

| Overlay field | Markers |
| --- | --- |
| `layout` | One per [layout finding](#inspect-layout). Use any of `overlapping_components`, `wire_body_collisions`, `boundary_hugging_wires`, `dangling_wire_ends`, `unconnected_ports`, `crossing_points`, `label_overlaps` and `wire_label_collisions`. Repeated kinds count once. |
| `labels` | Only valid with a label diagnostic. Choose `estimated` (default) or `measured` for host font ink. |
| `electrical` | Set to `true` for [electrical checks](#inspect-electrical-evidence). Each implicated component gets an error or warning box, or a ring at the reported port. Findings without a local component have no marker. |
| `electrical_scope` | Requires `electrical:true`. Use `definition` (default) to inspect the selected sheet alone. Use `hierarchy` to inspect from main, falling back to the selected definition as root if unreachable. Only findings with the displayed circuit ID are marked. |
| `highlight_components` | One blue box per selected component. Use the same references as `focus.components`. |
| `highlight_nets` | One green segment per wire and one ring per terminal on each distinct net. Use the same endpoints as `focus.endpoints`. |
| `highlight_boxes` | Violet keepout boxes such as `[{"bounds":[[30,40],[90,80]],"label":"bus"}]`. Use ordered world corners and an optional single-line label of up to 64 characters. |

Electrical overlays report `overlay_electrical_scope` and show the scope in a corner badge, even on a clean sheet. This badge is independent of marker counts, diagnostic focus and clipped captions.

Every response includes `world_viewport`, the two world corners of the final PNG after pixel rounding. When you request overlays, `overlay_counts` lists the eight layout kinds, `electrical_errors`, `electrical_warnings`, `highlight_components`, `highlight_nets`, `highlight_boxes` and their `total`. Counts refer to generated shapes before clipping. A single electrical finding can mark several components. Zero counts are valid unless you request diagnostic focus.

With overlays, `visible_overlay_counts` gives the same breakdown for shapes whose bounds, including strokes, intersect the final viewport. Partially visible shapes count. `omitted_overlays` is the difference between the two totals. `clipped_captions` separately counts measured badge boxes partly or wholly outside the viewport. A clipped caption can belong to a visible marker. Increase padding or include diagnostics in focus to keep badges in frame.

## Host options

Put host options before the command (`--library-config` can also follow it), for example `slew-cli --root . --memory-limit-mib 256 serve --jobs 4`. Session requests cannot change these options.

- `--root DIR` selects an existing directory for relative service paths, including scripts, SDK exports, test files, memory images, PNGs and VCD outputs. Without it, paths start in the working directory. Absolute paths, symlinks and write sidecars are checked against the root. Choose a directory controlled by trusted processes. Python’s own filesystem calls remain unrestricted. Dependencies already recorded in projects retain their own lookup rules.
- `--library-config FILE` enables user lookup in the [library search order](plugins.md#loading-and-dependency-resolution). The sibling `libraries/` store precedes the ordered `libraries.directories` array. Relative entries start at the preferences file’s parent. Use a trusted file because these directories may be outside the project root. Use `library paths` to inspect the effective settings.
- `--memory-limit-mib N` sets a shared admission budget of 1–16384 MiB, default 512. It estimates runtime, checkpoint, batch, waveform and cache allocations. Actual process memory can differ. For `memory_limit` inspect `error.details.breakdown`, close unused sessions or reduce concurrency.

### Private Wasmtime cache

On Linux, `--wasm-cache DIR` enables cross-process reuse of compiled Wasm modules. Choose a private absolute path without `..`, independent of `--root`. The loader checks ownership, ancestors and permissions (directory `0700`, records `0600`). Cache failures fall back to compilation. The default cache is in memory. The host still checks module identity and saved definitions on every open.

## Replies and failures

Every service reply and shell JSON result carries integer `protocol:2`, including decode and transport errors. The private packaging probe has a separate format. Help and `python sdk`, `python stubs` or `python api-index` without `--output` print plain text. File exports report `data.path` and `data.sha256`. Workspace creation reports `data.files` with those fields for each file. A successful `run` includes `data.stdout`, `data.stderr`, truncation flags and `data.exit_code`.

```jsonl
{"protocol":2,"ok":true,"data":{"session_id":"s1","closed":true}}
{"protocol":2,"ok":false,"error":{"code":"unknown_session","message":"Project session is not open in this process.","details":{}}}
```

Verify that `protocol` is the integer 2 and `ok` is a boolean before accessing `data` or `error`. Never automatically retry a request after a version mismatch. Then inspect `data.ok` for electrical checks, `data.passed` for tests and `data.equivalent` for executed comparisons. For preflight requests inspect `data.within_budget`. A completed `sim test` with a failing assertion still returns `ok:true` and exits nonzero.

| Common error codes | What to check |
| --- | --- |
| `unsupported_protocol` | Missing or mismatched request version. `details.expected` is 2 and `details.received` contains the submitted value or null if missing. |
| `invalid_json`, `invalid_arguments` | JSON syntax, duplicated keys, unsupported fields or out-of-range policy values |
| `invalid_edit`, `invalid_property`, `invalid_route`, `route_blocked`, `placement_blocked`, `width_mismatch` | When available, zero-based `error.details.op_index`, catalog schemas, guide coordinates, terminal widths and placement |
| `invalid_settings` | Configuration version, value ranges and unknown fields in the [preferences file](desktop.md#frame-pacing-themes-and-preferences) |
| `conflict`, `path_outside_root` | Existing target, changed revision or path outside the configured root |
| `unknown_session`, `simulation_not_open`, `not_settled` | Session lifetime, active simulation root and pending propagation |
| `deadline_expired` | Unmet required predicate and [final run evidence](#run-to-a-deadline) |
| `plugin_unavailable`, `plugin_error` | Wasm source, tool definition and runtime diagnostics |
| `python_unavailable`, `script_failed`, `script_timeout` | Interpreter selection and captured output under `error.details` |

Branch on stable [error codes](https://github.com/Zebraine/slew/blob/main/crates/slew-cli/src/errors.rs) and display the message for context.

## Declarative tests

Save the following as `counter-test.json` and run `slew-cli sim test counter-test.json`. The shell consumes the required top-level `"protocol":2` before decoding the test or batch. Individual cases inherit that version. Paths inside specs start at the host root or working directory. An isolated test leaves interactive state untouched.

```json
{
  "protocol": 2,
  "path": "examples/counter.lrs",
  "watch": [3],
  "steps": [
    {"assert": {"target": 3, "op": "eq", "value": 0}},
    {"tick": {"count": 6}},
    {"assert": {"target": 3, "op": "eq", "value": 3}}
  ]
}
```

Each step has one operation. Use `setup` to load RAM, drive inputs, trigger pulses or invoke plugin actions before sampling. Use `vcd` with a new `output` path for a waveform. For a batch, replace `steps` with `cases` containing individual named step lists. `sim test suite.json --jobs 4` runs independent cases and returns them in input order. Give every waveform its own output path. See the [typed test and simulation interfaces](https://github.com/Zebraine/slew/blob/main/crates/slew-cli/python/slew.pyi) for step fields and result shapes.

A `run` step always requires `ticks`. The [same predicate and deadline rules](#run-to-a-deadline) apply in `simulation_test` and each `simulation_batch` case. An unmet required predicate fails the step with `passed:false` and a `failure` containing `deadline`. This field describes a test failure. A runtime fault instead produces a tool error or a case with `status:"error"` and `error.details.fault`. For an optional early stop, record the deadline and continue as follows.

```json
{"run":{"ticks":32,"until":{"target":{"id":3,"port":"in"},"op":"eq","value":3},"require_match":false}}
```

Each `deadline` records the tick budget, ticks advanced, `require_match`, `matched`, `expired`, zero-based `matched_leaves` and the final observed and previous operands in `leaves`. The test’s `deadlines` list adds the step and tick location for each executed predicate. Every leaf samples each boundary, including temporal predicates inside groups.

- `sim run --trace-window N` and `sim test --trace-window N` set `trace_window`. Supply `watch` for samples. A window retains up to 4096 records and 65536 signal values. Zero disables the window. Without a request, isolated failures retain the last 16 records. Live runs can combine periodic `sample_every` output in `trace` with a rolling `recent_trace`. With only a window, `trace` contains that window.
- Records include `step_index` (null for initial and live samples), absolute simulator `tick`, `relative_tick` since run or test start, simulator `batch`, `settled` and binary `values` in watch order. Manual batches and unpropagated input changes can share a tick. The simulator tick can restart at reset while relative test time continues.
- An assertion failure carries the original operation, `recent_trace` and, when resolved, `resolved_target.component`. Signal evidence adds numeric `port`, routing `port_name`, LSB-first `differing_bits` and `differing_mask`. Comparison bits describe differing operands, so failed inequality can have a zero mask. Memory evidence gives the first differing `address` and requested `start_address`. Execution errors include available context in `error.details`.
- `sim test --results failures` selects `simulation_batch.results="failures"`. Only failed and errored cases remain, with their original `index`. The default `all` includes passes and skips. Summary counts and `fail_fast` scheduling are independent of filtering. Cases can override the batch trace window.

## Stateful JSON protocol

The JSON service uses **Protocol 2**. The component catalog schema uses version 1. [Native projects](formats.md#native-projects) use v4 for the new devices and extended displays, then v3 for Frames, v2 for circuit library sources, snapshots or private circuits and v1 otherwise. Wasmtime plugins use ABI 5. Desktop preferences use v24 (`config patch` accepts `expected_sha256`).

Start `slew-cli serve` or assert the version at launch with `slew-cli serve --protocol 2`. Send one JSON object per line on stdin and read one envelope per line from stdout. Wait for `data.session_id` from the first request, then replace `SESSION` on subsequent lines in the same process.

```jsonl
{"protocol":2,"tool":"project_open","arguments":{"path":"examples/counter.lrs"}}
{"protocol":2,"tool":"project_snapshot","arguments":{"session":"SESSION"}}
{"protocol":2,"tool":"simulation_open","arguments":{"session":"SESSION"}}
{"protocol":2,"tool":"simulation_run","arguments":{"session":"SESSION","ticks":6,"watch":[3]}}
{"protocol":2,"tool":"project_render","arguments":{"session":"SESSION","output":"frame.png","width":800,"show_grid":false}}
{"protocol":2,"tool":"project_close","arguments":{"session":"SESSION"}}
```

Every line must contain exactly `protocol` (integer 2), `tool` (string) and `arguments` (object). This includes empty arguments, parallel workers and every call after loopback authentication. The managed bridge first requires exactly `{"auth":"TOKEN"}` and returns a versioned success envelope with empty data. Reject an unexpected reply before sending any calls.

Use named fields for operations, prefixes, selectors, policies and cases. Keep arrays for lists and coordinate pairs. Duplicate keys are errors at any depth. Omit unset arguments and thresholds to use defaults. Explicit null is invalid except for defined nullable values such as an unassigned Splitter mapping entry or the default font size preference. JSON replies may report null for unavailable data.

Call `component_catalog` for built-ins. Use `east`, `south`, `west` and `north` for directions throughout the protocol, including component and symbol `facing`, `label_facing`, circuit label `up`, port `side` and layout `previous_facing`. Button label placement also allows `center`. User labels and plugin property strings retain their exact spelling.

The optional signal target `kind` matches a catalog name or alias without regard to ASCII case and narrows the selected ID, persistent ID or label. A filter that leaves multiple matches returns `ambiguous_target`. See [how to select a Pin after reopening](#save-and-reopen-a-project).

Use `kind` on a live input or inside a test or batch step's `target` to drive a Pin that shares its label with a Tunnel. Inputs must belong to the simulation root.

```jsonl
{"protocol":2,"tool":"simulation_set_input","arguments":{"session":"SESSION","label":"PC","kind":"Pin","value":1}}
{"protocol":2,"tool":"simulation_batch","arguments":{"session":"SESSION","cases":[{"steps":[{"set_input":{"target":{"label":"PC","kind":"Pin"},"value":1}}]}]}}
```

When a component label misses, `invalid_target` keeps `details.circuit` and `details.target`. Inspect `details.suggestions` for up to eight hints with root-relative `path`, `label`, `kind` and a slash-separated `target` such as `CPU/IRQ/Trap`. The search favors case-insensitive matches in the selected subtree and also considers nearby spellings in the selected circuit. It checks up to 16,384 components within the 32-level hierarchy and considers labels up to 256 UTF-8 bytes. A hint never redirects a command. Use a descendant path to observe the signal, or select its circuit as the simulation root to drive its input.

A signal target accepts numeric `port` or a routing name from `project_netlist`, such as `cin`. Resolution prefers exact spelling, then a unique case-insensitive match. Omit the port only for a single terminal or exactly one driven output. Specify a port for RAM, splitters and components with multiple outputs, including counters, adders, multi-output subcircuits or plugins. For example, use `{"id":2,"port":"q"}` for the counter in `examples/counter.lrs`. An ambiguous default returns `ambiguous_target` with `details.candidates` giving each port’s `index`, `name`, `role` and `bits`. The same rule applies to watches, assertions, predicates, VCD signals, captures and explanations. Runtime projections use the [same runtime fault](#scope-observations-and-read-stable-progress).

If you disable automatic propagation with `simulation_set_enabled`, use `simulation_settle` to finish pending input changes before ticking. For a closer look, `simulation_step` processes one pending Stable batch and returns `state.pending_count`.

The default server is sequential. With `serve --jobs N` (1–64), independent sessions can run concurrently. Commands in a session and all replies retain input order. EOF drains pending work. Close unused projects and forks to stay within 64 open sessions.

### Reuse and update libraries

Use `library_catalog` with optional `kind` (`circuit` or `plugin`). Include `session` to search the project directory first. In a native session, add, update and detach accept `guard` and `dry_run` like `project_patch`. A committed document change advances the revision and invalidates simulation. Save explicitly.

```jsonl
{"protocol":2,"tool":"library_catalog","arguments":{"session":"SESSION","kind":"circuit"}}
{"protocol":2,"tool":"project_library_add","arguments":{"session":"SESSION","path":"cells.lrs","circuits":["Block"]}}
{"protocol":2,"tool":"project_snapshot","arguments":{"session":"SESSION","fields":["libraries","dependencies"]}}
{"protocol":2,"tool":"project_library_check_updates","arguments":{"session":"SESSION","library_id":"cells"}}
{"protocol":2,"tool":"project_library_update","arguments":{"session":"SESSION","library_id":"cells","dry_run":true}}
{"protocol":2,"tool":"project_export_bundle","arguments":{"session":"SESSION","output":"review.lrsb"}}
{"protocol":2,"tool":"bundle_inspect","arguments":{"path":"review.lrsb"}}
{"protocol":2,"tool":"bundle_import","arguments":{"path":"review.lrsb","destination_dir":"review"}}
{"protocol":2,"tool":"project_library_detach","arguments":{"session":"SESSION","circuit":"cells::Block"}}
```

- `project_library_add` accepts public names or source circuit agent IDs. Omit `circuits` or pass an empty list to import every public circuit. Instantiate the returned local definitions by `id` or `agent_id`. The dependency closure includes read-only transitive helpers and `registered_plugins`. A `.wasm` path registers or relinks the validated module directly. Circuit imports also return `import_ids[library.id][source_circuit_agent_id]`, the numeric local ID for each imported definition. Direct module registration returns an empty map.
- Circuit add and update rebase relative Wasm hints against the library directory before saving them in the consumer. For example, `../../plugins/input/input.wasm` in `examples/library/cells.lrs` becomes `../plugins/input/input.wasm` in `examples/board.lrs` with empty fallback in either device placement order. Only selected definitions and their reachable helpers register dependencies. The CLI checks available modules against the saved identity, version and tool definitions. A separate copy with `project_convert` also keeps portable hints relative where possible. Explicit fallbacks and cross-drive references retain their fallback behavior.
- Omit `library_id` to check every circuit source and plugin. The `libraries` entries report `synced`, `update_available`, `source_offline`, `missing` or `mismatch`. A resolved circuit's `preview` lists Pin changes and `parent_contacts` with original and proposed positions, disconnections and width mismatches. A breaking pull returns `breaking_library_update` with `details.preview`. Review it before passing `allow_breaking:true`. Detach by numeric ID, persistent ID or exact local name to edit a copy independently.
- In an upstream project, use the patch operation `{"op":"set_circuit_visibility","circuit":2,"visibility":"private"}` to hide a helper or `public` to export it. The other owner selectors are `circuit_alias` and `owner_agent_id`. Snapshots with circuit library or visibility metadata include `circuit_libraries`, per-sheet `visibility` and nullable `library_origin`. Request `fields:["libraries"]` to include those keys even when all circuits are public and local.
- `project_export_bundle` takes `session`, `output`, optional `include_library_sources` and `force`. It includes unsaved edits and preserves the session binding. Use `bundle_inspect` with `path`, or `bundle_import` with `path` and `destination_dir`. Optional import arguments are `mode` (`local` by default or `global`), `store_dir` for global mode, `project_name` and `force`. See [portable transfers](#install-libraries-and-transfer-projects).

### Save and reopen a project

For a new native project, use `project_create` with a `path` ending in `.lrs` and optional `main` and `id_seed`. The parent directory must exist. For reproducible document IDs, keep the seed, main name, edit order and plugin definitions fixed. The optional `seed_direction_case` (`"lowercase"` default or `"display"`) changes only the private identity input for built-in additions; wire requests always use lowercase directions. The initial definition has numeric ID 1.

**Resolve targets again after `project_open`.** Numeric circuit and component IDs are session-local. They can reorder on reopen, so a saved number can silently select another object. Keep the persistent `agent_id`, use an exact circuit name or look up fresh IDs in `project_snapshot`. When a Pin and a Tunnel share the label PC, a bare `"PC"` watch is ambiguous. Use `{"label": "PC", "kind": "Pin"}` to watch the interface.

Submit edits as `project_patch` with `session`, `ops` and optional `dry_run`. An operation can bind a temporary alias for later operations in the same patch. Errors discard the whole patch. A committed document change invalidates the interactive simulation and its runtime checkpoints. [Document checkpoints](#restore-a-document-checkpoint) survive edits. Use `project_check`, `project_netlist` and `project_metrics` on unsaved edits. The [SDK guide](python-sdk.md) shows how to compose one patch across multiple sheets.

`project_render` uses the in-memory native document. It accepts the [Python render options](python-sdk.md#render-a-png) as named JSON fields, including `zoom` as a factor, `viewport` as `[x,y,width,height]` and `instance_path` as an array. [Focus and overlay](#focus-on-a-net-or-diagnostic) selectors use the definition at that path. An open simulation is included by default. Rendering does not advance the clock.

Call `project_save` explicitly before closing. First publication requires absence unless you supply `guard.destination_sha256`. Later saves reread the original under lock and keep a `.bak` by default. `project_convert` writes a separate `.lrs` copy and rebases dependency hints without changing the current binding. Project open, create and copy reject unsupported extensions with `invalid_arguments`.

**Empty `*.lock` files are expected.** Atomic saves, conversions, PNG renders and Python SDK and stub exports leave a sibling file after releasing the lock. Its presence alone tells you nothing about active writers. Leave it in place. On Unix, deleting it while another writer has it open can let two writers acquire `flock` locks on different inodes for the same destination.

Use one of `circuit`, `circuit_alias` and `owner_agent_id` for a scoped patch owner. The last selects a persistent definition directly. Component and wire targets use `id`, `agent_id` or supported aliases. Labels work only where named endpoint selectors are supported. Definition management takes a definition target. For `add_plugin` and `update_plugin`, keep `label`, `facing`, `font` and opaque RGBA `color` outside the string-valued `properties` object. Check `plugin_catalog.tools[].property_schema`. A rejected property can include `tool`, `property`, `expected` and `received`. The host validates the merged tool configuration.

### Explain committed signal bits

Use an open simulation. Supply a watch target, with its instance path either in the target or separately. Select 1–32 distinct LSB-based indices within its width, in the desired order. Omit `bits` for every bit. The path limit is 32 instances. `max_depth` counts edges from each root (0–32, default 12) and `max_nodes` budgets the whole graph (1–512, default 128). Bad limits or bits return `invalid_arguments`. Missing or ambiguous signals use the existing target and path errors.

```jsonl
{"protocol":2,"tool":"simulation_explain","arguments":{"session":"SESSION","target":"Bus","path":["U1"],"bits":[3],"max_depth":12,"max_nodes":128}}
{"protocol":2,"tool":"simulation_test","arguments":{"session":"SESSION","watch":["U1/Hi"],"explain_on_failure":true,"steps":[{"assert":{"target":"U1/Hi","op":"eq","value":1}}]}}
```

Set `expand_budget:true` on the query or in `explain_on_failure` to retry automatically on the same committed state. Supplied `max_depth` and `max_nodes` become ceilings, defaulting to 32 and 512. The first attempt uses depth 12 and 128 nodes, reduced to either smaller ceiling. Each retry doubles only limits named in `truncation`, stopping at the corresponding ceilings. A lone `work_limit` never triggers a retry. The response reports final limits and `budget_attempts`, including the first traversal. With expansion omitted or false, the original single traversal uses the requested limits and omits `budget_attempts`.

The default `detail:"full"` returns the graph described below. For compact evidence, use `detail:"summary"` on `simulation_explain` or inside `explain_on_failure`. Both modes run the same bounded traversal. The summary keeps the target, bits, runtime status, budgets, truncation fields and requested history. It replaces `roots`, `nodes` and `edges` with these fields.

| Summary field | Meaning |
| --- | --- |
| `node_count`, `edge_count` | Sizes of the graph reached within the requested budgets. |
| `boundaries` | Stops grouped by `path`, `circuit`, `component`, `kind`, `port` and `stop`. Each group pairs ascending `bits` with `resolved_values` and includes `fault` when available. Budget stops are included. |
| `findings` | Distinct electrical and plugin findings with `path`, `circuit`, `component`, `port`, `bit`, `finding` and optional `fault`. |
| `suggested_budget` | Only on truncation. Doubles both limits, starting zero depth at one and capping `max_depth` at 32 and `max_nodes` at 512. A capped traversal can still be incomplete. |

Use full detail with the same budgets and committed state to look up history's `node_ids` or inspect individual edges.

- `resolved_target` and `bits` identify the request. `tick`, `step`, `pending_count`, `pending` and `settled` describe the committed view. Reading it never propagates, samples, executes plugin code, consumes a batch or advances time. When work is pending, a drive can reflect a different update than a neighboring contact.
- `roots` and edge endpoints index `nodes`. Each node carries the numeric instance `path`, `circuit`, `component`, `kind`, `port`, local `net_id`, terminal `bit`, canonical `bit_id` when known, `inlined`, `role` and observed `resolved`, `drive` and `pull`. Use the path to distinguish repeated instances. Values are `0`, `1`, `X` or `E`. A null drive or pull is unavailable or inapplicable. A resolved node's `pull:"X"` means no effective weak drive.
- Follow `edges` from the observation upstream. `driver`, `splitter_drive`, `splitter_alias` and `weak_pull` report bit-level sources and mappings. `child_output` and `parent_input` follow actual Pin bindings in inlined and separately scheduled children. `possible_input` with `possible:true` marks a structural dependency. The graph alone cannot identify a unique cause or reconstruct historical state. `cycle` marks an active ancestor and `shared` a previously completed node.
- `finding` distinguishes `conflicting_drives` (both 0 and 1 observed), `floating_input` (no source), `no_active_drive` (unknown drives), `width_mismatch`, `error_pull`, `conflicting_pulls` and `plugin_fault`. Inspect `stop` for source, storage, opaque plugin, missing binding or budget boundaries. Plugin fault text is limited to 256 characters. Traversal caps edges at four times the node budget and spends at most 64 times that budget on visits and alias contacts. `truncated` and `truncation` report `max_depth`, `max_nodes` or `work_limit`. A truncated graph can omit roots and witnesses.
- The `stop` field distinguishes immutable ROM and PLA ROM lookup (`rom`), mutable state including RAM and Random (`storage`), and opaque plugins (`opaque_plugin`). A plugin node's `fault` is diagnostic text, separate from the runtime fault object. Other stops include `external_input`, `source`, `pull`, `splitter_alias`, `width_mismatch`, `floating_input`, `missing_binding`, `unavailable_bit` and the three traversal limits.
- With `history:"none"` (default), the graph omits history. With `history:"recent"`, `history.evidence` is `bounded_committed_history`. Check `capture_enabled` to distinguish disabled capture from an empty result, then `window`, `retained_boundaries` and `truncated`. `target_transitions` and `related_transitions` give chronological whole-port changes for the target and other graph terminals. Each includes `change_kind`, matching `node_ids` and any recorded `issue`. The graph reports each terminal once per boundary, preferring abnormal evidence over duplicate watch changes. Both lists include retained anomalies and [edge events](#keep-changes-across-quiet-ticks) older than the frame window. Each list keeps up to 4096 recent transitions. These observations cannot establish causality.
- `simulation_test` and `simulation_batch` accept `explain_on_failure` (default false). Cases can override the batch setting. True or an options object uses `selection:"strict"` by default. An explicit `target` always wins. A separate `path` requires an explicit target. Otherwise a signal assertion selects its own target and differing bits, and an expired deadline selects its single unmatched leaf.
- Several unmatched leaves produce `explanation_stop:"ambiguous_deadline_leaves"` and `explanation_candidates` with zero-based leaf `index` and original `target`. To select the first explicitly, use `{"selection":"first_unmatched_leaf","history":"recent"}`. Other failures use a single test watch, or stop with `no_signal_target` or `ambiguous_watch_targets`. The case adds `failure.explanation` or `error.details.explanation` before disposal. An `explanation_error` leaves the original failure, fault, deadline and watch order intact.

### Preview and guard an edit

Create, open, snapshot, plan, patch, save, conversion and fork report `session_id`, session-local `revision`, `dirty` and `has_baseline`. A baseline also includes `source_sha256`. A new project starts dirty, an opened file starts clean and saving clears the flag. Committed edits, retired IDs and changes to the save baseline advance the revision. A document restore always advances it, even when the contents match. A new session starts at zero. This number stays out of the file. A fork copies the revision into a distinct session. Restoring a simulation checkpoint leaves the document revision alone.

The optional `guard` object on `project_plan`, `project_patch`, `project_restore`, `project_save` and `project_convert` replaces the old top-level project preconditions `expected_revision` and `expected_sha256`. Every supplied check must pass before a mutation. A failed comparison returns `conflict` with `details.field`, `details.expected` and `details.actual`.

| Guard field | Meaning |
| --- | --- |
| `revision` | Unsigned 64-bit live session revision. Includes unsaved edits and allocation history. |
| `source_sha256` | Cached source baseline, 64 hexadecimal digits. Fails if no baseline exists. Plan and patch do not reread disk. |
| `destination_sha256` | Existing destination digest for first save or explicit conversion overwrite. Rejected on plan, patch, restore and bound save. Omission requires a new target. |

A bound save locks the destination and checks its actual bytes against the source baseline before replacing it. Conversion rereads a bound source, verifies the destination under the writer lock and leaves the source binding and revision intact. Its `sha256` identifies the copy. The shell flag `convert --expected-output-sha256` supplies the destination check. Neither a session revision nor its baseline protects external ROM images or plugin files.

```jsonl
{"protocol":2,"tool":"project_snapshot","arguments":{"session":"SESSION","circuit":1,"fields":["components","wires"]}}
{"protocol":2,"tool":"project_patch","arguments":{"session":"SESSION","dry_run":true,"guard":{"revision":0},"inspect":["diff","check","metrics","netlist"],"ops":[{"op":"add_component","circuit":1,"kind":"Pin","position":[40,80]}]}}
```

- Select a snapshot `circuit` by ID, persistent ID or exact name. `fields` limits the sheet data to `components`, `wires`, `label`, `interface_ports`, `interface_bounds`, `interface_size`, `custom_appearance` or `appearance`. Request `artwork` to include the ordered shapes in `appearance.artwork`. Include `plugin_sources` for the recorded modules, `dependencies` for their resolution status and `libraries` for [circuit library metadata](#reuse-and-update-libraries). Sheet `id`, `agent_id`, `name`, `main` and project metadata remain available. Omitting both filters returns all sheets and standard fields, excluding optional artwork and dependency resolution.
- Request `fields:["dependencies"]` in `project_snapshot` for a project-wide Wasm inventory, even with a sheet filter. Each entry reports `id`, `version`, distinct used tool IDs in `tools`, and either `status:"loaded"` with the resolved `path` or `status:"missing"` with `error` and the recorded path (null if absent). This uses the simulation dependency checks without starting or changing a runtime. The [32-bit Python recipe](python-sdk.md#build-a-32-bit-data-path) calls `project.dependencies()` and shows exact-name tunnel routing, byte-lane assertions and keyboard input.
- Use the snapshot's revision as `guard.revision` for both preview and submission. Require the same `session_id` when replaying a preview or plan. Equal revisions in different sessions do not identify the same work.
- `dry_run:true` executes the whole patch, including normalization and validation, on a disposable copy. `base_revision` identifies the starting state. `projected_revision` and `projected_dirty` describe the candidate. `revision` and `dirty` always describe live state. The live document, revision and simulation stay unchanged. To apply a reviewed edit, resubmit the same operations with the **base** revision and omit `dry_run` (default false).
- `inspect` selects top-level `check`, `metrics`, `netlist` and `diff` from that same normalized document. Every dry run includes `diff`. Each changed sheet in `diff.circuits` has a `circuit` ID, names `before` and `after`, and `components` and `wires` with `id` and nullable before/after geometry. `component_ids` maps source IDs to surviving `[circuit,id]` pairs or null. `wire_ids` maps each source segment to its surviving IDs, possibly empty or shared after merging. `parent_contacts` compares instance Pins, positions, widths, attached wires and coincident peers when an instance moves or its interface changes.
- `diff.fields` records document changes even when geometry is identical. Read `field` to distinguish definition `label`, component `property`, project `plugin_sources`, `rom_range` (inclusive `start`, exclusive `end`), `pla_cell` (plane, row and column), `binding` (one custom Pin's drawing coordinates) and `artwork` (anchor, facing, bindings and shapes). Compare `before` and `after`. An absent value can be null. Check `diff.coverage.complete` before assuming all changes are listed. The report gives `total`, `returned`, `max_entries` (4096) and `max_bytes` (1 MiB of encoded entries).
- A diff includes `final` sheets with all surviving components and wires, including unchanged sheets, plus alias bindings and `moved` identities. Request just `"final"` in `inspect` to get these without a full diff. Per-operation `changes` describe each edit at execution time.

### Restore a document checkpoint

Use `project_checkpoint` before trying a sequence of patches. This example starts in a fresh session. Substitute the returned session ID, checkpoint ID and latest patch revision as you go.

```jsonl
{"protocol":2,"tool":"project_create","arguments":{"path":"trial.lrs"}}
{"protocol":2,"tool":"project_checkpoint","arguments":{"session":"SESSION","label":"empty sheet"}}
{"protocol":2,"tool":"project_patch","arguments":{"session":"SESSION","ops":[{"op":"add_component","circuit":1,"kind":"Pin","position":[0,0]}]}}
{"protocol":2,"tool":"project_checkpoints","arguments":{"session":"SESSION"}}
{"protocol":2,"tool":"project_restore","arguments":{"session":"SESSION","checkpoint_id":"doc-ckpt-1","guard":{"revision":1}}}
```

- `project_checkpoint` retains the current document. Its optional `label` accepts up to 128 characters. The reply includes the handle, `saved_revision`, optional label, estimated `bytes`, main circuit ID, circuit count, current session metadata and the number of retained `checkpoints`.
- `project_checkpoints` lists the handles with their original metadata in creation order, plus `count` and `total_bytes`. Each session can retain 32 document checkpoints totaling up to 64 MiB. Each handle charges the full project estimate to the host checkpoint budget even when documents share memory. Exceeding a session limit returns `resource_limit` with usage and limits. The host budget can also return `memory_limit`. Neither failure removes older entries.
- `project_restore` checks the optional guard against the live session, then looks up `checkpoint_id`. Unknown handles return `invalid_checkpoint`. A successful restore reports `restored:true`, `saved_revision`, `main`, `circuits` and fresh session metadata. It keeps the current file binding and source digest. The restored document is dirty if it differs from that baseline or has never been published. No file is read or written.
- Every restore issues a new revision. Refresh guards, metrics cursors and resolved plans. Previously allocated agent IDs remain reserved. Reopen the simulation to use the restored document. The previous runtime and its checkpoints are discarded. Document checkpoints remain reusable across patches, saves and restores until session close. A fork starts with an empty list.

### Inspect a slice of a sheet

Use `project_snapshot` for placement and `project_netlist` for electrical connections. The following queries use circuit 1 and component 2 in the counter example.

```jsonl
{"protocol":2,"tool":"project_snapshot","arguments":{"session":"SESSION","circuit":1,"detail":"summary","fields":["components"],"kinds":["Counter"],"region":[[0,0],[800,400]]}}
{"protocol":2,"tool":"project_snapshot","arguments":{"session":"SESSION","circuit":1,"detail":"topology","fields":["components","wires"],"neighborhood":{"targets":[{"id":2}],"hops":1,"include_tunnels":false}}}
{"protocol":2,"tool":"project_netlist","arguments":{"session":"SESSION","circuit":1,"components":[{"id":2}],"hops":0,"include_wires":true,"include_bits":true}}
```

Omit `detail` or use `"full"` for standard components. With `"summary"` each component has only `id`, `agent_id`, `kind`, `position`, `facing`, `bits` and grid `bounds`, plus `label` for non-terminal kinds except Joystick, `circuit_id` for subcircuits and `plugin` with `id`, `version` and `tool` for plugins. Use `"topology"` for the same identity fields plus `visual_bounds` and `ports` with absolute positions, names, widths, roles and sides. It omits component property maps, schemas, fonts, colors and ROM contents. Choose `"full"` to read those values.

| Snapshot filter | Selection |
| --- | --- |
| `region` | An inclusive integer box `[[min_x,min_y],[max_x,max_y]]` with ordered corners. Keep intersecting component grid bounds and wire segment boxes. |
| `kinds` | A nonempty list of component catalog names or aliases, matched without ASCII case distinctions. |
| `label_contains` | A nonempty case-insensitive substring of the component label. Whitespace is significant. |
| `neighborhood` | A nonempty `targets` list on one required `circuit`. Each target supplies exactly one local `id` or persistent `agent_id`. |

A neighborhood starts at the targets. At zero hops it includes only those components and all wires on nets incident to their ports. At 1–8 hops (default 1), each hop crosses a net to all of its components. Keep all components reached and all wires on the nets traversed. Named tunnels join distant contacts by default. With `include_tunnels:false`, tunnel terminals still make local contact. Traversal stays on the selected sheet.

Combine filters by intersection. Apply the neighborhood before the region, then apply kind and label tests to components only. Wires depend only on the neighborhood and region. The original sheet order and IDs are preserved. Summary mode or any of these four filters adds `total_components`, `matched_components`, `total_wires` and `matched_wires` per sheet. Counts are independent of `fields`, so `fields:[]` gives counts and identity alone when a filter or summary is active. Other requested sheet fields describe the whole definition.

For `project_netlist`, supply a nonempty `components` list with the same reference format and one `circuit`. By default this returns just the logical nets incident to the targets. Each extra hop adds the nets incident to the next layer of components. Only scoped requests accept `hops` (0–4) and report `total_nets` and `matched_nets`. Totals use the same `include_wires` setting as the result. Net IDs retain their original numbering. Interface, clock and child lists remain sheet-wide. With `include_bits:true`, each [alias group](#inspect-electrical-evidence) touching a returned net retains all members, including references to nets outside the slice.

### Follow an object through a patch

Every committed or dry-run patch returns an `identity` journal. Object indices and aliases are local to this reply. Use the persistent IDs of surviving objects in later requests.

| Journal array | How to read it |
| --- | --- |
| `objects` | Each generation has a `kind`, `owner_agent_id`, `agent_id`, numeric `circuit` and `id`, historical `local_ids`, bound `aliases`, `present` flag and nullable `geometry_op_index`. Equal numeric IDs in different owners are independent. |
| `operations` | Each entry links a zero-based `op_index` in `changes` to an `object` index with a nested `field_path` and role `create`, `read`, `write`, `remove` or `constraint`. This includes resolved coordinates, selectors, generated children and Pins, and layout effects. |
| `lineage` | Apply each `step` in order. Edges in one step apply simultaneously. Follow `from` to `to` for `move`, `split` or `merge`, including self-edges for a retained segment. A `remove` edge has a null destination. Keep merged inputs distinct when examining earlier edits. |
| `cuts` | Each cut records the `wire` index, position, step and reason `terminal`, `perpendicular_endpoint` or `intentional_stop`. The optional subject index and geometry writer identify the source where available. |

An `add_wire` or `add_raw_wire` change keeps the inserted `id` and `agent_id`. Each polyline change lists those insertion identities under `segments` in drawing order. Its parallel `wire_ids` and `wire_agent_ids` arrays describe normalized survivors, which can be empty, shared or multiple. A transferred persistent identity can make a local ID ambiguous across generations. Use the insertion's persistent ID to follow that segment. The host bounds the journal at 262,144 combined entries and rejects excess evidence before publishing a change.

### Interpret a patch failure

Read `error.details.phase`, `field_path`, `subjects` and `op_indices`. The host checks immediate safety limits during application and validates the complete normalized candidate without replaying prefixes or rereading external inputs for diagnosis.

| `attribution` | Meaning |
| --- | --- |
| `exact` | A single operation is established. Only this case has a singular `op_index`. |
| `joint` | Multiple edits contribute to the failure. |
| `aggregate` | A combined budget or document check failed. The reported contributors do not establish an individual cause. |
| `request` | No operation is assigned, for example for a stale guard, invalid inspection or memory admission failure. |

A violated contract identifies its declaring edit in `constraint_op_index`. The edits affecting the measured result appear separately in `op_indices`. Limits report `actual` and `limit` where available. Each evidence list is capped at 64 entries. Check `truncated` before treating it as exhaustive.

### Review a proposal before routing

`project_plan` takes one `op` and an optional `prefix_ops` array (default empty). Use native editable sessions. The prefix runs in patch order on a disposable copy. Its aliases, numeric IDs, persistent identities, scoped ports and geometry are available to the proposed operation. The reply contains `session_id`, live `dirty`, `base_revision` and `proposal`. A successful or rejected request leaves the document, issued IDs, disk baseline, revision, active simulation and checkpoints intact.

Plans accept any subset of `inspect:["diff","check","metrics","netlist"]`. The optional `check` contains compact definition-scope findings. Both plans and patches report [metrics](#inspect-layout) on the normalized candidate, using the default query when no options are supplied. Extraction and partition proposals have staged terminals and no generated routes yet, so floating inputs can be temporary. To review completed connections and lengths, dry-run `project_patch` with the prefix, the plan's `resolved_op` and the same inspections.

```jsonl
{"protocol":2,"tool":"project_plan","arguments":{"session":"SESSION","prefix_ops":[{"op":"add_component","circuit":1,"kind":"Pin","alias":"a","position":[0,100]},{"op":"add_component","circuit":1,"kind":"NOT Gate","alias":"g","position":[200,100]}],"op":{"op":"layout_circuit","circuit":1,"pinned":[{"alias":"a"}],"columns":[[{"alias":"g"}]],"keep_facing":[{"alias":"g"}]}}}
```

With `"metrics"` in `inspect`, add a sibling `metrics_options` object to `project_plan` or `project_patch` (including dry runs). It accepts the same fields as `project_metrics` except `session`. Its optional `circuit` selects a numeric ID, persistent ID or exact name in the candidate, including a sheet created by a prefix. Invalid options, a missing metrics inspection or a stale cursor reject the entire request before publication.

```jsonl
{"protocol":2,"tool":"project_plan","arguments":{"session":"SESSION","op":{"op":"layout_circuit","circuit":1},"inspect":["metrics"],"metrics_options":{"circuit":1,"quality":true,"sort":"detour_ratio","net_limit":10,"labels":"measured","text_scope":"static"}}}
```

Choose `layout_circuit`, `synthesize_circuit`, `connect_ports`, `connect_net`, `route_nets`, `disconnect_net`, `reroute_nets`, `extract_subcircuit`, `auto_partition`, `set_appearance`, `update_appearance` or `reset_appearance`. To approve, assemble the prefix and chosen edits into ordinary `project_patch.ops`. Preview with `dry_run:true`, then submit with `guard.revision` equal to the proposal's `base_revision` both times. A stale guard returns `conflict`. There is no stored plan handle or implicit approval.

- Layout reports the same [constraints and placement decisions](#constrain-placement) as a patch. Check `ordered_columns`, `placements` and any `contact_changes`. To accept selected positions or rotations, submit individual `move_component` or `update_component` edits. Preview these separately because a manual move can reroute wires.

### Synthesize a combinational circuit

Use `synthesize_circuit` in `project_patch` or `project_plan` to generate editable Pins, gates, constants and wires. This example creates two half adders in a fresh session and compares all four binary inputs. Substitute the returned session ID for `SESSION`.

```jsonl
{"protocol":2,"tool":"project_create","arguments":{"path":"half-adders.lrs","id_seed":"half-adders"}}
{"protocol":2,"tool":"project_patch","arguments":{"session":"SESSION","guard":{"revision":0},"inspect":["check"],"ops":[{"op":"synthesize_circuit","name":"Table","alias":"adder","inputs":["A","B"],"outputs":["Sum","Carry"],"table":{"Sum":"0110","Carry":[0,0,0,1]},"form":"pos"},{"op":"synthesize_circuit","name":"Nand","inputs":["A","B"],"outputs":["Sum","Carry"],"expressions":{"Sum":"A ^ B","Carry":"A & B"},"basis":"nand","two_input_only":true}]}}
{"protocol":2,"tool":"circuit_equivalence","arguments":{"session":"SESSION","circuit_a":"Table","circuit_b":"Nand","strategy":"binary"}}
```

- **Create** a definition with a unique `name`. An optional `alias` lets a later `add_component` in the same patch instantiate it with `kind:"Subcircuit"` and `circuit_target_alias:"adder"`. Connect the instance by Pin name. Use a separate appearance operation to customize the symbol.
- **Replace** a definition with `replace:true` and exactly one of `circuit` (numeric ID), `circuit_alias`, `circuit_agent_id` or `owner_agent_id`. Omit `name` and `alias`. Replacement preserves the circuit identity and reuses unique one-bit Pins by label and direction. Internal gates and wires get fresh identities. Matching interfaces keep custom bindings. If internal reordering would move default ports, the old geometry becomes a custom symbol. A replacement that changes an existing parent instance’s port bindings fails atomically.

Set `style:"compact"` to reuse negated input rails and repeated product or sum terms across outputs. Shared gates are placed near the rows that use them. The default `style:"standard"` preserves the original placement. Both styles keep pin order and the 4,096-item budget. The change includes `style` when explicitly supplied.

The `synthesize_circuit` change and the planning `proposal` report `estimated_crossings` and `estimated_wires` measured on the generated sheet. `shared_terms` counts distinct reused terms and `shared_inverters` counts input inverters with multiple consumers. Use the estimates to compare styles before applying a patch.

Declare ordered `inputs` and `outputs` with 1–32 outputs. Names must be distinct across both lists, begin with a letter and contain at most 32 letters, digits or underscores. Supply exactly one specification object keyed by **every** output name with no extra keys.

| Specification | Rules |
| --- | --- |
| `table` | Use 1–12 inputs. Each column has exactly `2^n` cells. Row zero is all zeros and the **first input is the most significant bit**. With inputs A and B the rows are 00, 01, 10, 11. A string accepts `0`, `1`, `x`, `X` and `-`. An array accepts these single-character strings and integer 0 or 1. Choose `form:"sop"` (sum of products, default) or `"pos"` (product of sums) for minimization and gate generation. |
| `expressions` | Use 1–32 inputs. Each value is a Boolean expression up to 16,384 UTF-8 bytes. Use input names, 0, 1, parentheses, `~`, `&`, `^` and `|`. Omit `form`. Synthesis uses the parsed expressions directly without materializing the truth table. |

Both modes default to `basis:"standard"` and `two_input_only:false`. Choose `"nand"` to lower logic to NAND gates. Set `two_input_only:true` to limit fan-in to two. Work and size limits, including the 4,096-item circuit limit, can reject a build with `resource_limit` before publication.

The patch change or plan proposal gives `circuit`, `circuit_agent_id`, `name`, `replaced`, `mode`, effective options and `counts` for `components`, `pins`, `gates` and `wires`. The ordered `inputs` and `outputs` contain each Pin’s `name`, `id`, `agent_id` and `position`. Each output also reports the formatted `expression` used before gate conversion. A plan builds the full candidate. Replay its `resolved_op` after the same prefix in the same session with `guard.revision` set to `base_revision`.

A table don’t-care (`x`, `X` or `-`) lets the minimizer choose either binary value. Different covers can disagree there. [Binary equivalence](#filter-rows-and-compare-interfaces) compares the completed circuits on every assignment, including those rows. Compare only specified cells with `simulation_truth_table` when the remaining values are unconstrained. Four-state simulation assigns separate meanings to X and E, and a binary proof gives no guarantee about them.

### Extract and review groups

An extraction completes within one operation. Choose `appearance:{"kind":"default"}` for the native interface or a package of `set_appearance` fields such as `appearance:{}` for an automatically sized labeled box. Supply it on every `extract_subcircuit` and each explicit `auto_partition.groups[]` entry. The host creates the child and its Pins, installs the symbol, places the instance and routes and verifies both sides. Later `set_appearance`, `update_appearance` and `reset_appearance` edits preserve the parent wire coordinates even when they immediately follow the extraction.

A cut validates the prefix independently, including final route constraints. Planning, preview and commit use the same normalized source graph. All group members and boundary witnesses resolve there before any component moves. Instances reserve space in group order on the same parent before routing starts. Explicit positions must fit exactly. A collision returns `placement_blocked` with bounds and blockers.

For a nonempty cut, append the reply’s **`resolved_op`** to the unchanged prefix. Keep `proposal` for inspection. The resolved edit retains scoped selectors, explicit group membership, package choices, placements, Pin positions and boundary decisions. Its `approval` checks the session, base revision, typed prefix, operation and external inputs, including ROM files read by the prefix and recorded plugin paths and contents. A changed group subset, order, routing policy or input requires a new plan. This is an optimistic check. It neither locks files nor reserves IDs. A stale approval returns `conflict` if the prefix still runs. A broken prefix can fail earlier.

- Review `candidate_ids`, `moved_components`, `boundary_pins`, `position`, `bounds`, `ports`, `symbol`, `slots` and the optional package `recipe`. For partitions these fields are in `extracted[]`. Each boundary lists the original `endpoint`, `inside` and `outside` contacts, substituted `inside_endpoints` and `outside_endpoints`, instance contact, guides and Pin bindings. `inferred_fields` follows the boundary list. On custom packages `generated_pins` lists Pins with automatically placed slots. These diagnostics can change on replay because the resolved operation supplies the decisions explicitly. `drivers` includes source and destination bit indices, Splitter contributions and pulls. The transaction shares a limit of 32,768 driver and pull records across all cuts and groups.
- A shared parent net routes once. `parent_link` identifies the owning group and boundary by zero-based index. Supply at most one `outside_guide` for that net. Its group owns the link, otherwise the first incident group owns it. A guide must address the substituted contacts.
- The pre-route `budget` separates `selected_components`, `generated_pins`, `external_ports` and `internal_wires`. Unknown `routed_wires` and `routed_tunnels` are null. Planning checks the structure and guide syntax. A preview can still return `route_blocked` or exceed a budget. The host rechecks routed child counts, hierarchy and encoding limits. Inspect `child_after`, parent `after`, `wires`, `tunnels` and both `routing.inside` and `routing.outside` for net outcomes and summaries. On failure inspect `op_index`, `group_index`, `boundary_index`, `side` and the guide path where applicable.

### Infer groups before applying a partition

Supply disjoint, nonempty `groups` to any partition patch, including a dry run. To infer them in `project_plan`, omit `groups`, choose a top-level `appearance` and set `policy.subcircuits.auto_subcircuits:true` or either limit.

```jsonl
{"protocol":2,"tool":"project_plan","arguments":{"session":"SESSION","op":{"op":"auto_partition","circuit":1,"appearance":{"kind":"default"},"policy":{"subcircuits":{"max_external_ports":8}},"eligibility":{"include_kinds":["LED"],"exclude_kinds":["Clock"]}}}}
```

`max_components_per_sheet` accepts 16–2000 and `max_external_ports` accepts 2–128. Enabling either threshold or the flag applies both limits to each child, including generated components. The missing values default to 128 components and 32 ports. Both values appear in `limits`. Explicit groups without a flag or limit have `limits:null` and still obey project limits. `name_prefix` defaults to `Block`, producing `Block_1` and subsequent unused names.

The safe defaults leave interface Pins, annotations, Tunnels, controls (including clocks and keyboards), displays, probes and plugins in the parent. Adjust inference with `eligibility.include_kinds`, `exclude_kinds`, `include` and `exclude`. Use catalog kind names and scoped component selectors. Unknown kinds, repeated selectors and conflicting choices fail. Inclusion only grants eligibility. To require membership use explicit groups. Text and Frame have no electrical edges and need explicit membership. Pins always stay in the source. Keep all Tunnels sharing a nonempty label together. `impacts` reports the relative instance path and UI or scope change for moved controls, displays, plugins, annotations and Tunnels. Plugin instances retain their real module dependencies.

Inference starts with the lowest remaining ID and follows weighted edges between successive eligible members of each net. The weight is 1 plus 1024 divided by the number of distinct components on that net, rounded down. Higher accumulated scores win, then lower IDs. Each attempt takes the longest fitting prefix with at least two components. Review `inference.weights`, the seed and ordered candidates with `failed_budgets` in `inference.attempts`, and per-component `exclusions`. An empty proposal has no `resolved_op`.

The following examples beginning with `{"op":...}` are individual edits. Place them in the `arguments.ops` array of `project_patch` and send the complete Protocol 2 envelope.

In either `extract_subcircuit` or an explicit partition group, choose each cut net at most once by any original endpoint. The first example assumes a NOT Gate between Pins `a` and `y`. The second changes one binding on an existing custom symbol.

```jsonl
{"op":"extract_subcircuit","circuit":1,"name":"Cell","components":[{"alias":"g"}],"position":[140,80],"appearance":{"width":100,"height":60,"title":"U"},"boundaries":[{"endpoint":{"alias":"a","port":0},"bits":1,"output":false,"label":"D","pin_at":[100,100],"symbol_at":[0,20],"inside_guide":{"waypoints":[{"x":150}]},"outside_guide":{"waypoints":[{"x":60}]}},{"endpoint":{"alias":"y","port":0},"label":"Q","symbol_at":[100,20]}]}
{"op":"update_appearance","circuit":2,"bindings":[{"pin":{"id":2},"position":[0,40]}]}
```

Declare `bits` (1–32) if no terminal specifies a width and `output` if neither side drives. True means the child drives the parent. Supplied values must agree with known widths and drivers. Opposing drives, incompatible widths and duplicate bindings reject the cut. No bidirectional interface is inferred.

`pin_at` uses child coordinates and `position` uses parent coordinates. `inside_guide` starts at the generated Pin, `outside_guide` at the instance contact. Use literal grid coordinates, the usual `waypoints` or `trunk`, `route_mode` and `corner`. Use a trunk for multiple contacts, up to 63 per side. Guides require wires. A package takes the child as implicit target. `symbol_at` reserves a slot in the package’s `drawing` coordinates. To mix explicit slots with automatic placement set `appearance.require_all_pins` to false. Bind each Pin only once, through its boundary or the package’s `ports`. Native default interfaces have no editable slots.

### Edit symbols and bindings

- `set_appearance` generates a rectangular package. To overwrite existing custom shapes, explicitly pass `replace_artwork:true`. Its omission or false value protects the drawing. Use grid dimensions from 20 through 2000. Each entry in `ports` selects one local Pin by `id`, persistent `agent_id`, batch `alias` or unique `label`. Supply either an exact boundary `position` or a `side` with optional `offset` along the edge. Exact slots are reserved first.
- Omitting `ports` generates all slots. Supplying a list, including an empty list, defaults `require_all_pins` to true. Missing Pins produce `missing_pins`. For a partial list, pass `require_all_pins:false`. The change reports all resolved `slots`, the effective option and `generated_pins` for every automatically assigned position.
- A `set_appearance` change or package creation proposal returns `recipe` with resolved dimensions, title, colors, label setting and side/offset assignments by local Pin ID. Keep the recipe in your generator for reuse. A blank title stays empty. Native files store structural artwork and bindings only.
- `update_appearance` always preserves existing shapes, anchor, facing and omitted bindings. Remove the old `preserve_artwork` argument. Supply nonempty `bindings` on custom artwork. Each binding takes a Pin selector and exact editable drawing `position`. Positions and anchor must be on the 10-unit grid within ±1,000,000. The complete set of positions must be distinct. Swapping two slots in a single operation is valid.
- On a default symbol, `update_appearance` requires `materialize_default:true`. This fixes the editable default rectangle and curve as custom artwork. Explicitly bind every Pin flagged `requires_replacement` in [the snapshot](#inspect-a-symbol-before-placement). An empty list works only for materialization with no required replacements. Review `default_appearance` for the original coordinates and `materialized_default` for the outcome.
- `reset_appearance` explicitly discards the custom symbol and restores the default interface. All three operations leave parent wires in place. Plans and changes give the resulting `symbol` geometry, complete `slots` and changed `parent_contacts` across every parent instance. Inspect these contacts for lost or newly coincident connections.

When adding or removing Pins, the host reconciles custom bindings without moving surviving slots or changing text. Pin edits and symbol operations report `binding_changes` with `pin`, `before` and `after` in drawing coordinates. A null endpoint denotes an added or removed binding. Join `identity.operations` paths such as `binding_changes[0]` and `parent_contacts[0]` to the corresponding change. For the final normalized document, inspect `diff.fields`, `diff.coverage.complete` and each sheet’s `parent_contacts`. For errors, use `field_path` with the available `circuit`, `selector`, `pin`, `conflicting_pin` or `missing_pins`.

### Resolve coordinates in patch order

Use a literal `[x,y]` or an object with both `x` and `y` for placement, moves, checked and raw wire endpoints, waypoints and trunk vertices. Each object axis is an integer or an expression. A single-axis corridor accepts an expression in place of its integer.

```jsonl
{"op":"add_component","circuit":1,"kind":"NOT Gate","alias":"src","position":[100,100]}
{"op":"add_component","circuit":1,"kind":"NOT Gate","alias":"next","position":{"x":{"of":{"alias":"src"},"feature":"visual.right","delta":40,"self":"bounds.left","snap":"ceil"},"y":{"of":{"alias":"src"},"port":"out","self_port":"in0"}}}
{"op":"connect_ports","circuit":1,"from":{"alias":"src","port":"out"},"to":{"alias":"next","port":"in0"},"waypoints":[{"x":{"of":{"alias":"src"},"feature":"visual.right","delta":20,"snap":"ceil"}}]}
```

`of` selects one component by `id`, `agent_id`, earlier `alias` or unique `label` on the same sheet. Choose exactly one `port` (index or routing name) or `feature`. Use `anchor`, or a `bounds.` or `visual.` feature with `left`, `right`, `center_x` for x and `top`, `bottom`, `center_y` for y. On component placement or movement, specify `self` with a feature or `self_port` with a port to attach that part of the rotated symbol. The default attachment is its anchor.

The host computes the target coordinate plus signed `delta` (default 0) minus the rotated attachment offset. Only `snap:"floor"`, `"ceil"` or `"nearest"` rounds the result to the 10-unit grid. Nearest ties go toward positive infinity. Omission or `"none"` requires exact alignment. Each expression adds an `alignment` record with `field`, `axis`, resulting `anchor`, `target` including delta, `achieved` and `rounding_delta`. Unresolved or ambiguous references fail. Off-grid and out-of-range errors include the axis and nearest legal values within ±1,000,000.

### Program document data

```jsonl
{"op":"write_rom","circuit":1,"target":{"id":5},"address":4,"mode":"overlay","words":[3,"0xf"]}
{"op":"edit_pla","circuit":1,"target":{"id":6},"cells":[{"plane":"and","row":0,"column":1,"value":"inverted"},{"plane":"or","row":0,"column":0,"value":true}]}
{"op":"set_circuit_label","circuit":1,"text":"Decoder","up":"north","font":{"size":14},"color":[20,35,50]}
```

- `write_rom` takes a starting address and exactly one of `words` (1–4096 unsigned values fitting the width) or `hex_path` (a `v2.0 raw` file under the host path policy, up to 8 MiB). Choose `overlay` to keep unspecified words or `replace` to clear the image first. Explicit zero runs overwrite data. The change reports `count`. Check failures for `word_index` from zero, `address`, `capacity`, `data_bits`, `max_word` and applicable limits. ROM snapshots retain the existing change-point format and 65,536-boundary budget. Live memory writes remain RAM-only.
- `edit_pla` changes only the supplied cells. Rows index terms from zero. Columns index inputs for `and` (`disconnected`, `direct`, `inverted`) or outputs for `or` (boolean). Errors include `cell_index`, plane, row, column, dimensions and `max_dimension`. Complete term-major planes still use `update_component`.
- Both data operations use the same component selectors as `of`. `set_circuit_label` edits the definition's label. Omitted text, direction, font properties and RGB color are preserved.

### Constrain placement

`layout_circuit` operates on one circuit at its point in the patch. The default `wire_action:"reject"` protects wired sheets. A rejection identifies `circuit`, `wire_count` and `field_path:"wire_action"`. Choose the wiring action separately from the graph used to order components.

| `wire_action` | Effect |
| --- | --- |
| `reject` | Place components only on a sheet with zero wires. |
| `keep_coordinates` | Keep existing segments, coordinates and IDs. Moving terminals can detach them, join a wire interior or connect two crossing wires. Review `wire_warning` and `contact_changes` before applying. |
| `clear` | Capture the selected graph first. Remove all wires only when placement succeeds. Route separately afterward. |

Omit both `connectivity` and `nets` for `physical` connectivity, including wires, coincident terminals and named tunnels. Supplying `nets` selects `explicit`. Each group has 2–64 endpoints and each terminal can occur only once. An empty list supplies zero edges. Explicit mode requires the list and other modes reject it. Use `contacts_only` for the graph the sheet would have without wires, including coincident terminals and matching tunnel names. Use `none` to ignore all connections. To migrate a generator that cleared wires before inference, choose `contacts_only` or supply its endpoint groups.

The following edit places the gate first in logical level 2, keeps its X coordinate and reserves the input at its current anchor. It assumes the aliases from the proposal example.

```jsonl
{"op":"layout_circuit","circuit":1,"nets":[[{"alias":"a","port":0},{"alias":"g","port":"in0"}]],"pinned":[{"alias":"a"}],"partial_columns":[{"index":2,"members":[{"alias":"g"}]}],"lock_x":[{"alias":"g"}],"text":"header","single_fanout":{"mode":"nearby_or_flow","distance":30,"offsets":[0,-40,40],"rotate":true}}
```

- Use `columns` for exhaustive left-to-right order. Each nonempty column lists rows top to bottom. Cover every unpinned component once, including Text, Frame and Callout. An omission returns all missing IDs in `details.component_ids`, each `id`, `kind` and `label` in `details.omitted`, and a repair suggestion in `details.hint`. Alternatively, use `partial_columns` with distinct indices from 0 through 4095 and nonempty `members`. Each list runs first at its level. Unlisted flow components retain their inferred order after listed members are removed. Empty levels keep their logical indices without taking horizontal space.
- `lock_x` and `lock_y` independently fix current anchor coordinates. `pinned` fixes both and facing, removes the component from flow and reserves its body. Use `keep_facing` to block rotation independently. Select by `id`, `alias` or `agent_id`. Duplicate selectors in one constraint, out-of-scope components, pinned column members and redundant axis locks on pinned components fail.
- `text` defaults to `keep`, leaving unlisted Text, Frame and Callout annotations fixed. `header` reserves a row above flow. `flow` includes annotations in graph order. Listed annotations follow the requested column.
- `single_fanout` defaults to `flow`. For an unpinned Constant, Power or Ground driving just one consumer terminal, `nearby` requires an available offset by that terminal. `nearby_or_flow` permits fallback. A listed source has an assigned row and conflicts with required nearby placement. The object form above shows the defaults for the optional parameters. Use a positive distance and 1–64 distinct perpendicular offsets, all multiples of 10 with magnitude at most 1,000,000. The target port’s outward side resolves corner ties. Trials follow array order with offsets perpendicular to that direction. `rotate:false` preserves facing.

The default `origin` is `[40,40]`. `column_gap` and `row_gap` default to 100 and 60 and accept multiples of 10 from 20 to 1000. The solver reserves space backwards from locked positions, then advances past occupied rectangles. Locks can shift the starting point. Anchors use the 10-unit grid and inclusive rotated body and terminal bounds must stay within ±1,000,000. External labels are excluded by default. Search stops after 33,554,432 probes, including relative constraint checks. A failed placement leaves the sheet unchanged. Inspect `field_path`, `component_ids`, `selector_paths`, `axes`, `bounds` and `layout_search` for the conflict and limits.

Compare `inferred_columns` with `ordered_columns` and `empty_levels`. `displaced_edges` lists graph edges as `[from_id,to_id]` when the relative order of their assigned levels changes, including a split or newly shared level. Feedback groups start together. Four alternating barycenter sweeps break ties by component ID. `tie_break` records these choices. Each placement gives the previous and actual anchor and facing, inclusive bounds, effective locks, `reason`, `obstacle`, `nearby_target`, `nearby_offset` and `fallback_reason`. Compare `inferred_column` and `inferred_row` with zero-based `column` and `row`. Components outside the assigned ordering have null indices there. Each contact change groups terminal pairs `[component_id,port_index]` by fixed `position`, with incident wire IDs in `wires` and terminal lists in `before` and `after`.

#### Align and distribute components

This edit keeps the first Pin at its current position and places two more Pins below it. All three anchors share one X coordinate.

```jsonl
{"op":"layout_circuit","circuit":1,"pinned":[{"alias":"a"}],"align":[{"axis":"x","members":[{"alias":"a"},{"alias":"b"},{"alias":"c"}]}],"distribute":[{"axis":"y","mode":"pitch","spacing":80,"members":[{"alias":"a"},{"alias":"b"},{"alias":"c"}]}],"avoid_labels":"measured","keepouts":[[[400,0],[500,300]]]}
```

Each constraint takes at least two distinct `members` selected by `id`, `agent_id` or `alias`. A component may belong to several constraints. Use `axis:"x"` for horizontal coordinates and `axis:"y"` for vertical coordinates.

- `align` matches the selected `edge` of every member. Choose `anchor` (default), `min`, `center` or `max`. Edges and centers use the current placement bounds. A pinned member or an axis lock fixes the shared coordinate. Incompatible fixed coordinates and edges that cannot coincide on the anchor grid fail.
- `distribute` advances in member order. Use `spacing` from 10 through 1000 in steps of 10. The default `mode:"pitch"` fixes the anchor step exactly. With `mode:"gap"`, each minimum edge clears the preceding maximum edge by at least the specified distance. Anchors round outward to the grid.
- Relative groups reserve their space before ordinary flow. Explicit column and row order still applies. Relative sources have assigned positions and cannot also require `nearby`. Contradictions, positive spacing cycles and blocked groups fail atomically. Inspect `selector_paths` and `component_ids` to find the participating selectors.

#### Reserve space and avoid labels

`layout_circuit`, `route_nets`, `connect_ports`, `connect_net` and `reroute_nets` accept both options below, including in `project_plan`. Routing also accepts them in `policy`. An operation-level value overrides the corresponding policy field, so `keepouts:[]` clears inherited rectangles.

- `keepouts` is a list of inclusive world rectangles `[[min_x,min_y],[max_x,max_y]]` within ±1,000,000. Both minima must be at most their maxima. Corners may lie between grid points. Placement checks every reserved bound, including pinned components. New route segments cannot touch a rectangle. A rectangle containing or touching a requested terminal is exempt for that net alone so the terminal can exit.
- `avoid_labels` defaults to `none`. Choose `estimated` for deterministic core estimates or `measured` for the same host-dependent ink boxes as `project_metrics` with `labels:"measured"`. Placement extends body and port bounds to include text. Routing avoids each label separately. Existing wires stay in place unless selected for rerouting. Check `layout.label_overlaps` and `layout.wire_label_collisions` with the same metrics mode.
- Route failure samples identify `keepout` or `label_keepout` with world `bounds`, a conflict `point` and the attempted `segment`. Label rejections also identify the owner in `component_id` and contribute to `blocker_summary.top_components`. Direct paths fail on a blocked segment. Guided searches may find a detour.

Routing operations accept `label_policy` only with `avoid_labels:"estimated"` or `"measured"`. The default `"hard"` keeps the inclusive document rectangles and requested-terminal exemption above. Choose `"soft"` to include static text such as Splitter branch captions, Frame badges and interface artwork. The router uses outward-rounded world boxes. Static inspection can exclude a hit when the wire clears the fractional ink bounds. Component bodies, user rectangles, reserved port escapes and electrical contacts keep their usual protections.

Soft text charges once per entry plus the length inside the box. A positive-length intersection with unrelated text costs 48 plus three times the distance. Own text costs 8 plus the distance. A point touch alone is free. Only the connected branch or a uniquely bound terminal owns a caption. An unbound multiport label counts as unrelated. A terminal inside its own box may escape to the first exit at zero cost. Re-entry is charged. Bending in a text box is allowed. Inspect `explanation.label_hits` for clipped segments, bounds, owner, kind, branch, port index, source, relation, distance and penalty, including free escapes.

Set `forbid_unrelated_label_hits:true` with either text source to reject a final physical net that intersects unrelated text. This independent check includes existing wires on the net and later edits in the patch. Look for `reason:"unrelated_label_hit"` and `label_hit`. Soft or tidy routing also checks proposed Tunnel labels and width captions against frozen wires, tries offsets of two through four grid steps in each direction and reserves accepted captions for later routes.

### Draw exact wire geometry

```jsonl
{"op":"add_wire","circuit":1,"from":[0,0],"to":[100,0],"contacts":[{"endpoint":{"alias":"src","port":0},"at":[0,0]}]}
{"op":"add_polyline","circuit":1,"points":[[50,0],[150,80]],"corner":"vh","contacts":[{"wire":{"id":7},"at":[50,0]}]}
```

Use the wire ID from the staged sheet in the second example. Each operation resolves its coordinates against the preceding edits. A wire is one orthogonal segment. A polyline takes 2–257 points and expands to at most 256 segments in one operation. Diagonal pairs require an explicit `hv` or `vh` elbow. Use distinct consecutive points on the 10-unit grid within ±1,000,000. Checked paths reject reversals, self-contact, overlap, body collisions and unintended electrical joins. They never detour.

List allowed contacts with a terminal selector (`endpoint`) or a wire selector (`wire`) and the exact `at` point on that item. Authorization applies to that point and net. Include endpoints, bends and interior joins. A straight perpendicular crossing of two wire interiors stays insulated unless a terminal, stop or authorized tap creates a junction there. The host previews normalization with the requested stops and rejects a missing or unauthorized join. An error rolls back the patch.

Use `add_raw_wire` or `add_raw_polyline` for intentional unchecked drawing. Both omit `contacts`, retain coordinate, elbow and segment validation, and report `collision_checks:false`. They can join existing geometry, cross bodies or overlap other segments. All four operations participate in normalization, identity tracking and the layout wire policy.

### Disconnect or reroute selected nets

Use `disconnect_net` to remove a whole logical net without looking up individual wire IDs. Use `reroute_nets` to rebuild it in place or move wired components in the same transaction. Both operations freeze unrelated wires. Each example is an independent edit on a sheet where component 2 is a wired gate.

```jsonl
{"op":"disconnect_net","circuit":1,"endpoints":[{"id":2,"port":"in0"}]}
{"op":"disconnect_net","circuit":1,"components":[{"id":2}],"remove_tunnels":true}
{"op":"reroute_nets","circuit":1,"components":[{"id":2}],"order":"optimized","policy":{"preset":"low_crossing"},"explain":true}
{"op":"reroute_nets","circuit":1,"moves":[{"target":{"id":2},"position":{"x":{"of":{"id":2},"feature":"anchor","delta":40},"y":200},"facing":"south"}],"net_overrides":[{"endpoint":{"id":2,"port":"in0"},"hard_limits":{"max_crossings":1}}]}
```

Choose one owner using `circuit`, `circuit_alias` or `owner_agent_id`. These two operations also accept `circuit_agent_id` for the persistent owner. Supply at least one selection list. Omit unused lists and optional fields. Empty selection lists and explicit nulls are invalid.

- `endpoints` selects each net touching a named or indexed port. Use an endpoint with `id`, `agent_id`, `alias` or an unambiguous `label`. The nested form `{"component":{"id":2},"port":0}` also accepts a numeric component ID.
- `components` selects every net on each component. Each reference uses exactly one of `id`, `agent_id` or `alias`.
- For `reroute_nets`, `moves` alone suffices. Each entry requires a unique component `target` and a [position](#resolve-coordinates-in-patch-order), with optional lowercase `facing`, Splitter `appearance`, `label_facing` or plexer `top_right` where supported. Every move includes all of that component’s original nets, even alongside explicit selections. Each axis reads the same pre-move sheet. A self attachment uses the new facing. Placement checks run on all destinations together. Body overlaps, collisions with frozen wires and unintended port contacts return `placement_blocked`.

Selection follows electrical junctions, co-located terminals and matching nonempty Tunnel labels within the definition. The host captures each net once. The change lists its original `net_id`, non-tunnel `endpoints`, tunnel terminals in `tunnels` and `wire_ids` under `affected_nets`. Only those wires appear in `removed_wires`. Both removal lists include the original IDs, persistent IDs and geometry. The transaction journal records removals and writes to moved positions, facings and ports.

**Disconnect** returns nets in ascending original ID order. `remove_tunnels` defaults to false. Set it to true to delete the selected nets’ Tunnel components and list them in `removed_tunnels`. Preserved matching labels still link their tunnels. All surviving ports at the same point stay connected. Each group in `retained_abutments` gives the original net ID, position and endpoints.

An optional Splitter-only `branch_permutation` lists the new zero-based index for each old branch exactly once. For example, `[1,0]` swaps two complete bit groups and their captured endpoints together. The combined port and discarded bits stay unchanged. Omitting this field preserves all branch bindings. Mux data inputs always keep their indices.

```jsonl
{"op":"reroute_nets","circuit":1,"moves":[{"target":{"id":3},"position":[300,200],"facing":"north","appearance":"center","branch_permutation":[1,0]},{"target":{"id":4},"position":[100,200],"label_facing":"west"}],"order":"optimized","explain":true}
```

**Reroute** visits endpoints first, then components, then moves, preserving list order and component port order. Nets with fewer than two non-tunnel terminals lose their old wires and appear in `skipped_nets` by original ID. By default the router includes existing tunnels at their anchors. Set `replace_tunnels:true` to remove them and route the remaining endpoints as one group per logical net. A removed tunnel cannot also move. The default [routing policy](#select-a-routing-policy) creates no new tunnels.

Each optional `net_overrides` entry identifies one selected routable net by a pre-edit `endpoint`. Supply at most one override per net. The remaining fields are the [per-net controls](#constrain-and-explain-a-route) from `route_nets`, including guides, `style`, `root`, `taps`, `tap_search` and `hard_limits`. The same 2–64 endpoint limit applies, including preserved tunnels. The change reports `moved_components`, the `rerouted_nets` count, `nets` in selection order with original `net_id`, surviving `wires`, new `tunnels` and a batch `summary`. Set `explain:true` for per-net explanations and `routing_order`. A blocked route or failed final constraint rolls back the whole patch.

Both operations support `project_plan` with `inspect:["diff","check","metrics"]`. The proposal includes the completed edit. Append the typed `resolved_op` to the unchanged prefix in the same session and use `guard.revision` set to `base_revision` for preview and commit. The resolved operation fixes the numeric owner and retains the input selectors and relative expressions. It has no extraction approval. Net IDs are local to the captured snapshot, so use terminal selectors for later edits.

### Select a routing policy

```jsonl
{"op":"connect_ports","circuit":1,"from":{"alias":"a","port":"io"},"to":{"alias":"b","port":"io"},"policy":{"tunnel_policy":"explicit"},"style":"tunnel","name":"Bus"}
{"op":"route_nets","circuit":1,"nets":[{"style":"wire","endpoints":[{"alias":"a","port":0},{"alias":"b","port":0}]}]}
```

`connect_ports`, `connect_net`, `route_nets`, `reroute_nets` and `extract_subcircuit` take `policy`. `auto_partition` takes the same options under `policy.routing`. Both sides of every extraction use that policy.

| `tunnel_policy` | Behavior |
| --- | --- |
| `never` (default) | Require wires and reject explicit tunnel style. |
| `explicit` | Permit tunnels only for `style:"tunnel"`. |
| `blocked` | Permit a tunnel only after a blocked wire search. Reject explicit tunnel style. |
| `global_only` | For automatic style, choose tunnels at or above `max_fanout_direct` (default 8 distinct endpoints). |
| `congested` | Try wires first. Allow tunnels on blockage or when a supplied soft threshold is exceeded. |
| `auto` | Consider span, fanout, crossings and blockage. Defaults are 1600 units, 10 endpoints and 14 crossings. |

`style` defaults to `auto`. `wire` always requires wires. Guides, fixed roots and pinned taps also require wires. A wire-only path rejects `name`. Explicit tunnel style is available under `explicit`, `global_only`, `congested` and `auto`. Both `zero_tunnel:true` and the `zero_tunnel` preset require `never`. Other presets are `compact`, `balanced` (default) and `low_crossing`. An empty or omitted waypoint list with only `corner:"auto"` has no effect. Explicit direct routing without a trunk requires two endpoints.

Use `max_wire_span` (100–100000) and `max_crossings` (0–500) with `congested` or `auto`. Those policies and `global_only` accept `max_fanout_direct` (2–64). `congestion_passes` accepts 1–16 (default 4). The host rejects unused policy thresholds. Use `hard_limits` for guarantees on the final physical net.

### Route parallel lanes

In `route_nets`, supply at least one net across `nets` and `bundles`. Ordinary nets come first, followed by each bundle in list order. A bundle contains 1–64 ordered wire nets. This example gives two signals vertical trunks at X = 200 and X = 190.

```jsonl
{"op":"route_nets","circuit":1,"avoid_labels":"measured","explain":true,"bundles":[{"axis":"vertical","coordinate":200,"pitch":-10,"mode":"direct","nets":[{"endpoints":[{"alias":"a0","port":0},{"alias":"b0","port":0}]},{"endpoints":[{"alias":"a1","port":0},{"alias":"b1","port":0}]}]}]}
```

Set `axis` to `vertical` for X or `horizontal` for Y. Lane `i` uses `coordinate + i * pitch`. Every coordinate must lie on the 10-unit grid within ±1,000,000. The default pitch is 10. Signed multiples of 10 from −500 to 500 except zero are valid. Reverse the pitch to match terminal order.

Each lane uses the ordinary [trunk router](#guide-a-wire). Bundle `mode:"manhattan"` (default) uses guided search, which can detour. Choose `direct` for a straight spine and direct branches. Set `corner` to `auto` (default), `hv` or `vh` on the bundle. Members accept `endpoints`, wire controls, fixed `taps` and optional `waypoints` on the root approach to its projected lane junction. Omit member `trunk`, `route_mode`, `corner`, `name` and tunnel style. Terminal order and detours can introduce crossings. Use `hard_limits.max_crossings:0` on each member when any crossing must reject the patch.

The flat `nets` results and lane errors include zero-based `bundle_index`, `lane_index` and the world `lane_coordinate`. The flat `net_index` on failure includes preceding ordinary nets. A member error points into `bundles[b].nets[i]`. Planning returns the same normalized routing proposal as a dry run using the same prefix.

### Choose a routing objective

Protocol 2 accepts `quality`, `label_policy` and `forbid_unrelated_label_hits` in the routing policy or as overrides on `connect_ports`, `connect_net`, `route_nets` (also `connect_nets`) and `reroute_nets`. Routing `quality` defaults to `"legacy"`, which ranks complete plans by crossings, segments and length. The separate boolean `metrics_options.quality` requests inspections.

```jsonl
{"op":"reroute_nets","circuit":1,"endpoints":[{"id":2,"port":0}],"quality":"tidy","avoid_labels":"estimated","label_policy":"soft","policy":{"preset":"low_crossing"},"explain":true}
```

With `quality:"tidy"` the router keeps complete legal plans, prefers fewer new tunnels and compares integer costs. Let L be wire length, B bends, X crossings, F forward backtracks and S the Manhattan distance between eligible endpoints. The cost is

```text
L + turn * B + crossing * X + max(0, 2 * L - 3 * S)
  + 2 * turn * F + boundary_hug + soft_text
```

Only two-terminal, wired, tunnel-free nets with distinct endpoint positions receive the distance and forward-backtrack terms. A peer behind the port plane contributes no forward penalty. Turn and crossing costs are 25 and 3 for `compact`, 15 and 8 for `balanced` and `zero_tunnel`, and 10 and 80 for `low_crossing`. A boundary run costs 4,000 per grid step in the final score. Search may steer around previous conflicts, then prices candidates without congestion history.

A flagged net may spend one extra crossing over its lowest legal trial for a strictly lower cost. Explicit crossing caps still apply. Before attaching later taps, the router tries shortcuts across three to five runs on new automatic legs. Legs with a crossing, forward reversal or length over 1.5 times the peer distance can try a lower crossing cost within the remaining 40,000 initial or 12,000 negotiation pops per leg. Exhaustion preserves a successful route. Ties favor fewer crossings, then stable request order and geometry. The bounded search does not guarantee a global minimum.

With `explain:true`, `score` gives the weighted terms `length`, `turns`, `crossings`, `detour`, `forward_backtracks`, `boundary_hug`, `soft_text` and `total`. Inspect `losing_score` for a discarded leg or trial when available, `retries`, `failed_constraints`, `pops_used` and sampled `windows`. The score describes the routing decision. Later patch operations can change the normalized `measured` net.

### Constrain and explain a route

```jsonl
{"op":"route_nets","circuit":1,"order":"request","explain":true,"nets":[{"endpoints":[{"alias":"a","port":0},{"alias":"b","port":0},{"alias":"src","port":0}],"root":{"alias":"src","port":0},"taps":[{"endpoint":{"alias":"b","port":0},"at":[100,40]}],"allow_reverse":false,"hard_limits":{"max_crossings":0}},{"endpoints":[{"alias":"c","port":0},{"alias":"d","port":0}],"waypoints":[[400,40]]}]}
```

`order` defaults to `request` for batches and extraction banks, preserving request order on every pass. Opt into `optimized` to schedule guides first and retry selected automatic jobs. Results stay in input order. `connect_ports` and `connect_net` accept the per-net controls and `explain` directly.

Batch routing holds the first two outward grid steps open for pending terminals on a face with port spacing of at most 20 units. `avoid_labels` also protects width captions. After search exhaustion, optimized order permits up to two attempts to route blocked nets earlier. A `low_crossing` search that spends its pop budget can retry at balanced crossing cost under the normal 40,000-pop limit. Geometry constraints and tunnel policies still apply. Recovered net entries include `recovered:true` and `recovery_strategy` of `promote_blocked_net` or `balanced_crossing_cost`.

- `forbid_dangling` defaults to false. Set it on the routing policy, operation or individual net, including a reroute override. The most specific value wins. Each `connect_ports`, `connect_net`, `route_nets` or `reroute_nets` change and each batch net returns `new_dangling_ends` (objects with `wire_id` and `point`) and `dangling_ends_added`. Batch summaries include the count. Clean routes return `[]` and `0`. The comparison uses normalized endpoints before and after that operation. A pre-existing open point stays exempt even if a split changes its wire ID.
- With `forbid_dangling:true`, a new open end rejects the patch with `route_blocked`, `reason:"dangling_wire_end"` and `dangling_ends`. Inspect `suggested_trunk` when available. It proposes moving an overrun axis inside the terminal span or trimming a fixed spine to its taps. Dry-run the suggestion to check for other obstacles.
- `root` names a selected port. The first terminal starts the tree by default. Set `allow_reverse:true` to permit reversed automatic retries on blockage. The default is false. A fixed root, pinned tap, wire guide or explicit tunnel rejects a reversal request. Extraction and partition accept `allow_reverse` for unguided bank routes.
- Each `taps` item chooses a distinct non-root `endpoint` and an exact `at` grid point or relative axis pair. Choose each selected terminal once in the 2–64 endpoints. Without a trunk, the router connects the root to the junctions in order. With a trunk, each point must lie on the resolved spine. Branches may share a tap. Omit waypoints with taps outside bundles.
- `tap_search:"reject"` (default) rejects any path reaching a different spine contact first. `"bounded"` allows up to eight retries across automatic or guided branches. A retry excludes the observed alternate contact and spends the remaining leg budget. It preserves the spine, root, taps, order and caps. Direct routes reject bounded search.
- The host rechecks the assembled graph and the final normalized net, including existing wires and tunnel links. Removed or ambiguous spine lineage, missing junctions or a later bypass reject the whole patch even if the requested point remains a wire end. Inspect `constraint_op_index`, contributing `op_indices` and `contact_proof`.
- A supplied `name` defaults to `name_mode:"exact"`. Supply 1–64 characters without surrounding whitespace or controls. An exact tunnel needs a fresh label. Each created tunnel must retain that label through normalization. If the router chose wires, the name imposes no final constraint. `name_mode:"automatic"` allows suffixing.
- `hard_limits` accepts unsigned 32-bit caps `max_crossings`, `max_wire_length`, `max_wire_span` and `max_fanout_direct`. The host measures the whole final physical net after every operation and normalization. Length sums segments. Span adds bounding-box width and height across terminals and segments. Fanout counts non-tunnel terminals, including drivers. Crossings count perpendicular interior crossings with foreign nets. These checks include pre-existing segments and later additions. Omitted caps impose no restriction. With tidy routing, an explicit policy `max_crossings` also caps the final net under any tunnel policy. Other policy thresholds remain soft.
- A violation rejects the entire patch with `invalid_edit`, `phase:"normalize"`, `constraint_op_index`, contributing `op_indices`, batch `net_index`, `trial_index`, `field_path`, `limit`, `actual` and `net_id`. Inspect up to 16 relevant `crossing_points` and 16 `segments`. Geometry failures retain the [guide diagnostics](#guide-a-wire).
- `explain:true` adds `routing_order` to a batch and `explanation` to each `nets` entry, or to the single change. Use `request_index` for the original net and `pass_index` and `trial_index` for the winning attempt. Evidence includes the effective `policy`, `order`, `endpoint_order`, `attempts`, `spine`, final `junctions`, resolved `guide`, `root` and `taps`, effective turn, crossing and search costs, reversal permission and result, `mode`, label, naming mode, `tunnel_trigger` (explicit, global fanout, span, fanout, crossings, blockage or null), `hard_limits` and final `measured` data. Join `measured.id` to the sheet's physical netlist and metrics. `wire_ids` maps segments introduced for that request to surviving normalized IDs. Different requests can share an ID after merging. A reused net can have no newly introduced segments. The host also reports this evidence for checked constraints. For hard limits or fixed choices, keep the selected ports on one net through the end of the patch. With explanation alone, later edits such as extraction can remove that net. In this case `measured` is null and `wire_ids` lists any surviving segments on the original sheet.

### Inspect a symbol before placement

Each definition includes its own `label`, `interface_bounds`, `interface_size`, `interface_ports` and `custom_appearance`. The structural `appearance` is available before any parent instance exists. Read `kind` (`default` or `custom`), lowercase `facing`, `shape_count` and ordered `ports`. Each port carries local `pin`, persistent `agent_id`, `label`, `bits`, `output` and the nearest `geometric_side`. This side is a geometry estimate. Only the original generator knows which side was requested at a corner.

| Coordinate system | Bounds and anchor | Pin coordinate |
| --- | --- | --- |
| East-facing local | `local_bounds` equals `interface_bounds`. The anchor is the origin. | `offset` |
| Displayed drawing | `drawing_bounds` and `anchor` | `drawing` uses the original custom binding. Defaults use `offset - local_bounds[0]`. |
| Editable drawing | `editable_bounds` and `editable_anchor` | `editable_drawing` equals `drawing` for custom art. Defaults use `offset + [100,100]`. |

All bounds are minimum and maximum coordinate pairs. A sole west-side Pin on a 30-unit side has `drawing:[0,15]`, `offset:[0,0]` and `editable_drawing:[100,100]`. Even though the editable position is on grid, its off-grid display position requires an explicit choice when materializing. The example keeps its original offset for Pin 1.

```jsonl
{"protocol":2,"tool":"project_snapshot","arguments":{"session":"SESSION","circuit":1,"fields":["artwork"]}}
{"protocol":2,"tool":"project_plan","arguments":{"session":"SESSION","op":{"op":"update_appearance","circuit":1,"materialize_default":true,"bindings":[{"pin":{"id":1},"position":[100,100]}]}}}
```

The optional `artwork` field requests `appearance` and adds `appearance.artwork`. Defaults have no stored shapes and return an empty list. Custom shapes appear in drawing order with `id`, `geometry` and `paint` (stroke, fill and width). The geometry contains `rect` with radius, `ellipse`, `poly` with vertices and closure flag, `curve` with control point, or `text` with anchor and font. Shape points use `{x,y}`, as in the artwork diff. Snapshots never infer a package recipe from text or paint. See the [SDK binding example](python-sdk.md#add-a-pin-to-an-existing-symbol).

### Inspect electrical evidence

Use `inspect netlist FILE.lrs --include-wires --include-bits` or set `include_wires:true` and `include_bits:true` independently on `project_netlist`. The sheet's `scope` gives the circuit ID, definition-local IDs and LSB-first ordering. Join net and wire IDs only within the same definition and revision.

- With wires, each physical `nets[]` entry lists its `net_id`, `endpoints`, tunnel names and `wires` with `id`, `agent_id`, `from` and `to`. A wire-only net has no endpoints.
- With bits, `bit_ids[i]` maps local bit i to a logical bit ID. The sheet's `aliases[]` groups shared IDs by `bit_id` with `members` containing `net_id` and `bit` across splitter branches. Mismatched nets list `widths` instead of a bit map.

Run a read-only check from the shell or against the current service session.

```sh
slew-cli inspect check examples/lumen_soc.lrs --scope hierarchy --detail all
```

```json
{"protocol":2,"tool":"project_check","arguments":{"session":"SESSION","scope":"hierarchy","detail":"cycles"}}
```

Each result echoes `scope`, including results with project errors. Omit optional arguments to use their defaults. Unknown scope values and explicit null are invalid.

| Scope | Selection and analysis |
| --- | --- |
| `definition` (default) | Check the selected circuit or every definition separately. Subcircuits are boundaries. `project_patch` and `project_plan` use this scope for `inspect:["check"]`. Cycle detail reports `conservative_local_dependencies`. |
| `hierarchy` | Start at `--circuit` or the service's `circuit`, defaulting to main. Check nets and missing plugin dependencies once per reachable definition. Trace dependencies separately for each instance. Cycle detail reports `conservative_hierarchy_dependencies`. |

Choose `--detail cycles` or `detail:"cycles"` for one witness per cyclic strongly connected component. `all` also includes port evidence. A `combinational_feedback` warning identifies the analysis root (`root_circuit_id`), involved `circuit_ids`, `instance_paths` and `cross_sheet`. A cycle's `components` belong to its outermost participating `circuit_id`. Use `members` for every qualified component. Each ordered closed `path` hop has `from` and `to` endpoints with `instance_path`, `circuit_id`, `component`, `port`, `bit` and `net_id`. Paths start at `[]` for the root and append instance component IDs. Definition witnesses show net hops between components. Hierarchy witnesses also show internal `component` transfers and directional `interface` hops between the instance port and its backing Pin.

The hierarchy graph follows splitter aliases, named tunnels and corresponding bus lanes through validated Pins. Address and control inputs can affect ROM and PLA data. Arithmetic and selection dependencies are conservative. Inspect `boundaries` for external inputs, state, interaction and opaque plugins. Inspect `coverage_gaps` for excluded nets, unsupported components and traversal failures. Expansion allows depth 32, 1,024 instances including the root, 65,536 expanded components and wires, 262,144 terminal bits and 1,048,576 dependency edge attempts. A `hierarchy_limit` or `invalid_project` error can leave traversal incomplete. Structural feedback alone cannot establish oscillation.

Choose `--detail ports` or `detail:"ports"` for endpoints with local and persistent IDs, labels, port names, routing selectors, positions and declared widths. Compact and detailed findings use `bit_indices` for affected local bits and `widths` for conflicting declarations. Protocol 2 removes the ambiguous diagnostic `bits` field. A `width_mismatch` lists `skipped_checks` and has no bit indices or aliases. Physical `opposing_pulls` checks still apply on mismatched and widthless nets. Their detailed `pulls` list identifies each resistor by component, port and value. Where mapping is reliable, `aliases` groups drivers, weak pulls and sinks across splitter branches by logical bit.

With `detail:"ports"` or `"all"`, a finding such as `unpulled_tri_state` can include `release_controls` for known local driver controls. Each record identifies the `component_id`, `control_port` index, `control_port_name` and numeric `active_level`. A unique Constant, Power or Ground drive supplies `tied_constant` (0 or 1). `constant_enabled` is true only when that value matches the active level. A variable control has no `tied_constant`. The warning remains conservative even for a fixed active select. Each record describes one control, so another control or a data condition may still release the output.

Each driver includes its component, port, source bit and `release_capability`. This describes deliberate release independently of transient unknown data. ABI 5 plugin outputs and definition-scope subcircuit outputs are always `unknown`. An open Switch, disabled controlled buffer, floating parity mode or three-state root input can release. A root poke bypasses Pin pulls.

Hierarchy checks resolve each subcircuit output bit from its child output Pin's net, including nested interfaces and parent sources feeding child input Pins. A pull or continuous driver holds the line (`never`). A floating line or a line with only releasable drivers is `possible`. A Pin pull holds an ordinary child input. A three-state child input can retain an initially floating value. An opaque source without a guaranteed drive, mismatched bridge, unresolved bridge cycle or disagreement among repeated occurrences gives `unknown`.

| Finding | Trigger on one logical bit |
| --- | --- |
| `multiple_drivers` (error) | At least two `never` drivers |
| `conditional_contention` (warning) | At least two drivers including a `possible` or `unknown` driver |
| `unpulled_tri_state` (warning) | No effective pull, at least one driver and all drivers `possible` |

Every `project_check` includes `tri_state_summary`. Its `total_warnings` counts `unpulled_tri_state` diagnostics once each. `tied_active_warnings` counts those with a proven active constant on every originating release driver. `variable_or_unknown_warnings` counts the remainder. These classifications help prioritize review and leave all warnings in place.

Even without port detail, `unpulled_tri_state` and `conditional_contention` include `release_classification` (`tied_active` or `variable_or_unknown`), `propagated` for interface transfers, and up to 64 distinct `root_sources` with `circuit_id`, `circuit_name`, `component_id`, `kind`, `port`, `release_capability` and `constant_enabled`. Only direct local control ties count. Hierarchy checks carry this evidence through bridges. Floating inputs, unproven controls and opaque plugin sources cannot establish a tie. Unknown capabilities still follow the diagnostic rules above.

Each entry in `tri_state_summary.groups` gives `classification`, `release_capability`, `root_source` (driver fields without the capability, or null for an unresolved origin), `warning_count`, sorted unique `affected_circuits` and up to eight `sample_nets` with `circuit_id` and `net_id`. A warning with several recorded originating ports appears in each corresponding group. Use the summary for the distinct count.

A mixed net can trigger both contention findings. Opposing weak pulls yield E without an active drive. An undriven arithmetic carry can use an implicit zero. Checks never insert pulls or change simulation.

### Inspect layout

To trace one store from a synthesized decoder to RAM, follow the [end-to-end SDK example](python-sdk.md#trace-a-store-from-synthesis-to-readback). It joins `project_metrics` to `project_netlist` on a single revision, reroutes the enable net and checks the live result against the edge table and a focused render.

`inspect metrics` and `project_metrics` count each selected definition once. Protocol 2 defaults to `nets="all"` and `sort="wire_length"`. Each sheet's `nets` includes isolated contacts. Rank by descending total wire length, then descending bounding-box span over terminals and wire ends, then ascending net ID. Use `sort="span"` to swap the first two keys. With `nets="top10"`, select the first ten entries of this same ranking. In both cases `top_longest_nets` gives the first ten entries independently of pagination.

Enable `--quality` or `quality:true` to compare routing geometry. The following example finds large detours while checking static captions without rendering an image.

```sh
slew-cli inspect metrics examples/pipeline-interrupt.lrs --quality --sort detour_ratio --net-limit 10 --labels measured --text-scope static
```

| Net field | Measurement |
| --- | --- |
| `bends` | Degree-two right angles away from ports. Collinear splits, junctions and unconnected crossings do not count. |
| `backtracks` | Departures along the outward port normal whose third straight run ends strictly behind the port plane. Walk from each contact, merge collinear runs and stop at branches or another contact. |
| `forward_backtracks` | Backtracks on eligible pairs whose peer is strictly ahead of the starting port. |
| `non_normal_departures` | Initial tangential or backward wire directions. |
| `detour_ratio` | `wire_length / endpoint_span`. The denominator is the Manhattan distance between two distinct terminals on a wired, tunnel-free net. Otherwise both fields are null and `detour_ineligible_reason` gives `tunnel_island`, `unwired`, `fanout` or `coincident_endpoints`. |
| `length_over_span` | `wire_length / span` including wire extrema and all contacts. Null when span is zero. |

Each field in the table is also a descending `sort` key. These keys enable quality automatically and reject explicit `quality:false`. Ratios rank by integer cross-products, with nulls last. Ties use ascending net ID. The first four counts, `eligible_pairs`, `high_detour_pairs` (ratio at least 2), `max_detour_ratio` and `max_length_over_span` cover every net on the sheet and in `totals`, even with `top10` or pagination. A maximum with no qualifying denominator is null. Each sheet's `quality_samples` holds up to 16 examples each of bends, forward backtracks, other backtracks and non-normal departures. Each gives a net ID, component and port when applicable, kind, relation, world points and up to 32 wire IDs. Route explanations reuse the final normalized net measurements in `explanation.measured`.

The result's `query` echoes the effective `nets`, `sort`, and any requested label and paging options. Omit optional arguments to choose defaults. Unknown modes and explicit nulls fail. To page the nets, start with a `net_limit` of 1 to 4096 per sheet.

```sh
slew-cli inspect metrics board.lrs --net-limit 25 --labels measured
slew-cli inspect metrics board.lrs --circuit Main --net-limit 25 --labels measured --net-cursor "$cursor"
```

```json
{"protocol":2,"tool":"project_metrics","arguments":{"session":"SESSION","circuit":"Main","net_limit":25,"labels":"measured","net_cursor":"TOKEN"}}
```

Read the sheet's `nets_total` before pagination. Use its opaque `next_cursor` as the next request's `net_cursor` until the field is absent. A continuation requires a single `circuit`, the same revision and ranking, and matching `nets`, `sort`, `quality`, `labels` and `text_scope`. You may change the page size. Omitting it on continuation gives a limit of 4096. An initial request without a limit returns the whole selection. Malformed, stale and mismatched tokens fail with `invalid_arguments`. Count each sheet's diagnostics only once. Totals cover the selected definitions, so continuing one sheet from a multi-sheet query narrows the totals to that sheet.

IDs refer to one sheet and revision. Join `project_metrics` entries by `nets[].id` to `project_netlist` entries by `nets[].net_id`. Use `include_wires:true` to include wire-only nets. The [Python join example](python-sdk.md#join-nets-crossings-and-feedback) uses `net_id(entry)` for both shapes. Match persistent identities across reloads. Each ranked net's `crossing_indices` indexes the full `layout.crossing_points` list. Each point gives sorted `wire_ids` (also in `wires`) and matching `legs` with `net_id` and `wire_id`, even if a leg belongs to a different page.

| List | What to inspect |
| --- | --- |
| `overlapping_components` | IDs `a`, `b` and the positive-area intersection `bounds`. Shared edges are allowed. |
| `wire_body_collisions` | `wire_id`, `from`, `to` and the unrelated `component_id` whose interior the segment enters. Wires ending at the component's own ports are excluded. |
| `boundary_hugging_wires` | Advisory `wire_id`, `component_id`, `from` and `to` for a segment running along any positive length of a body edge, even at its own port. Perpendicular exits and single-point corner contacts are clear. |
| `dangling_wire_ends` | `wire_id` and endpoint `point` touching no port or other wire. |
| `unconnected_ports` | `component_id`, `port_index`, `port_name`, `role`, `side` and `position` of a port touching no wire or other port. |
| `crossing_points` | `point` and the two segment IDs in `wires` at an orthogonal crossing of different nets. Its count equals `wire_crossings`. |

The first three checks use body and port bounds, excluding Text, Frame, Callout and external labels. Wire interiors count as contacts for ends and ports. `totals` sums the first five lists by name and keeps `wire_crossings` for the sixth. After fixing overlaps and dangling ends, use crossing coordinates to choose a clear corridor for `waypoints` or a shared `trunk`.

Omit `labels` or choose `none` to skip label analysis. Supply `text_scope` only with `estimated` or `measured` labels. Both modes add `layout.labels` with `space:"world"`, `included` categories, `excluded` decorations and `items`. Each item identifies its component (`id`, `kind`), `object_kind`, text in `label`, and integer `bounds`. The default `text_scope="document"` covers component labels, Frame titles, Callout labels, Text annotations, internal Button and Tunnel labels, PLA titles and separate width captions. Runtime values, pin markings, PLA dimensions, unnamed tunnel placeholders, plugin graphics and interface artwork and text are excluded.

| Mode | Source | When to use it |
| --- | --- | --- |
| `estimated` | `core_estimate` | Compare deterministic core geometry across hosts without discovering fonts. |
| `measured` | `renderer_measured` | Inspect shaped ink at `scale:1.0`, including multiline layout, alignment, rotation, style and Unicode fallback. The headless renderer reports `host_font_dependent:true` and the sheet's sorted `resolved_fonts`. Compare on hosts with matching fonts and versions. |

Measured boxes round the ink minimum down and maximum up on each axis before adding the component position. This conservative enclosure can include empty space between glyphs or lines. `layout.label_overlaps` gives owners `a` and `b` and their positive-area box intersection. `layout.wire_label_collisions` gives `wire_id`, `net_id`, `owner` and the positive-length segment clipped to that box, including edges, as `from` and `to`. Each finding records `source` and `space`. When labels are enabled, `totals.wire_label_collisions` and `totals.label_overlaps` count the findings. Electrical severity is unchanged.

For each wire-label hit, `relation` is `self_width_caption` if the wire's net touches the owner's port and the text is a width caption, `self_label` for other text on that component, or `unrelated` otherwise. The sheet's `layout` reports `self_width_caption_collisions` and `unrelated_wire_label_collisions` in either label mode. Both modes share the same width caption anchor. A clear south edge keeps its original caption. South exits move the caption to a clear edge, above a label or beside a north port column.

Choose `--text-scope static` or `text_scope:"static"` to include Splitter ranges (`branch_caption`), vertical branch markers (`branch_index`), subcircuit artwork including pin labels (`interface_text`) and clipped static plugin graphics (`plugin_text`). Frame titles and Callout labels become `frame_badge` and `callout_badge` items with padded bounds. Static labels also include `slice_range`, `reduction_op`, `actual_caption`, `expected_caption` and `enable_caption`. Width captions remain separate. Static mode excludes runtime values, symbol markings and dynamic plugin text. Check `included`, `excluded` and `incomplete_kinds` in `layout.labels` before comparing reports.

Each branch reports its world `anchor`, zero-based `branch_index` and electrical `port_index` (branch plus one). Only that port's net can produce a `self_branch_caption` hit. A different branch net is `unrelated`. Interface and plugin artwork has no electrical binding, so its hits on multiport devices are conservatively classified as `unrelated`. The layout also reports `self_branch_caption_collisions`. Estimated geometry uses core boxes and deterministic text estimates for the additional kinds. Measured static items report fractional `ink_bounds` after rotation and clipping, plus `badge_bounds` for Frames and Callouts. Intersections use those fractional boxes before rounding results outward. Both scopes use text enclosures, so whitespace between glyphs can contribute to a hit.

### Guide a wire

Use `waypoints` for an ordered path between two ports or `trunk` for a shared wire with 2–64 endpoints. Set the guide on `connect_ports`, `connect_net` or an individual net in `route_nets`. These examples assume earlier operations created the aliases.

```jsonl
{"op":"connect_ports","circuit":1,"from":{"alias":"a","port":0},"to":{"alias":"b","port":0},"waypoints":[{"x":80},{"y":120},[200,160]],"route_mode":"direct","corner":"hv"}
{"op":"connect_net","circuit":1,"endpoints":[{"alias":"clk","port":"out"},{"alias":"r0","port":"clk"},{"alias":"r1","port":"clk"}],"trunk":{"y":40}}
{"op":"route_nets","circuit":1,"nets":[{"endpoints":[{"alias":"src","port":0},{"alias":"d0","port":0},{"alias":"d1","port":0}],"trunk":{"x":300}},{"endpoints":[{"alias":"c","port":0},{"alias":"d","port":0}]}]}
```

- All coordinates must be multiples of 10 within ±1,000,000. A `trunk` of `{"x":300}` runs vertically and `{"y":40}` runs horizontally. The spine spans the outermost taps. An explicit polyline such as `"trunk":[[80,40],[80,160],[200,160]]` keeps both ends and takes 2–32 points with at least two distinct locations. Taps target the nearest point along the routed spine.
- `waypoints` accepts up to 32 exact points `[x,y]`, vertical corridors `{"x":80}` or horizontal corridors `{"y":120}`. Each corridor runs to the next point, perpendicular corridor or destination. Separate parallel corridors with a point or a perpendicular corridor. Omit `waypoints` when using a trunk.
- `route_mode` defaults to `guided`. A* visits the resolved points in order. `corner` defaults to `auto`, while `hv` and `vh` favor horizontal and vertical starts respectively. In `direct` mode each leg runs straight or uses one elbow in the specified order. With `auto`, the router favors the clear elbow, then outward port directions. Horizontal first breaks a tie.
- Automatic search first avoids running along outlines and prefers one 10-unit step straight out from each port before turning. A wider search heavily penalizes outline runs. A congested batch can retry with less clearance after exhausting a search budget or exceeding the sheet item limit. Fixed geometry can also force a run along an outline. Review `project_metrics` or set `project_render` to `"overlays":{"layout":["boundary_hugging_wires"]}`. These findings leave electrical warning and error counts unchanged.
- In the desktop editor, Wire and Select use the same elbow for preview and commit, including endpoint drags. The two bends are compared for body interiors, outlines and outward port directions in that order. Hold Shift to choose the other bend.
- Guided taps and corridor segments start straight and can detour around obstacles. Direct routing rejects a blocked segment. Guides require wires and exclude `style:"tunnel"` and `name`. With `order:"optimized"`, guided nets are planned first and stay fixed during batch retries. A blocked guide fails even with tunnel fallback enabled.
- Use [patch failure attribution](#interpret-a-patch-failure) to relate the failing field, contract and geometry to the submitted edits.
- For routing errors, inspect available `circuit`, `ports`, `endpoint_index`, `waypoint_index`, `net_index` and `blocked_nets`. Indices are zero-based and net indices refer to original request order. `leg` describes the attempted path. A search destination alone cannot establish a collision. Direct failures may identify a `conflict_point`. For invalid coordinates that field identifies the rejected input.
- `route_blocked` distinguishes proven contact (`body`, `body_boundary`, `foreign_contact`, `turn_on_wire`) from `window_exhausted`, `budget_exhausted` and `tap_search_exhausted`. `invalid_route` can identify an invalid guide or a `candidate_bypass`. Exhaustion describes the search that ran. Pair failures use `from` or `to` for endpoint fields. Cut errors include the available `group_index`, `boundary_index`, `side` and nested `field_path`.
- For a failed tunnel stub, start with `error.details.stub`. It identifies `component`, `port` and `point`. Each of `east`, `south`, `west` and `north` in `directions` gives `"free"` or a reason and obstruction point with available component or wire ID. `free_directions` describes only the first 10 units. A tunnel label may still be blocked. Optional `min_clear_offset` and `clear_direction` identify the shortest viable longer stub found at 50–80 units. These probes give advice only.
- `placement_blocked` identifies a failed replacement instance placement. The host checks one explicit position without moving it. Automatic placement tests at most 1,201 distinct grid positions within Manhattan distance 240 of its starting point. Evidence includes `bounds`, `position` and `radius`.
- For blocked automatic searches and stubs, read `blocker_summary` even when `truncated` is true. It gives `reason`, `blocked_port_directions`, sorted zero-based batch indices in `affected_neighbor_nets` and an actionable `suggestion`. `top_components` ranks up to eight obstacles by descending `hits`, then `component_id`, with each `kind` and `bounds`. Counts include rejected contacts beyond the raw sample limit.
- Inspect `attempts`, `windows`, `pops_used`, `rejected_alternatives`, `contact_proof` and `blockers`. Empty arrays indicate absent samples. Routing retains up to 32 probes, placement up to eight attempts and either up to eight blockers. `candidate_count`, `blocker_count` and `truncated` describe the totals and sample limits. IDs can refer to temporary trial geometry.

The [Python SDK](python-sdk.md) provides `via_x` and `via_y` for corridors. Its wire and polyline helpers use the same [checked and raw operations](#draw-exact-wire-geometry).
