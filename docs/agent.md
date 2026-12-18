# Headless Agent reference

[Project README](../README.md) | [Example walkthrough](../examples/agent/README.md)

## CLI and MCP

The examples assume `logisim-agent` is on your PATH. From an extracted archive, use `./logisim-agent` on Linux or macOS and `.\logisim-agent.exe` on Windows.

Release packages include the headless `logisim-agent` binary. Build it from source with `cargo build --release --locked -p logisim-agent`. For production MCP clients, use `logisim-agent` with the arguments `--root /work/project mcp`. The same root can be used in the JSON CLI.

```sh
logisim-agent --root /work/project mcp
logisim-agent --root /work/project project open --path examples/course/redirect-pipeline.lrs
logisim-agent --root /work/project settings get --config preferences.json
logisim-agent project catalog
logisim-agent settings catalog
logisim-agent settings get --config /path/to/preferences.json
logisim-agent settings patch --config /path/to/preferences.json --ops edits.json --dry-run
```

Choose an existing directory managed by trusted local processes. With `--root`, relative project, configuration, memory image and CLI `--ops` paths start there. The agent checks absolute paths, symbolic links and save sidecars before file I/O. An escape returns `path_outside_root`. Without the option, relative paths start in the working directory and absolute paths are unrestricted. Plugin dependencies recorded in a project follow the project's existing resolution rules.

MCP negotiates `2024-11-05`, `2025-03-26`, `2025-06-18` and `2025-11-25`. It returns the requested revision when supported and offers `2025-11-25` otherwise. In `tools/call`, read `result.isError` for the tool outcome. Both `structuredContent` and the JSON text in `content[0].text` carry the CLI envelope, including the error code and details on failure. Malformed requests, unknown tools and handshake errors use top-level JSON-RPC errors. A one-shot CLI command prints a top-level `ok:false` envelope and exits unsuccessfully on failure.

## Portable settings

An edits file such as `{"ops":[{"key":"appearance.theme","value":"dark"}]}` changes portable v19 preferences. Set `appearance.color_scheme` to `default`, `ayu`, `gruvbox`, `nord`, `catppuccin` or `solarized`.

An operation on `appearance.custom_colors` replaces both modes together. Read the current object first to preserve other colors. For example, `{"light":{},"dark":{"canvas":"#181825","signal_high":"#A6E3A1"}}` customizes Dark only. The catalog lists all slot names.

Set `expected_sha256` to the `source_sha256` from the get response to require that exact revision. Use `--apply` to commit. The desktop and agent coordinate atomic updates using a sibling `.lock` file. Recent files, window geometry, panel layout and the local plugin directory stay in the host configuration.

The desktop and Agent accept the retired `simulation.mode` and `plugins.wasm_engine` keys in v17 files and omit them on save. Neither is available in the settings catalog or for patching. The desktop uses Stable, with event propagation for circuits that fail preflight and for paused single steps. Choose the Agent session mode independently with `simulation open --mode auto|stable|event` or the `mode` parameter of MCP `simulation_open`.

The Agent accepts only Wasmtime ABI 4 plugins. In `simulation_state`, `wasm_engine` is `wasmtime` and `engine` identifies circuit propagation. Sessions reuse compiled code while keeping their simulation and plugin state separate.

## Project sessions

For a circuit, run `logisim-agent cli` and send one JSON object per line in the same process. Each process can hold 64 open project sessions. At the limit, `project_open` returns `session_limit`. Use `project_close` to free a slot.

MCP executes requests in arrival order within each project session. Independent sessions can run concurrently. Simulation within each circuit remains single-threaded. Match replies by JSON-RPC ID. Settings operations and CLI line requests execute sequentially.

Start in the extracted package or repository root. Replace `ID_FROM_OPEN` with the returned `data.session_id` before sending each subsequent line. The final request closes the session.

```jsonl
{"tool":"project_open","arguments":{"path":"examples/agent/counter.lrs"}}
{"tool":"project_snapshot","arguments":{"session":"ID_FROM_OPEN"}}
{"tool":"simulation_open","arguments":{"session":"ID_FROM_OPEN"}}
{"tool":"simulation_state","arguments":{"session":"ID_FROM_OPEN"}}
{"tool":"project_close","arguments":{"session":"ID_FROM_OPEN"}}
```

CLI and MCP expose the same 23 operations. Use `logisim-agent --help` or MCP `tools/list` for their names and schemas. Use `logisim-agent simulation run --help` for one command. The project snapshot covers every circuit definition. Simulation state includes signals from the active root instance, clock and propagation counters, diagnostics and plugin status.

| Group | Tools |
| --- | --- |
| Settings | `settings_catalog`, `settings_get`, `settings_patch` |
| Catalogs | `project_catalog`, `plugin_catalog` |
| Projects | `project_open`, `project_snapshot`, `project_patch`, `project_save`, `project_convert`, `project_close` |
| Simulation | `simulation_open`, `simulation_state`, `simulation_set_enabled`, `simulation_set_input`, `simulation_plugin_action`, `simulation_step`, `simulation_settle`, `simulation_tick`, `simulation_run`, `simulation_memory_read`, `simulation_memory_write`, `simulation_reset` |

## Controlling a simulation

Open the simulation with `mode` set to `auto` (default), `stable` or `event`. Auto and Stable try compiled propagation and report a preflight fallback in `fallback_reason`. A runtime fault pauses execution. Opening the same session again returns `created:false` and its current mode and state. Saving the project retains the simulation. An applied project change invalidates it, and closing the session releases it.

Open a project with an input and a clock before sending these argument arrays to the same `logisim-agent cli` process. Replace `ID_FROM_OPEN` with the open session ID and `1` after `--id` with an input ID from its snapshot.

```jsonl
["simulation","open","--session","ID_FROM_OPEN","--mode","event"]
["simulation","enable","--session","ID_FROM_OPEN","--enabled","false"]
["simulation","set-input","--session","ID_FROM_OPEN","--id","1","--value","1"]
["simulation","step","--session","ID_FROM_OPEN"]
["simulation","settle","--session","ID_FROM_OPEN"]
["simulation","tick","--session","ID_FROM_OPEN"]
```

Select a root input with exactly one of `id`, `agent_id` and `label` (CLI `--id`, `--agent-id` or `--label`). Input Pins, Switches and DipSwitches accept unsigned values within their control width. Three-state input Pins also accept `--unknown`. Enabled inputs propagate immediately. Pausing leaves pending work for a single event batch (`step`), full propagation (`settle`) or resumption (`enable --enabled true`). A `tick` requires a settled network and advances exactly once, including propagation. A clockless hierarchy returns `no_clocks`, and pending work returns `not_settled`. Only `tick` and `run` advance the clock. Reset restores initial signals and reports zero ticks and steps at the settled reset boundary. The single-action controls above and reset return `action`, `changed` and the resulting `state`.

### Selecting signals and instances

With just `session`, `simulation_state` returns the original full root state. Supply `path` to inspect one instance. The response adds the resolved `path` and `circuit` (ID, agent ID and name). A path starts at the root and contains up to 32 subcircuit instance IDs, component agent IDs, instance labels or circuit names. For example, `["CPU","ALU"]` and `[12,34]` can identify the same instance. Each number is local to its containing circuit.

Use `watch` on `simulation_state` or `simulation_run` to read only selected ports. Both `watch` entries and `until.target` accept a numeric ID, a `c-…` agent ID, a label, an absolute string such as `"CPU/ALU/Result"`, or an object with exactly one of `id`, `agent_id` and `label`. Object targets can also specify `path` and a zero-based `port`. The default port is the first output, or port 0 on a component without outputs. A bare target uses the request's `path` (default `[]`). An explicit target path starts at the root. Use an object for a literal label containing a slash.

Labels are case-sensitive after trimming whitespace. An ambiguous label or instance name returns `ambiguous_target`. Pick an `id` or `agent_id` from `error.details.candidates`, which also lists each candidate's label and kind. Missing instances return `invalid_path`. Missing components or ports return `invalid_target`. The zero-based `path_index` and `watch_index` identify the failing entries when applicable.

For example, send these lines to a CLI session with the corresponding instances. JSON arrays and objects used as command-line option values are encoded as strings.

```jsonl
["simulation","state","--session","ID_FROM_OPEN","--path","[\"CPU\",\"ALU\"]","--watch","[\"Result\"]"]
{"tool":"simulation_state","arguments":{"session":"ID_FROM_OPEN","watch":["RST","CPU/ALU/Result",{"path":[12,34],"id":5,"port":1}]}}
```

A compact result includes `session_id`, `path`, `circuit`, `enabled`, `limited`, `steps`, `ticks`, `pending_count`, `mode`, `engine`, `fallback_reason`, `failure` and `diagnostics`. The `watch` array preserves request order and accepts up to 256 entries. Each entry includes `path`, `circuit`, `id`, `agent_id`, `label`, `kind`, `port`, `bits`, `binary`, `number` and `tone`. The number is null for unknown or error bits. Sequential components also report `stored` with `bits`, `binary` and `number`. Use `watch:[]` for counters and diagnostics alone.

### Running to a breakpoint

In [counter.lrs](../examples/agent/counter.lrs), the counter and its probe both have the label `Count`. Probe ID 3 first reads 3 on tick 5. In a freshly opened simulation, this CLI request watches the clock and probe and stops at that value.

```jsonl
["simulation","run","--session","ID_FROM_OPEN","--ticks","16","--until","{\"target\":3,\"op\":\"eq\",\"value\":3}","--watch","[\"Clock\",3]","--sample-every","1"]
```

The following MCP `tools/call` parameters request the rising edge where the count passes 2.

```json
{"name":"simulation_run","arguments":{"session":"ID_FROM_OPEN","ticks":16,"until":{"all":[{"target":"Clock","op":"rising"},{"target":{"id":3},"op":"gt","value":"0x2"}]},"watch":["Clock",3]}}
```

`ticks` bounds this call to at most 1,000,000 clock ticks. It defaults to one tick without `until` and to 1,000,000 with it. Use `ticks:0` with `until` to test just the current boundary. Positive counts require a clock source (`no_clocks`). Settle pending work first (`not_settled`). Explicit runs also work while paused. The selected engine settles each tick exactly as in `simulation_tick`.

All targets are resolved before execution. Predicates run at the initial boundary and after every settled tick, independently of trace sampling. Combine predicates with nonempty `{"all":[...]}` and `{"any":[...]}` groups, up to eight levels including the root and 64 leaf predicates.

| `op` | Rule |
| --- | --- |
| `eq`, `ne` | Compare every bit. Supply `value` as an unsigned integer, hex string (`"0xA"`), binary string (`"0b1010"`) or exact four-state pattern (`"10X1"`). Numbers must fit. X and E are literal bits and require a full-width pattern. |
| `lt`, `le`, `gt`, `ge` | Compare unsigned numbers. A signal with X or E never matches. The required `value` must be known. |
| `has_x`, `has_e`, `is_known` | Test for any X, any E or all known bits. Omit `value`. |
| `changed`, `rising`, `falling` | Compare consecutive boundaries in this call. Edges require one bit and a 0→1 or 1→0 transition. All three start false. Omit `value`. |

The compact result adds `ticks_advanced`, `stop_reason` (`condition_matched`, `tick_limit` or `propagation_limit`) and `matched_condition` (the matching `until` tree or null). `ticks` and `steps` are cumulative since open or reset. Omitting `watch` returns the selected circuit's `pins` and `probes`. Set `include_state:true` (`--include-state`) to add the full root `state`. A runtime plugin fault pauses execution and returns `plugin_error` with `ticks`, `ticks_advanced` and `state` in `error.details`.

With a nonempty watch, `sample_every:N` adds a `trace` at every Nth completed tick of the call. Each row contains absolute `tick` and binary `values` in watch order. The requested tick budget must fit 4,096 rows and 65,536 total values. Increase N or reduce the tick bound for longer runs.

### Reading and writing memory

Use `simulation_memory_read` for live RAM or active ROM. Choose a component by `id`, `agent_id` or `label` and optionally supply its instance `path`. The word `address` defaults to 0 and `count` to 1. Reads, word lists and fills accept 1–4,096 words within capacity.

These CLI lines load a RAM named `Data` inside `CPU` and read its first four words. With `--root`, the image path follows the same containment checks as a project path.

```jsonl
["simulation","memory-write","--session","ID_FROM_OPEN","--path","[\"CPU\"]","--label","Data","--hex-path","program.hex"]
["simulation","memory-read","--session","ID_FROM_OPEN","--path","[\"CPU\"]","--label","Data","--count","4"]
```

Equivalent MCP `tools/call` parameters are shown below.

```jsonl
{"name":"simulation_memory_write","arguments":{"session":"ID_FROM_OPEN","path":["CPU"],"label":"Data","hex_path":"program.hex"}}
{"name":"simulation_memory_read","arguments":{"session":"ID_FROM_OPEN","path":["CPU"],"label":"Data","address":0,"count":4}}
```

Each response identifies `session_id`, `path`, `circuit`, `id`, `agent_id`, `label` and `kind`. Reads return `address_bits`, `data_bits`, `address`, `count`, integer `words` and corresponding zero-padded `hex` strings. The whole image's `nonzero` summary reports first `start`, `end_exclusive` and the number of nonzero words (`count`). Both endpoints are null for an all-zero image.

Choose one `simulation_memory_write` operation per request.

| Arguments | Effect |
| --- | --- |
| `"address":2,"words":[5,"0xAB",7]` | Write consecutive words starting at address 2. |
| `"address":8,"count":16,"fill":255` | Fill 16 words. Explicit words and fills accept unsigned numbers or hex or binary strings that fit the data width. |
| `"clear":true` | Clear the entire RAM. |
| `"hex_path":"program.hex"` | Replace the entire RAM with a Logisim `v2.0 raw` image up to 8 MiB. Unspecified words become zero and excess high bits are truncated. Invalid images leave RAM unchanged. |

Writes return `enabled`, `pending_count`, `ticks` and `steps`. Enabled simulations propagate immediately. Paused simulations expose the new RAM contents immediately and leave pending signal changes for settle or resume. Only the selected instance changes. Runtime writes leave the project and its saved bytes untouched. ROM is document data and returns `read_only` on a runtime write.

### Plugin actions

For a root plugin instance, read the action ID, label and argument hint from `tool.actions` in `project_snapshot`. With the simulation open, pass exactly one component reference (`id` or `agent_id`) to `simulation_plugin_action`. For example, the course Register File's `write` action accepts the register address in decimal and the word in hexadecimal.

```jsonl
["simulation","plugin-action","--session","ID_FROM_OPEN","--agent-id","COMPONENT_AGENT_ID","--action","write","--argument","1 DEADBEEF"]
```

The optional argument is literal UTF-8 text of at most 1024 bytes and defaults to an empty string. Actions without an argument hint accept only the empty string. Actions run in the Agent session’s own simulation, independently of any open desktop window.

A successful call returns `action:"plugin_action"`, `changed` and the full simulation state. A change to private plugin state sets `changed` to true even when the output pins hold the same values. While paused, the action executes and queued signals remain in `pending_count` until an explicit propagation or resume. The tick count and project bytes stay intact. Invalid targets, actions or arguments leave the simulation as it was. A plugin execution fault returns `plugin_error` with the paused state in `error.details.state`. Use `simulation_reset` to recover.

### Keyboard events

Run `logisim-agent plugin catalog --wasm plugins/input/input.wasm` or call MCP `plugin_catalog` with `{"path":"plugins/input/input.wasm"}`. For each tool with a keyboard binding, `data.tools[].keyboard` lists the `action` ID and the accepted `keys`. A loaded component in `project_snapshot` exposes the same binding under `tool.keyboard`. Use the exact, case-sensitive key names. The bundled `keyboard` tool uses action `key` and maps its first channel to `ArrowUp` by default.

Send one `InputEvent` per call to a root plugin instance. Both CLI `--argument` and MCP `argument` take a **string containing JSON**. These examples show the string contents before escaping.

| Event | Argument |
| --- | --- |
| Press | `{"type":"key","key":"ArrowUp","pressed":true}` |
| Release | `{"type":"key","key":"ArrowUp","pressed":false}` |
| Release all held keys | `{"type":"release_all"}` |

For example, replace `ID_FROM_OPEN` and the component ID `1` in this CLI request to press the key.

```jsonl
["simulation","plugin-action","--session","ID_FROM_OPEN","--id","1","--action","key","--argument","{\"type\":\"key\",\"key\":\"ArrowUp\",\"pressed\":true}"]
```

For MCP, pass these parameters to `tools/call` to send the same event.

```json
{"name":"simulation_plugin_action","arguments":{"session":"ID_FROM_OPEN","id":1,"action":"key","argument":"{\"type\":\"key\",\"key\":\"ArrowUp\",\"pressed\":true}"}}
```

The Agent returns `invalid_argument` before calling Wasm if the JSON is malformed, the event type or key is undeclared, or `pressed` is not a boolean. It also rejects missing, extra or duplicate fields. A nested component’s `agent_id` returns `invalid_plugin_target`. Neither error changes pending signals.

The bundled controller clears its event queue on `release_all`. To observe queued output changes while paused, call `simulation_settle`.

## Editing a project session

Pass `project_patch` a `session`, an explicit `dry_run` boolean, and an ordered `ops` array. A preview returns provisional IDs. Applying the same batch to the same session state returns the same IDs. A failed operation rolls the whole batch back and reports its zero-based `error.details.op_index`. A committed edit invalidates the previous simulation observation. Call `simulation_open` again to observe the edited project.

```jsonl
{"tool":"project_patch","arguments":{"session":"ID_FROM_OPEN","dry_run":true,"ops":[{"op":"update_component","circuit":1,"id":12,"properties":{"label":"A","facing":"west"}}]}}
{"tool":"project_patch","arguments":{"session":"ID_FROM_OPEN","dry_run":false,"ops":[{"op":"update_component","circuit":1,"id":12,"properties":{"label":"A","facing":"west"}}]}}
{"tool":"project_save","arguments":{"session":"ID_FROM_OPEN","expected_sha256":"SHA_FROM_OPEN_OR_LAST_SAVE","backup":true}}
```

Use IDs from your snapshot. After reviewing the preview, repeat the patch with `dry_run:false`, then save. The `project_patch` input schema describes the operations for circuits, wires and components, including `add_plugin` and `update_plugin` for Wasm instances. Port positions use canvas coordinates, colors use RGBA and Splitter mappings use zero-based branch indices or null. Include `circuit` when a numeric item ID occurs in multiple circuits. Wire edits use the editor's routing and normalization rules.

- Circuits — `add_circuit`, `rename_circuit`, `remove_circuit`, `set_main_circuit`
- Components — `add_component`, `move_component`, `update_component`, `remove_component`
- Wires — `add_wire`, `remove_wire`
- Wasm instances — `add_plugin`, `update_plugin`

### Saving and converting projects

Use native `.lrs` for new projects. Release packages include only native examples. The repository keeps legacy course copies in `examples/course/circ/` for compatibility checks. The Agent can still read, save and export the supported legacy `.circ` subset.

For CLI flags, put `{"ops":[...],"expected_sha256":"..."}` in an edits file (the hash is optional). A running `logisim-agent cli` or `project open` process also accepts argument arrays on stdin.

```jsonl
["project","patch","--session","ID_FROM_OPEN","--ops","edits.json","--dry-run"]
["project","patch","--session","ID_FROM_OPEN","--ops","edits.json","--apply"]
["project","save","--session","ID_FROM_OPEN","--expected-sha256","SHA_FROM_OPEN_OR_LAST_SAVE"]
```

Only explicit save writes the original path. It checks the current file against the session's last disk SHA even when the caller omits the hash. By default it atomically rotates the original bytes to `<file>.bak`. Use `--no-backup` or `backup:false` to skip rotation. A backup failure stops the save. A later target-write failure may leave a complete backup. Agent writers coordinate on a persistent empty `<file>.lock` sidecar. Partial imports are read-only. Saving preserves the current numeric IDs. Reopening allocates numeric IDs for the new session.

Use `project_convert` with `session` and `output` to write a separate `.lrs` or `.circ` copy. The equivalent command in a running CLI session is `["project","convert","--session","ID","--output","board.lrs"]`. A new target is create-only. To replace an existing target, pass its byte SHA-256 as `expected_output_sha256` (CLI `--expected-output-sha256`). Replacement keeps a one-generation backup by default. The response identifies the copy by `path`, `format` and `sha256`. In both CLI and MCP, `project_save` continues to write the path and format opened by that session, including XML for an open `.circ`.

For an unreleased JSON `.lrs`, run `logisim-agent lrs migrate --input old.lrs --output new.lrs` to create a separate binary copy. To view a binary project as JSON, use `logisim-agent lrs inspect --input new.lrs --output project.json`. Both commands require a fresh output file.

## Component catalog and editable properties

Run `logisim-agent project catalog` or call the MCP tool `project_catalog` with no arguments to discover component kinds before opening a file. The response’s `data.kinds` lists core names, accepted aliases, and the `addable`, `editable` and `requires_circuit_id` flags. Only subcircuit instances need a target circuit ID. The plugin entry has `requires_plugin_source:true` and takes its properties from the selected module and tool.

Of the 67 catalog entries, 66 have static schemas and `addable:true` for `add_component`. Use `add_plugin` for the remaining entry, `Plugin component`.

For a statically addable kind, the snapshot’s `property_schema` matches the catalog entry’s `properties`. It describes enum codes, integer bounds, RGBA channels, nullable Splitter branches and partial font objects. String fields with a byte limit report it in `x-maxUtf8Bytes`. The completed component must also satisfy relationships between fields, such as a Counter maximum fitting its width. Snapshots retain `patchable_properties`, `property_types` and current values under their original keys. Add and update accept the same properties. A partial `font` object changes only its supplied members.

| Editable family | Properties specific to the family |
| --- | --- |
| Pin, Gate, Parity, Probe, Tunnel, Splitter | Width, input configuration, radix or branch mapping, as listed in the snapshot |
| Constant, Ground, Power, Pull Resistor | `bits` on the sources, unsigned `value` within the Constant’s width, resistor `pull` of `0`, `1` or `X` (strings) |
| Button, Switch, DipSwitch, Clock | Switch `bits`, DIP `switch_count`, clock `high_ticks` and `low_ticks` (1–65535), label placement |
| Text, Bit Extender | `text`, `font`, RGBA `color`, `halign` (left/center/right), `valign` (top/center/base/bottom). Extender `in_width`, `out_width`, `type` (zero/one/sign/input) |
| Shifter, Adder, Comparator | `bits`, shifter `shift` (logical_left/logical_right/arithmetic_right/rotate_left/rotate_right), comparator `signed` |
| Multiplexer, Demultiplexer, Decoder | `select_bits` (1–5), `enable`, `top_right`, `disabled_zero`, data `bits` on mux/demux, `three_state` on demux/decoder |
| Subtractor, Multiplier, Divider, Negator, Bit Adder, Bit Finder | `bits` (1–32), Bit Adder `bit_inputs` (1–32), Bit Finder `search` (lowest_one/highest_one/lowest_zero/highest_zero) |
| Priority Encoder, Bit Selector, 7-Segment Display Decoder | Encoder `select_bits`, `disabled_zero`, `no_input_zero`. Selector `bits`, `group_bits` (1–32), `top_right`. Display Decoder `multibit` |
| Controlled Buffer / Inverter, Transistor, Transmission Gate | `bits` and facing. Controlled gates use `control_left` and `negate_control`, with `size` (narrow/wide) on the inverter. Transistors and transmission gates use `gate_bottom_right`, with `transistor_type` (p/n) on the transistor |
| D, T, J-K, S-R Flip-Flops and D, S-R Latches | `trigger` (flip-flops rising/falling, latches high/low, S-R latch also accepts latch for operation without enable), `controls` (above_below/below_above/legacy), `negate_controls`, `new_layout`. Old flip-flop layouts require legacy controls |
| Register, Counter, Shift Register, Random Generator | `bits` and `trigger` (rising/falling, register also high/low). Register `select_high`, Counter `counter_max`, `counter_overflow` (wrap/stay/continue/load), `counter_old`, Random Generator signed 32-bit `random_seed` |
| LED, SevenSegment, HexDisplay, RGBLED, DotMatrix | Applicable RGBA colors and polarity, RGB `multibit`, matrix rows/columns (1–32), `matrix_input` (column/row/select), circular dots and persistence |
| ROM, RAM | `bits` (1–32), `address_bits` (2–24), `select_high` and label attributes. ROM has `contents`. RAM has `interface` (shared_sync/shared_async/separate) and `simple`. RAM words belong to the simulation instance |
| PLA ROM | `inputs`, `terms`, `outputs` (1–32 each), `input_plane`, `output_plane`, `select_high` and label attributes |
| Slider, Joystick | Slider `bits` (1–32), `slider_reverse`, unsigned `slider_value` within the final width, facing, label, font and color. Joystick `facing`, `bits` (2–5) and `font`. Legacy `.circ` files without `labelfont` use plain Dialog at size 12 for Joysticks. |
| Keyboard, TTY | Both accept `bits` of 7 or 16 and `trigger` of rising/falling. Keyboard `buffer_len` is 1–256. TTY provides `rows` (1–48), `columns` (1–120) and RGBA `on_color` and `background` |

### Memory, subcircuits and storage

ROM `contents` replaces the complete image with at most 65,536 strictly increasing `[address, word]` boundaries. Each word continues to the next boundary or the end of memory. For example, `[[2,7],[5,0]]` sets addresses 2 through 4 to 7. Other words are zero. An empty array clears the image. Changing only the dimensions uses the core resize rule, which drops addresses outside the new capacity and masks words to the new width. Snapshotting an existing ROM above the boundary limit returns `too_large`.

PLA planes have one row per term. Input cells are `disconnected`, `direct` or `inverted`. Output cells are booleans. Supplied planes must match the final dimensions. Resizing preserves overlapping cells and returns both complete planes in the patch result.

For a subcircuit, pass the owning circuit and the existing target definition separately, for example `{"op":"add_component","circuit":1,"kind":"subcircuit","circuit_id":2,"position":[100,100]}`. You can substitute the target definition’s `circuit_agent_id` for `circuit_id`. The owning `circuit` stays numeric. Its snapshot includes the target name and pin bindings in `circuit_name` and `interface_ports`. Edit its label, font, facing or position. Editing the target Pins updates instance interfaces. Recursive references and removal of a referenced definition are rejected.

Storage patches edit the document attributes. Use the simulation tools for live state. When narrowing a Counter below its current maximum, supply a fitting `counter_max` in the same operation.

## Persistent object IDs

Each circuit, component and wire in `project_snapshot` has a persistent `agent_id` alongside its numeric `id`. For example, a Pin snapshot includes `{"id":3,"agent_id":"c-0123456789abcdef0123456789abcdef","kind":"Pin"}`. Pass exactly one of `id` and `agent_id` when moving, updating or removing a component, removing a wire, updating a plugin instance, or renaming, removing or setting the main circuit. Across sessions, use the saved `agent_id` directly. If you also supply `circuit`, it must match the owner. A new snapshot maps each persistent ID to its current numeric ID.

For example, `{"op":"update_component","agent_id":"c-0123456789abcdef0123456789abcdef","properties":{"label":"DATA"}}` updates that Pin even if its numeric ID changed on reopen. Each addition returns both IDs in its change. After wire normalization, `wire_ids` and `wire_agent_ids` list surviving segments in matching order. The first pair is the primary `id` and `agent_id`. If the same batch removes the wire or its circuit, the addition reports its creation IDs and empty segment lists. Repeating a dry-run or applying the same batch to the same session state gives the same IDs.

The optional XML attribute `agent-id` is a logisim-rs extension. Its value has a type prefix (`k-` circuit, `c-` component, `w-` wire) followed by 32 lowercase hexadecimal digits. Opening an older file allocates missing IDs in memory. The next explicit save writes them to the project, and a copy of that file carries the same IDs. The backup contains the original bytes. New split segments get fresh IDs, and a merged wire retains one surviving identity.

An invalid ID or a repeated occurrence produces a warning. The first valid occurrence is retained, and the agent assigns fresh IDs to the affected objects. These repairs can be saved when the import has no omissions. External tools may ignore or discard the attribute, including on resave. Its handling by Logisim-ITA has not been verified.

## Wasm plugin instances

Run `logisim-agent plugin catalog --wasm plugins/input/input.wasm` or call `plugin_catalog` with `{"path":"plugins/input/input.wasm"}` to inspect the manifest, ports, actions and property defaults. For each tool, `properties` describes the Boolean, Integer and Choice controls. Its `property_schema` describes the strings accepted in a patch. For example, a queue capacity of eight is `"8"`. The same schema appears in a loaded instance's snapshot.

This batch places a keyboard in circuit 1, using a module path relative to the project file. A successful patch returns the new instance’s `id` and `agent_id` in `changes[0]`.

```json
{"ops":[{"op":"add_plugin","circuit":1,"position":[100,100],"tool":"keyboard","source":{"plugin":"org.logisim-rs.input","version":"1.0.0","path":"plugins/input/input.wasm"},"properties":{"capacity":"8"}}]}
```

For another instance of a recorded dependency, omit `source` and supply its top-level `plugin` and `version`. With `--root`, caller-supplied source paths (including fallback paths) and the catalog path must stay inside the root. Previously recorded dependencies retain project-relative resolution with an absolute fallback. An alternate location for an already recorded identity must provide the same tool definition. The project keeps its original source.

Pass the returned ID to `update_plugin` to edit individual `properties` or the document fields `label`, `facing`, `font` and opaque RGBA `color`. Use `move_component` and `remove_component` for placement and removal. Removing the last instance retains the project dependency. If a module is unavailable or disagrees with a saved definition, the snapshot includes `plugin_error`. Its saved property values remain readable and the instance can still be moved or removed. Failed patches roll back the whole batch. Use `simulation_plugin_action` to invoke a root instance’s runtime action.
