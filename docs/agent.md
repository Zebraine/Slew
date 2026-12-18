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

Choose an existing directory managed by trusted local processes. With `--root`, relative project, configuration, memory image, test spec, VCD and CLI `--ops` paths start there. The agent checks absolute paths, symbolic links and save sidecars before file I/O. An escape returns `path_outside_root`. Without the option, relative paths start in the working directory and absolute paths are unrestricted. Plugin dependencies recorded in a project follow the project's existing resolution rules.

MCP negotiates `2024-11-05`, `2025-03-26`, `2025-06-18` and `2025-11-25`. It returns the requested revision when supported and offers `2025-11-25` otherwise. In `tools/call`, read `result.isError` for the tool outcome. Both `structuredContent` and the JSON text in `content[0].text` carry the CLI envelope, including the error code and details on failure. Malformed requests, unknown tools and handshake errors use top-level JSON-RPC errors. A one-shot CLI command prints a top-level `ok:false` envelope and exits unsuccessfully on a request or execution error. A completed [test](#declarative-tests) reports assertion failures in `data.failure`.

### Memory budget

The host can set `--memory-limit-mib N` before any command. The default is 512 MiB and the range is 1–16,384 MiB. For example, `logisim-agent --root . --memory-limit-mib 256 cli --jobs 4` shares one 256 MiB budget across sessions and workers. A tool or spec cannot change this limit.

The Agent estimates resident bytes for active simulators (`runtimes`), saved snapshots (`checkpoints`), active case runtimes and combinational verification buffers (`batch`), waveform buffers (`vcd`) and shared project sources and compiled templates (`cache`). Estimates count compressed RAM in each private image, explicit plugin state and a 256 KiB allowance per Wasmtime store. The host releases case allocations as workers finish and retries admission after evicting unused cache entries. Closing a session releases its runtime and checkpoints. Other sessions may still share its document and compilation.

The budget governs admission. Actual RSS also reflects temporary allocations, allocator behavior, thread stacks and the separately bounded Wasmtime module cache. Virtual memory reservations for guest heaps and guard pages are excluded. The existing per-session checkpoint and per-file waveform limits still apply.

A rejected reservation returns `memory_limit`. Inspect `error.details.category`, `limit_bytes`, `used_bytes`, `requested_bytes` and the five counters under `breakdown`. A failed create, open or fork preserves existing sessions. A rejected checkpoint leaves previous checkpoints usable. Reduce concurrency, close idle sessions or choose a larger budget at startup.

### Private Wasmtime cache

Compiled modules stay in RAM by default. On Linux, the host can opt in to disk reuse across processes by putting `--wasm-cache DIR` before the command. For example, run `logisim-agent --root /work/project --wasm-cache /home/me/.cache/logisim-agent mcp`. This startup option works with every command and is unavailable to MCP tools and CLI requests. The path must be absolute, without `..`, and is independent of `--root`.

Choose a trusted local directory owned by your user. The loader checks ancestors, rejects symbolic links and requires a private directory (mode `0700`) with regular records (mode `0600`). It can create missing directories. Disk reuse is bounded to 16 sets of two records, each up to 16 MiB. The Agent retains its compact 16 MiB Wasmtime memory reservation and uses a separate cache key from the desktop. Source files and saved plugin definitions are still checked. Invalid cache permissions, damaged records or unavailable platform support trigger recompilation with a warning on stderr.

## API exports

`logisim-agent schema` reads the same catalog as MCP `tools/list` and CLI `--help`. The default JSON envelope has `data.protocol`, `schema_version`, `tool_count`, `tools`, `commands`, `error_codes` and `policies`. Each tool includes its name, description, annotations and complete input schema. Use `--tool NAME` to select one tool. An unknown name returns `unknown_tool`.

```sh
logisim-agent schema --format json --tool project_patch
logisim-agent schema --format markdown --output api.md
logisim-agent schema --format python-stubs --output logisim_agent.pyi
logisim-agent sdk python --output logisim_agent.py
```

Markdown, Python stubs and SDK source go directly to stdout by default. For instance, `logisim-agent sdk python > logisim_agent.py` works in a UTF-8 shell. The stubs describe the high-level classes and generate a typed `Agent.call` overload for each selected tool. Exporting any format works without Python.

With `--output FILE`, all four exports atomically create a new file under the usual root rules and return `data.path` and `data.sha256`. The JSON file contains the raw schema object. As with `lrs inspect`, an existing target returns `conflict`.

## Python scripts

Run **trusted scripts only**. The script runs with your account's permissions. `--root` checks the script, policy file, output and Agent requests. Python code can still open other files and launch programs directly. The Agent memory budget covers the service and its sessions. Python uses separate memory.

Save this example as `build.py` in a working directory with no existing `board.lrs`.

```python
from logisim_agent import PatchBuilder, managed

with managed() as ctx:
    if ctx.output is None:
        raise SystemExit("Supply --output board.lrs")
    with ctx.agent.create(ctx.output, main="Board", id_seed="board/v1") as project:
        patch = (
            PatchBuilder(policy=ctx.policy)
            .add_component("Pin", (0, 0), alias="a", properties={"label": "A"})
            .add_component("Pin", (200, 0), alias="b",
                           properties={"label": "B", "output": True, "facing": "west"})
            .connect_ports({"alias": "a", "port": "io"}, {"alias": "b", "port": "io"})
        )
        project.patch(patch)
        assert project.check()["ok"]
        sim = project.simulation
        sim.open(mode="stable")
        sim.set_input(label="A", value=1)
        assert sim.state(watch=["B"])["watch"][0]["number"] == 1
        print(project.save()["source_sha256"])
```

```sh
logisim-agent --root . script run build.py --output board.lrs --timeout 30
```

The host starts `python3` (with a `python` fallback on Windows) and injects the bundled standard-library SDK. Use Python 3.10 or later. Choose an interpreter with `--python PATH`. Arguments after `--` become `sys.argv[1:]`. The working directory stays unchanged. `managed()` and `connect()` return a context with an authenticated loopback client, a typed `ctx.policy` and optional resolved `Path` values `ctx.root` and `ctx.output`. The script decides when to save. Closing a project discards unsaved changes.

The default timeout is 300 seconds, configurable from 1 to 3600. On expiry the host terminates and reaps the interpreter, closes the bridge and removes the temporary SDK. Scripts should manage any subprocesses they start. A tool already executing can finish during shutdown. A successful run returns `script`, `exit_code`, `output`, `policy`, `requests_served`, `duration_ms`, `stdout` and `stderr` under `data`. Each stream retains its first 64 KiB with `stdout_truncated` and `stderr_truncated` flags. Nonzero exit and timeout return `script_failed` and `script_timeout` with the same fields under `error.details`. An interpreter launch failure returns `python_unavailable`.

### Authoring policy

Supply either `--policy-json JSON` or `--policy-file FILE.json`. Both accept a partial `AuthoringPolicy` object. Named flags override validated JSON regardless of option order. The SDK exposes `ctx.policy_fields` as a set of the dotted names supplied through JSON or flags, including explicit defaults such as `routing.tunnel_policy` set to `never`. Unknown fields, duplicate options and invalid limits return `invalid_arguments`.

```json
{"routing":{"tunnel_policy":"congested","preset":"balanced","max_wire_span":500},"subcircuits":{"auto_subcircuits":true}}
```

| Flag | Policy field | Allowed values | Default |
| --- | --- | --- | --- |
| `--tunnel-policy` | `routing.tunnel_policy` | `never`, `global_only`, `congested`, `auto` | `never` |
| `--routing-preset` | `routing.preset` | `compact`, `balanced`, `low_crossing`, `zero_tunnel` | `balanced` |
| `--max-wire-span` | `routing.max_wire_span` | 100–100000 grid units | `null` |
| `--max-crossings` | `routing.max_crossings` | 0–500 | `null` |
| `--max-fanout-direct` | `routing.max_fanout_direct` | 2–64 | `null` |
| `--congestion-passes` | `routing.congestion_passes` | 1–16 | 4 |
| `--auto-subcircuits` | `subcircuits.auto_subcircuits` | Flag sets `true` | `false` |
| `--max-components-per-sheet` | `subcircuits.max_components_per_sheet` | 16–2000 | `null` |
| `--max-external-ports` | `subcircuits.max_external_ports` | 2–128 | `null` |

`PatchBuilder(policy=ctx.policy)` binds the managed defaults. `route_nets(circuit, nets, policy=None)` uses the routing section. `auto_partition(circuit, groups=None, policy=None, name_prefix=None)` uses the full policy. Pass an explicit policy to replace the bound value for either operation. The older `connect_ports`, `connect_net` and `extract_subcircuit` use only blocked-route fallback. A bound `congested` or `auto` policy enables that fallback unless the preset is `zero_tunnel`. An explicit fallback wins. Unbound builders default to direct wiring.

### Standalone SDK

Place the exported `logisim_agent.py` beside a Python script. Run it directly with `python3`. The optional `.pyi` supports editors and type checkers.

```python
from logisim_agent import Agent

with Agent(binary="logisim-agent", root=".", memory_limit_mib=256) as agent:
    with agent.open("board.lrs") as project:
        print(project.check()["summary"])
```

`Agent` owns a `logisim-agent cli` process and also accepts `wasm_cache`. Make one call at a time per client. `agent.call(tool, **arguments)` passes protocol arguments directly and `project.call` adds the session. Successful tools return the envelope's data. Failures raise `AgentError` with `code`, `message` and `details`. Inspect `passed` for test assertions and `ok` for electrical checks.

Use `project.patch(builder, dry_run=True)` to preview edits. The builder accepts a numeric circuit ID or a batch-local circuit alias, defaulting to ID 1. Use `set_property(key, value, alias="a")` for component edits. Endpoint dictionaries follow [Connecting ports](#connecting-ports). An applied edit invalidates the simulation. Use `project.simulation.open()` to start again. A simulation fork returns another independently closable `Project`.

## Portable settings

An edits file such as `{"ops":[{"key":"appearance.theme","value":"dark"}]}` changes portable v19 preferences. Set `appearance.color_scheme` to `default`, `ayu`, `gruvbox`, `nord`, `catppuccin` or `solarized`.

An operation on `appearance.custom_colors` replaces both modes together. Read the current object first to preserve other colors. For example, `{"light":{},"dark":{"canvas":"#181825","signal_high":"#A6E3A1"}}` customizes Dark only. The catalog lists all slot names.

Set `expected_sha256` to the `source_sha256` from the get response to require that exact revision. Use `--apply` to commit. The desktop and agent coordinate atomic updates using a sibling `.lock` file. Recent files, window geometry, panel layout and the local plugin directory stay in the host configuration.

The desktop and Agent accept the retired `simulation.mode` and `plugins.wasm_engine` keys in v17 files and omit them on save. Neither is available in the settings catalog or for patching. The desktop uses Stable, with event propagation for circuits that fail preflight and for paused single steps. Choose the Agent session mode independently with `simulation open --mode auto|stable|event` or the `mode` parameter of MCP `simulation_open`.

The Agent accepts only Wasmtime ABI 4 plugins. In `simulation_state`, `wasm_engine` is `wasmtime` and `engine` identifies circuit propagation. Sessions reuse compiled code while keeping their simulation and plugin state separate.

Agent sessions, tests, batches and forks skip plugin raster rendering. Stable execution also skips display-only output calls and requests electrical outputs without drawings from plugins that advertise `no_graphics`. Display devices still sample inputs and retain their state in checkpoints.

## Project sessions

For a circuit, run `logisim-agent cli` and send one JSON object per line in the same process. Each process can hold 64 open project sessions. At the limit, `project_create`, `project_open` and `simulation_fork` return `session_limit`. Use `project_close` to free a slot.

MCP executes requests in arrival order within each project session. Independent sessions can run concurrently. Simulation within each circuit remains single-threaded. Match replies by JSON-RPC ID. MCP settings operations execute sequentially.

The CLI defaults to sequential execution. Start `logisim-agent cli --jobs N` with 1–64 jobs to control the number of active commands. Commands in one session run in arrival order, including checkpoints, forks and close. Different sessions and independent global reads can run concurrently. Settings writes wait for earlier commands. Replies always appear in input order, including errors. The first available reply is flushed immediately, so a caller can wait for a session ID before sending another line. EOF drains outstanding work. Each batch has its own case concurrency setting.

Start in the extracted package or repository root. Replace `ID_FROM_OPEN` with the returned `data.session_id` before sending each subsequent line. The final request closes the session.

```jsonl
{"tool":"project_open","arguments":{"path":"examples/agent/counter.lrs"}}
{"tool":"project_snapshot","arguments":{"session":"ID_FROM_OPEN"}}
{"tool":"simulation_open","arguments":{"session":"ID_FROM_OPEN"}}
{"tool":"simulation_state","arguments":{"session":"ID_FROM_OPEN"}}
{"tool":"project_close","arguments":{"session":"ID_FROM_OPEN"}}
```

CLI and MCP expose the same 34 operations. Use `logisim-agent --help` or MCP `tools/list` for their names and schemas. Use `logisim-agent simulation run --help` for one command. The project snapshot covers every circuit definition. Simulation state includes signals from the active root instance, clock and propagation counters, diagnostics and plugin status.

| Group | Tools |
| --- | --- |
| Settings | `settings_catalog`, `settings_get`, `settings_patch` |
| Catalogs | `project_catalog`, `plugin_catalog` |
| Projects | `project_create`, `project_open`, `project_snapshot`, `project_netlist`, `project_metrics`, `project_check`, `project_patch`, `project_save`, `project_convert`, `project_close` |
| Simulation | `simulation_open`, `simulation_state`, `simulation_set_enabled`, `simulation_set_input`, `simulation_plugin_action`, `simulation_step`, `simulation_settle`, `simulation_tick`, `simulation_run`, `simulation_test`, `simulation_batch`, `simulation_memory_read`, `simulation_memory_write`, `simulation_reset`, `simulation_checkpoint`, `simulation_restore`, `simulation_fork` |
| [Verification](#combinational-verification) | `simulation_truth_table`, `circuit_equivalence` |

### Creating a native project

Run `logisim-agent project create --path FILE.lrs [--main NAME] [--id-seed SEED]`. Like `project open`, this command prints the session summary and keeps reading requests on stdin. Alternatively, send the following requests to `logisim-agent cli`, replacing `ID_FROM_CREATE` with the returned `data.session_id`.

```jsonl
{"tool":"project_create","arguments":{"path":"board.lrs","main":"Board","id_seed":"demo/board/v1"}}
{"tool":"project_patch","arguments":{"session":"ID_FROM_CREATE","dry_run":false,"ops":[{"op":"add_circuit","name":"Unit","alias":"unit"},{"op":"add_component","kind":"Pin","position":[20,10],"circuit_alias":"unit","alias":"input"},{"op":"add_component","kind":"subcircuit","position":[100,100],"circuit":1,"circuit_target_alias":"unit"},{"op":"update_component","alias":"input","properties":{"label":"Data"}}]}}
{"tool":"project_snapshot","arguments":{"session":"ID_FROM_CREATE"}}
{"tool":"project_save","arguments":{"session":"ID_FROM_CREATE"}}
```

The `.lrs` path must have an existing parent directory within the configured root. Creation starts one empty circuit with numeric ID 1. Its name defaults to `main` and follows the same rules as `add_circuit`. The target directory is the base for relative plugin sources even before the file exists. The summary has `saved:false` and `source_sha256:null`. Closing the session without saving leaves the target untouched.

Set `id_seed` to a string of 1–128 characters to reproduce document IDs across processes. Repeat the same main name, seed, ordered edits and plugin definitions to generate byte-identical native files. The Agent echoes a supplied seed in the summary and snapshots. The seed is session metadata and stays out of the file. Session handles remain random. Omit the seed for normal random ID allocation.

### Reading snapshot geometry

Each circuit in `project_snapshot` reports `custom_appearance` and `interface_ports`. The latter lists the Pin ID, label, width (`bits`), direction (`output`) and offset from an east-facing instance anchor. Each component has inclusive `bounds` in world coordinates, written as `[[min_x,min_y],[max_x,max_y]]`. They enclose the body and every terminal after rotation. External labels are excluded. For example, an 8-bit east-facing Pin at `[30,70]` has bounds `[[-10,54],[30,86]]` and a single port `{"index":0,"name":"io","position":[30,70],"bits":8}`.

Port names are unique within the component. Gates use `out`, `in0`, `in1` and so on. Wasm ports use their declared IDs. Subcircuit instances use trimmed, unique Pin labels. Empty or repeated labels use `pin_<pin ID>` with trailing underscores if needed to avoid a label collision. Use the associated numeric index with simulation tools.

## Schematic metrics

In a CLI session, run `project metrics --session ID [--circuit SEL]`. MCP accepts `project_metrics` with `session` and optional `circuit`. The SDK offers `project.metrics(circuit=None)`. Select by definition ID, persistent circuit ID or exact name. Omit the selector to measure every definition once, regardless of instance count. This read-only operation includes unsaved edits.

`totals` sums `circuits`, `components`, `non_tunnel_components`, `tunnels`, `wires`, `junctions`, `total_wire_length` and `wire_crossings` over the selection. Each entry in `circuits` gives its identity, counts, `bounds` as two opposite corners (or null for an empty sheet), `multi_endpoint_nets`, `max_net_span` and `top_longest_nets`. Length is Manhattan distance in document coordinates. A grid step is 10 units. Only orthogonal interior crossings of different logical nets count. An electrical junction never counts as a crossing.

Span is the width plus height of the net's bounding box, including wires and tunnel anchors. Up to ten nets are sorted by decreasing span, decreasing wire length and increasing local ID. Entries include `id`, `label`, `bits`, `fanout` (non-tunnel terminals), `span`, `wire_length` and `crossings`. Missing labels and indeterminate widths are null. Measurements use logical nets before bit-level splitter aliases.

## Logical connectivity and electrical checks

Use `project_netlist` to find what drives a port or pick targets for a test. Use `project_check` before starting a simulation. Both inspect the in-memory document, including unsaved edits, and leave any live simulation alone. Omit `circuit` for all definitions. Supply a numeric circuit ID, a persistent `k-…` ID or the exact circuit name to select one. CLI `--circuit` interprets decimal numbers as IDs. Use the JSON object form to select a numeric name.

Try these lines in one CLI process with [single-cycle.lrs](../examples/course/single-cycle.lrs).

```jsonl
["project","open","--path","examples/course/single-cycle.lrs"]
["project","netlist","--session","ID_FROM_OPEN"]
["project","check","--session","ID_FROM_OPEN","--circuit","◆ALU"]
["simulation","open","--session","ID_FROM_OPEN","--circuit","◆ALU"]
["simulation","set-input","--session","ID_FROM_OPEN","--id","27","--value","7"]
["simulation","state","--session","ID_FROM_OPEN","--watch","[27,22]"]
```

Equivalent MCP `tools/call` parameters after opening that project follow. In this example, Pin 27 and two tunnels share the label `X`. Using IDs avoids ambiguity. Both Pin 27 and output Pin 22 read 7 with the remaining inputs at their defaults.

```jsonl
{"name":"project_netlist","arguments":{"session":"ID_FROM_OPEN"}}
{"name":"project_check","arguments":{"session":"ID_FROM_OPEN","circuit":"◆ALU"}}
{"name":"simulation_open","arguments":{"session":"ID_FROM_OPEN","circuit":4}}
{"name":"simulation_set_input","arguments":{"session":"ID_FROM_OPEN","id":27,"value":7}}
{"name":"simulation_state","arguments":{"session":"ID_FROM_OPEN","watch":[27,22]}}
```

Each entry in `data.circuits` identifies the definition by `id`, `agent_id`, `name` and `is_main`. Its `interface` lists Pins with their declared direction, width and three-state setting. `clocks` gives high and low durations in ticks. `subcircuits` maps each instance to its child definition. `nets` groups ports joined by wires, contact or named tunnels. Each entry includes a local `net_id`, `tunnels`, `bits` (or conflicting `widths`) and `endpoints` with component identity, kind, label, port index, port name, role and width. Roles describe the connection inside the circuit, so an input Pin drives an output endpoint. On splitter buses, matching `bit_ids` identify the same electrical bit across nets, least significant bit first. Net and bit IDs are local to this topology. Use component IDs for simulation.

For `project_check`, the envelope's `ok` indicates a successful tool call. `data.ok` is true when `summary.errors` is zero. Each diagnostic gives severity, code, circuit ID and name, affected component IDs, a message and applicable net or port details.

| Severity | Codes and interpretation |
| --- | --- |
| Error | `invalid_project` for validation failures including missing or recursive references, `hierarchy_limit` for expansion budgets and `plugin_unavailable` for missing or incompatible recorded Wasm dependencies. Invalid files may already be rejected by `project_open`. |
| Error | `width_mismatch` lists incompatible widths. `multiple_drivers` flags continuously driven outputs sharing a bit. |
| Warning | `floating_input` identifies a port and its undriven bit indices. Optional controls may intentionally be left open. `unpulled_tri_state` flags a bit whose drivers can all release it without a pull resistor. |
| Warning | `combinational_feedback` lists components in possible dependency cycles within the definition. State, plugins and child instances are analysis boundaries. |

These checks use static connections. They cannot predict plugin output enables, prove oscillation or exclude contention under every input sequence. The full project is validated before checking a selected definition.

## Controlling a simulation

Open the simulation with `mode` set to `auto` (default), `stable` or `event`. Auto and Stable try compiled propagation and report a preflight fallback in `fallback_reason`. A runtime fault pauses execution. The first open selects `main` unless you supply `circuit`. Opening again with the same circuit or omitting it returns `created:false` and retains the current root, state and original mode even if you supply another mode. Explicitly selecting a different circuit replaces the simulation with a fresh one and returns `created:true`. The selected definition’s inputs and outputs become root Pins, and instance paths start there. Both open and state return `root` with its ID and name. The `main` field still identifies the document’s main circuit. Saving the project retains the simulation. An applied project change invalidates it, and closing the session releases it.

Open a project with an input and a clock before sending these argument arrays to the same `logisim-agent cli` process. Replace `ID_FROM_OPEN` with the open session ID and `1` after `--id` with an input ID from its snapshot.

```jsonl
["simulation","open","--session","ID_FROM_OPEN","--mode","event"]
["simulation","enable","--session","ID_FROM_OPEN","--enabled","false"]
["simulation","set-input","--session","ID_FROM_OPEN","--id","1","--value","1"]
["simulation","step","--session","ID_FROM_OPEN"]
["simulation","settle","--session","ID_FROM_OPEN"]
["simulation","tick","--session","ID_FROM_OPEN"]
```

Select a root input with exactly one of `id`, `agent_id` and `label` (CLI `--id`, `--agent-id` or `--label`). Input Pins, Buttons, Switches and DipSwitches accept unsigned values within their control width. Hold a Button with `value:1` and release it with `value:0`. Three-state input Pins also accept `--unknown`. Enabled inputs propagate immediately. Pausing leaves pending work for a single event batch (`step`), full propagation (`settle`) or resumption (`enable --enabled true`). A `tick` requires a settled network and advances exactly once, including propagation. A clockless hierarchy returns `no_clocks`, and pending work returns `not_settled`. Only `tick` and `run` advance the clock. Reset restores initial signals and reports zero ticks and steps at the settled reset boundary. The single-action controls above and reset return `action`, `changed` and the resulting `state`.

### Checkpoints and forks

Use these tools after opening a simulation. A checkpoint lives in the current session's memory. A fork gets its own session ID and starts with an empty checkpoint list.

| MCP tool | CLI command | Effect |
| --- | --- | --- |
| `simulation_checkpoint` | `simulation checkpoint --session ID [--label TEXT]` | Capture a settled state. Returns `checkpoint_id`, the optional label (up to 128 characters), estimated private `bytes` and the stored `checkpoints` count. |
| `simulation_restore` | `simulation restore --session ID --checkpoint CKPT_ID` | Discard pending work and replace the live state with the saved state. Returns `restored:true` and keeps the checkpoint for reuse. |
| `simulation_fork` | `simulation fork --session ID [--checkpoint CKPT_ID]` | Branch from a stored checkpoint or, when omitted, the current settled state. Returns the new `session_id`, `parent_session_id`, optional `checkpoint_id`, `path` and `source_sha256`. |

For example, send these lines in a single CLI process with an open clocked simulation. Substitute the session ID and use the checkpoint ID returned by the first call. The fork begins before the 20 ticks. The last call rewinds the parent.

```jsonl
["simulation","checkpoint","--session","ID","--label","before boot"]
{"tool":"simulation_run","arguments":{"session":"ID","ticks":20}}
{"tool":"simulation_fork","arguments":{"session":"ID","checkpoint":"ckpt-1"}}
["simulation","restore","--session","ID","--checkpoint","ckpt-1"]
```

All three replies include the selected `root` (ID and name), `root_name`, `mode`, actual `engine`, `ticks`, `steps`, `enabled` and `failure`. The snapshot includes four-state signals, inputs, clocks, registers, RAM and explicit Wasm state across the active hierarchy. You can capture a paused simulation once it settles. If work is pending, capturing the live state returns `not_settled`. Run `simulation_settle` or use an existing checkpoint.

Each session can retain 32 checkpoints and 64 MiB of estimated private snapshot data. The estimate includes compressed RAM at its full cost even when unchanged images are shared. Exceeding either limit returns `resource_limit` with usage and limits. A missing checkpoint returns `invalid_checkpoint`. An applied project change, a switch to a different simulation root or closing the project discards the checkpoints. Reset, save and reopening the same root retain them.

Sessions opening the same unchanged native project share immutable definitions and compiled templates. The service caches up to 16 templates and checks the selected root and plugin modules before reuse. `simulation_test` uses a private runtime over the matching template, with a separate template when it overrides automatic random seeds. Forks share the parent’s document until an edit and always use independent Wasm stores. Both sessions initially refer to the same source file. Explicit saves still check the source hash and acquire the file lock. In MCP a fork sees all preceding commands on its source session, and the child can run concurrently once the reply arrives.

### Selecting signals and instances

With just `session`, `simulation_state` returns the original full root state. Supply `path` to inspect one instance. The response adds the resolved `path` and `circuit` (ID, agent ID and name). A path starts at the root and contains up to 32 subcircuit instance IDs, component agent IDs, instance labels or circuit names. For example, `["CPU","ALU"]` and `[12,34]` can identify the same instance. Each number is local to its containing circuit.

Use `watch` on `simulation_state` or `simulation_run` to read only selected ports. Both `watch` entries and `until.target` accept a numeric ID, a `c-…` agent ID, a label, an absolute string such as `"CPU/ALU/Result"`, or an object with exactly one of `id`, `agent_id` and `label`. Object targets can also specify `path` and a zero-based `port`. The default port is the first output, or port 0 on a component without outputs. A bare target uses the request's `path` (default `[]`). An explicit target path starts at the root. Use an object for a literal label containing a slash.

Labels are case-sensitive after trimming whitespace. An ambiguous label or instance name returns `ambiguous_target`. Pick an `id` or `agent_id` from `error.details.candidates`, which also lists each candidate's label and kind. Missing instances return `invalid_path`. Missing components or ports return `invalid_target`. The zero-based `path_index` and `watch_index` identify the failing entries when applicable.

For example, send these lines to a CLI session with the corresponding instances. JSON arrays and objects used as command-line option values are encoded as strings.

```jsonl
["simulation","state","--session","ID_FROM_OPEN","--path","[\"CPU\",\"ALU\"]","--watch","[\"Result\"]"]
{"tool":"simulation_state","arguments":{"session":"ID_FROM_OPEN","watch":["RST","CPU/ALU/Result",{"path":[12,34],"id":5,"port":1}]}}
```

A compact result includes `session_id`, `main`, `root`, `path`, `circuit`, `enabled`, `limited`, `steps`, `ticks`, `pending_count`, `mode`, `engine`, `fallback_reason`, `failure` and `diagnostics`. The `watch` array preserves request order and accepts up to 256 entries. Each entry includes `path`, `circuit`, `id`, `agent_id`, `label`, `kind`, `port`, `bits`, `binary`, `number` and `tone`. The number is null for unknown or error bits. Sequential components also report `stored` with `bits`, `binary` and `number`. Use `watch:[]` for counters and diagnostics alone.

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

When `tool.keyboard.text` is `true`, the same action also accepts the following events in interactive sessions, tests and batches. Text arrives in order. Split longer strings at UTF-8 character boundaries.

| Event | Argument | Accepted values |
| --- | --- | --- |
| Text | `{"type":"text","text":"Hello"}` | 1–256 UTF-8 bytes without NUL |
| Special key | `{"type":"special","key":"Tab"}` | `Enter`, `Backspace`, `Tab`, `Escape`, `Delete`, `Home`, `End`, `ArrowUp`, `ArrowDown`, `ArrowLeft`, `ArrowRight` |
| Ctrl+letter | `{"type":"ctrl","key":"C"}` | `A` through `Z`, independent of the declared `keys` |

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

## Combinational verification

Open the project once. Both read-only tools evaluate the current document, including unsaved edits, without opening, resetting or stepping a simulation. A circuit selector accepts a numeric ID, circuit `agent_id` or exact name. The default is the document's main circuit, even when a live simulation has a different root. A pure child can be selected inside a clocked project.

The `bitslice64` engine evaluates up to 64 independent vectors per batch with Stable four-state semantics. A reachable clock, stateful device, RAM, plugin, interactive input, history-dependent child pin, width mismatch or feedback loop returns `not_combinational`. A partial import returns `partial_project`. Shared templates and private batch buffers use the [memory budget](#memory-budget). A separate work estimate charges input and output bits, resolved sources, instruction widths and scalar operations. Excess work returns `resource_limit`.

### Truth tables

Send these argument arrays or tool requests to the same CLI process after opening [adder.lrs](../examples/agent/adder.lrs). MCP uses the same arguments with the tool name in `name`.

```jsonl
["simulation","truth-table","--session","ID_FROM_OPEN","--fixed-inputs","{\"B\":3}","--limit","16"]
{"tool":"simulation_truth_table","arguments":{"session":"ID_FROM_OPEN","vectors":[{"A":5,"B":3},{"A":"01XE","B":0}]}}
```

Use `--circuit` to select another definition. Keys in `fixed_inputs` and `vectors` are exact unique input pin labels or decimal IDs. Use the ID for empty or ambiguous labels. A decimal ID takes precedence over a colliding label. Values accept unsigned integers within the pin width, binary strings, `0x` hexadecimal or exact-width strings containing `0`, `1`, `X` and `E` with the most significant bit first.

- With no `vectors`, the tool visits every binary assignment of the free pins, starting at zero. Pin order is ascending component ID. The first free pin changes fastest. A constant circuit or fully fixed input set produces one row. The default `limit` is 1,024 rows, adjustable from 1 to 4,096. If the sweep exceeds that limit, the tool returns `resource_limit` without truncating the table. Fix more pins or provide explicit vectors.
- With `--vectors JSON`, supply 1–4,096 objects in evaluation order. Each object must assign every free pin exactly once. The exhaustive limit does not cap explicit vectors.

The result includes `session_id`, `circuit`, `engine`, `total_input_bits`, `free_input_bits`, `evaluated_vectors`, `input_pins`, `output_pins` and `rows`. Pin entries give `id`, `label` and `bits`. Row inputs are reusable integers or four-state strings. Each output has `bits`, `binary` and `number` (null for X or E). When there are no output pins, the Agent lists probes with known widths in `output_probes` and uses those signals as the row outputs. The example's `Sum` probe reads `1000` for A = 5 and B = 3.

### Circuit equivalence

Compare two definitions in the same session, or compare an edited design with a saved project. The second example checks a wide subcircuit against a second file.

```jsonl
["simulation","equivalence","--session","ID_FROM_OPEN","--circuit-a","Flat","--circuit-b","Hierarchical","--four-state-corners","true"]
{"tool":"circuit_equivalence","arguments":{"session":"ID_FROM_OPEN","circuit_a":"ControlUnit","other_path":"baseline.lrs","circuit_b":"ControlUnit","samples":16384,"seed":1}}
```

Supply `circuit_b` unless `other_path` names a second `.lrs` or `.circ` project under `--root`. In that case B defaults to the other project's main circuit. Input and output pins match separately by exact unique label. If a direction has an unlabeled pin, both lists for that direction match in ascending ID order. Counts and corresponding widths must agree. Probe comparison requires both circuits to have no output pins and at least one observable probe each. A mismatch in the interface returns `interface_mismatch`. Use A's input keys for `fixed_inputs`. The same constraints apply to B's matched inputs.

| Result | Coverage |
| --- | --- |
| `equivalent:true`, `proof:"exhaustive"` | At most 16 free bits. All binary assignments match, plus the enabled four-state corners. This does not enumerate every possible combination of X and E. |
| `equivalent:true`, `proof:"sampled"` | More than 16 free bits. The checked vectors match. Other inputs can still differ. |
| `equivalent:false`, `proof:"counterexample"` | The first differing vector, including `inputs`, `outputs_a`, `outputs_b` and `differing_outputs` in A's order. Replay the input map as one truth-table vector on A without specifying fixed inputs again. |

Wide sweeps start with zeros, ones, alternating masks, each word's sign bit, walking ones and zeros, then individual pins set to all ones. Both modes include all-X, all-E and individual X/E pins with the other free pins zero by default. Set `four_state_corners:false` to skip these. Sampled mode finishes with `samples` SplitMix64 vectors (1–262,144, default 16,384) using the unsigned 64-bit `seed` (default 1). Each free pin takes the low bits of the next word. The sample count excludes the corner vectors. The CLI equivalents are `--other-path`, `--fixed-inputs`, `--samples`, `--seed` and `--four-state-corners true|false`.

The result identifies both circuits and reports `elapsed_ms`, total and free input bit counts and `evaluated_vectors`. The count includes corners and stops at the first failing lane.

## Declarative tests

A test runs in a fresh, private simulation of the selected circuit (default `main`). Session tests use the current in-memory project. Start a session with `project_open` or `project_create`. Success, assertion failure and execution errors all leave the session's interactive simulation, RAM, input values and plugin state untouched. The default `reset:true` resets the new simulator before setup. `reset:false` uses its initial open state. For repeatability, tests use seed 1 for Random components whose document seed is automatic (zero).

Save this standalone spec as `counter-test.json` in the repository or package root.

```json
{
  "path": "examples/agent/counter.lrs",
  "circuit": "Counter",
  "mode": "auto",
  "watch": ["Clock", 3],
  "steps": [
    {"assert": {"target": 3, "op": "eq", "value": 0}},
    {"run": {"ticks": 16, "until": {"target": 3, "op": "eq", "value": 3}}},
    {"assert": {"target": 3, "op": "eq", "value": 3, "message": "Counter did not reach 3"}}
  ],
  "vcd": {"output": "counter.vcd", "signals": ["Clock", 3], "max_samples": 17}
}
```

```sh
logisim-agent --root . test --spec counter-test.json
```

This example passes two assertions in five ticks. The standalone command exits successfully only if the suite passes. A failed assertion returns a successful protocol envelope with `data.passed:false` and a nonzero exit status. A malformed request or execution error returns `ok:false`. Spec files follow the 8 MiB request limit and duplicate-key rules. Relative paths in the spec start at `--root` or the working directory, independent of the spec file's directory.

For session CLI use, omit `path` from the spec. Choose a fresh VCD output or omit `vcd` when repeating a test. With the same counter project open, either send the session spec file or supply inline steps.

```jsonl
["simulation","test","--session","ID_FROM_OPEN","--spec","session-test.json"]
["simulation","test","--session","ID_FROM_OPEN","--steps","[{\"tick\":{}},{\"assert\":{\"target\":3,\"op\":\"eq\",\"value\":1}}]"]
```

MCP takes the spec fields directly alongside `session`.

```json
{"name":"simulation_test","arguments":{"session":"ID_FROM_OPEN","watch":[3],"steps":[{"tick":{}},{"assert":{"target":3,"op":"eq","value":1}}],"vcd":{"output":"first.vcd","signals":[3]}}}
```

Use one operation per object. The optional `setup` list runs before the first sample. It accepts `memory_write`, `set_input` and `plugin_action`. A setup RAM load can also use `{"ram":"CPU/Data","hex_path":"program.hex"}`. Include at least one entry in `steps`. The combined limit is 4,096 operations and 1,000,000 requested ticks plus event batches, counting each `run` at its full bound.

| Step example | Effect |
| --- | --- |
| `{"set_input":{"target":"Start","value":1}}` | Drive a root input. Use `unknown:true` instead of a value for a three-state Pin. |
| `{"plugin_action":{"target":1,"action":"key","argument":"{\"type\":\"release_all\"}"}}` | Invoke a declared root plugin action with the same argument and keyboard validation as interactive control. |
| `{"memory_write":{"target":"CPU/Data","address":2,"words":[1,"0xAB"]}}` | Edit live RAM. The same fill, count, clear and hex file rules apply as for `simulation_memory_write`. |
| `{"step":{"count":2}}`, `{"settle":{}}` | Propagate up to two pending event batches or settle fully. Set top-level `auto_settle:false` to queue stimuli after setup for manual propagation. |
| `{"tick":{"count":2}}`, `{"run":{"ticks":16}}` | Advance settled clocks. Step and tick default to one. A run accepts the same optional `until` tree as `simulation_run`. Follow it with an assertion to require a particular result. |
| `{"assert":{"target":"CPU/Result","op":"eq","value":"10X1"}}` | Compare the current port value with `eq`, `ne`, `lt`, `le`, `gt`, `ge`, `has_x`, `has_e` or `is_known`. The last three omit `value`. |
| `{"assert_memory":{"target":"CPU/Code","address":0,"words":[5,6]}}` | Compare a RAM or ROM range. Both assertion forms accept an optional `message`. |
| `{"reset":{}}` | Reset and settle the private simulator. Elapsed test ticks remain cumulative. |

The report includes `passed`, `assertions_passed`, `assertions_total` (all declared assertions), elapsed `ticks`, executed `steps` excluding setup, `root`, final `watch.signals`, `vcd` and `failure`. The first failing assertion ends the test. Its report includes the zero-based `step_index`, elapsed `tick`, original `assertion`, `target`, `message`, `expected`, `actual` and `recent_trace`. Actual signal values contain width, four-state binary and nullable number. Memory mismatches show word arrays. The last 16 samples give binary values in watch order, starting after setup and sampling each settled tick and each non-clock stimulus, step, settle or reset. Assertions do not consume samples.

## Parallel test suites

Use `simulation_batch` to run 1–256 isolated [tests](#declarative-tests) in one session. Fresh cases share the project and compiled template for their selected root. Each case owns its RAM, simulation state and plugin instances. A fresh suite needs only an open project. Checkpoint cases require a saved checkpoint in the same session.

For a standalone suite, save the following as `suite.json` in the package or repository root. Run `logisim-agent --root . test --spec suite.json --jobs 4`. The command opens the project once and exits successfully only if every case passes. A standalone single-test file with `steps` still works, including with `--jobs`.

```json
{
  "path": "examples/agent/counter.lrs",
  "watch": ["Clock", 3],
  "cases": [
    {"name": "first edge", "steps": [
      {"tick": {}},
      {"assert": {"target": 3, "op": "eq", "value": 1}}
    ]},
    {"name": "three counts", "steps": [
      {"run": {"ticks": 5}},
      {"assert": {"target": 3, "op": "eq", "value": 3}}
    ]}
  ]
}
```

In the session CLI, omit `path` from the spec and supply the session separately. These examples show file and inline forms.

```jsonl
["simulation","batch","--session","ID_FROM_OPEN","--spec","session-suite.json","--jobs","4","--fail-fast"]
["simulation","batch","--session","ID_FROM_OPEN","--cases","[{\"steps\":[{\"tick\":{}}]}]"]
```

For MCP, pass the fields directly in `tools/call`. This example compares continuing from a checkpoint with resetting the private branch first.

```json
{
  "name": "simulation_batch",
  "arguments": {
    "session": "ID_FROM_OPEN",
    "checkpoint": "ckpt-1",
    "watch": [3],
    "cases": [
      {"name": "continue", "steps": [{"tick": {}}]},
      {"name": "reset", "reset": true, "steps": [{"tick": {}}]}
    ]
  }
}
```

- Cases inherit `circuit`, `mode`, `auto_settle`, `reset` and `watch` when omitted. Use `watch:[]` for an empty watch. Each case requires `steps` and can include a `name` of up to 128 characters, `setup` and `vcd`. To compare firmware, vary the `hex_path` in each case’s RAM setup.
- A case can select or override `checkpoint`. A checkpoint supplies its own circuit and mode, so omit both alongside it and in any case inheriting it. Fresh cases reset by default. Checkpoint cases preserve the saved state by default. Test ticks count elapsed ticks in that case.
- `jobs` accepts 1–64. The default uses available parallelism up to 64. Worker count is capped at the number of cases. CLI `--jobs` overrides the file. With `fail_fast:true` or `--fail-fast`, a failed assertion or case error skips cases that have yet to start. Already running cases finish, so the skipped set can vary with scheduling. The default runs every case.
- The Agent checks operation bounds, checkpoint handles and rooted paths before launching workers. Give each VCD a distinct destination using `output` or its alias `path`. Duplicate resolved destinations reject the whole batch with `invalid_arguments`.

A completed batch returns `session_id`, `jobs`, `total`, `passed`, `passed_count`, `failed_count`, `error_count`, `skipped_count` and input-ordered `cases`. Each entry includes a zero-based `index`, optional `name`, `passed` and `status`. A `passed` or `failed` entry includes the test report. An `error` entry carries a structured `error`, including a possible worker `memory_limit`. A `skipped` entry ran no steps. Check `data.passed` even when the envelope has `ok:true`. A batch rejected at preflight returns `ok:false`.

## VCD waveform export

`simulation_run`, `simulation_test` and individual `simulation_batch` cases accept `vcd` with a new `.vcd` output, optional `signals` (defaults to `watch`) and optional `max_samples`. Select 1–256 signals. The first line is a CLI argument array. The second gives MCP `tools/call` parameters for a different destination on the same counter project.

```jsonl
["simulation","run","--session","ID_FROM_OPEN","--ticks","6","--watch","[\"Clock\",3]","--vcd","{\"output\":\"run.vcd\"}"]
{"name":"simulation_run","arguments":{"session":"ID_FROM_OPEN","ticks":6,"vcd":{"output":"clock.vcd","signals":["Clock",3],"max_samples":7}}}
```

The IEEE 1364 dump starts at `#0` with the current values, using one nanosecond per elapsed simulation tick. Instance paths become nested module scopes. Signal identifiers `v0`, `v1` and so on follow request order. Only changes are emitted. Multiple stimuli at the same tick share a timestamp. Both unknown `X` and conflict `E` become `x`, as noted in the VCD comment. Use the JSON trace to distinguish them.

The initial sample counts toward the maximum of 100,000 samples. VCD sampling is independent of `sample_every`. Output is limited to 16 MiB, checked under `--root`, then published atomically with the project's create-only lock protocol. The response reports `path`, number of `signals`, `samples` and `bytes`. A failed assertion still produces its waveform. Export errors leave no partial waveform. An interactive run may already have advanced if it reaches a limit during capture.

## Editing a project session

Pass `project_patch` a `session`, an explicit `dry_run` boolean, and an ordered `ops` array. A preview returns provisional IDs. Applying the same batch to the same session state returns the same IDs. A failed operation rolls the whole batch back and reports its zero-based `error.details.op_index`. A committed edit invalidates the previous simulation observation. Call `simulation_open` again to observe the edited project.

```jsonl
{"tool":"project_patch","arguments":{"session":"ID_FROM_OPEN","dry_run":true,"ops":[{"op":"update_component","circuit":1,"id":12,"properties":{"label":"A","facing":"west"}}]}}
{"tool":"project_patch","arguments":{"session":"ID_FROM_OPEN","dry_run":false,"ops":[{"op":"update_component","circuit":1,"id":12,"properties":{"label":"A","facing":"west"}}]}}
{"tool":"project_save","arguments":{"session":"ID_FROM_OPEN","expected_sha256":"SHA_FROM_OPEN_OR_LAST_SAVE","backup":true}}
```

Use IDs from your snapshot. After reviewing the preview, repeat the patch with `dry_run:false`, then save. The `project_patch` input schema describes the operations for circuits, wires and components, including `add_plugin` and `update_plugin` for Wasm instances. Port positions use canvas coordinates, component colors use RGBA and Splitter mappings use zero-based branch indices or null. Include `circuit` when a numeric item ID occurs in multiple circuits. All wire edits use core's final segment normalization.

- Circuits — `layout_circuit`, `add_circuit`, `rename_circuit`, `remove_circuit`, `set_main_circuit`
- Subcircuits — `set_appearance`, `reset_appearance`, `extract_subcircuit`, `auto_partition`
- Components — `add_component`, `move_component`, `update_component`, `remove_component`
- Wires — `add_wire`, `remove_wire`, `connect_ports`, `connect_net`, `route_nets`
- Wasm instances — `add_plugin`, `update_plugin`

### Batch aliases

Bind an optional `alias` on `add_circuit`, `add_component`, `add_plugin` or `extract_subcircuit`. Extraction binds the definition and can also bind its new instance with `instance_alias`. Names are case-sensitive, match `[A-Za-z0-9_.-]{1,64}` and share one namespace. The corresponding `changes` entry includes the alias and assigned IDs. Bindings last for that patch only. They are absent from snapshots and saved files.

| Purpose | Choose one field |
| --- | --- |
| Owning circuit of a component, plugin or wire operation | `circuit` or `circuit_alias`. Required for additions and semantic connections. Optional when the target identifies its owner unambiguously. |
| Definition to instantiate with `add_component` of kind `subcircuit` | `circuit_id`, `circuit_agent_id` or `circuit_target_alias` |
| Existing item or circuit to change | `id`, `agent_id` or `alias`. Wires have no alias binding operation, so use one of their IDs. |

Only earlier additions in the same batch can be referenced. A duplicate binding, unknown name, wrong kind or mismatched owner returns `invalid_edit` at the failing operation and discards the entire patch. [The creation example](#creating-a-native-project) places a child instance and updates a Pin without a snapshot between edits.

### Connecting ports

Send these lines to one `logisim-agent cli` process. Replace `ID_FROM_CREATE` with the returned `data.session_id`. Only component placement needs coordinates. One patch wires a Pin to an inverter and branches its output to two LEDs.

```jsonl
{"tool":"project_create","arguments":{"path":"lights.lrs","id_seed":"lights/v1"}}
{"tool":"project_patch","arguments":{"session":"ID_FROM_CREATE","dry_run":false,"ops":[{"op":"add_component","circuit":1,"kind":"Pin","alias":"a","position":[0,0]},{"op":"add_component","circuit":1,"kind":"NOT Gate","alias":"inv","position":[100,0]},{"op":"add_component","circuit":1,"kind":"LED","alias":"top","position":[200,-40]},{"op":"add_component","circuit":1,"kind":"LED","alias":"bottom","position":[200,40]},{"op":"connect_ports","circuit":1,"from":{"alias":"a","port":"io"},"to":{"alias":"inv","port":"in0"}},{"op":"connect_net","circuit":1,"endpoints":[{"alias":"inv","port":"out"},{"alias":"top","port":"in"},{"alias":"bottom","port":"in"}]}]}}
```

Use `connect_ports` with `from` and `to`, or `connect_net` with an ordered array of 2–64 `endpoints`. Both operations require exactly one of `circuit` and `circuit_alias`. Each endpoint needs two fields.

| Field | Meaning |
| --- | --- |
| One of `id`, `agent_id`, `alias`, `label` | Select a component in that circuit. Labels must be nonempty, exact and unique. Duplicates return `ambiguous_target`. |
| `port` | Use a zero-based index or a name from `project_snapshot`, including subcircuit pin names and Wasm port IDs. An exact name wins, then a unique ASCII case-insensitive match. An unknown name returns `invalid_edit` with `details.available_ports`. |

The router checks concrete widths before searching. A mismatch returns `width_mismatch` with `details.widths` in endpoint order. Widthless ports such as Probes appear as `null`. Routes grow from the first endpoint on a 10-unit grid. Each subsequent leg joins the nearest remaining terminal to the growing tree, breaking ties by position and then net ID. Routes can branch from existing wires on that net and cross unrelated wires straight through their interiors. Place components on the grid with space around terminals.

By default, `fallback:"error"` rolls back the patch with `route_blocked` if the bounded search fails. Set `fallback:"tunnel"` to try short, collision-checked stubs with matching tunnels instead. Use `style:"tunnel"` to skip direct routing. With `fallback:"tunnel"`, an optional `tunnel_name` supplies a fresh, nonblank label of at most 64 characters. The default is the first unused `net_1`, `net_2`, and so on. Tunnels use the concrete endpoint width or one bit if all endpoints are widthless. Blocked stubs also roll back the patch.

Each entry in `changes` reports the resolved circuit and `mode` (`wire`, `tunnel` or `already_connected`). The `wires` array includes normalized endpoints and both IDs. The `tunnels` array includes IDs, labels, positions and widths. Reconnecting a complete net adds nothing. Preview with `dry_run:true` to see the same changes before applying and saving.

### Component layout

Use `layout_circuit` in a patch with `circuit` or `circuit_alias`. Without a nonempty `nets` list, placement follows the current wires, shared contacts and named tunnels. For unwired components, pass the logical signals as lists of 2–64 [endpoints](#batch-routing) each. These replace inferred connectivity, so temporary positions can coincide. Each terminal may occur only once. Unlike `route_nets`, layout takes the endpoint arrays directly.

```python
signals = [
    [{"alias": "a", "port": "io"}, {"alias": "inv", "port": "in0"}],
    [{"alias": "inv", "port": "out"}, {"alias": "lamp", "port": "in"}],
]
patch = (sdk.PatchBuilder(policy=ctx.policy)
         .add_component("Pin", (40, 80), alias="a")
         .add_component("NOT Gate", (0, 0), alias="inv")
         .add_component("LED", (0, 0), alias="lamp")
         .layout_circuit(1, signals, pinned=[{"alias": "a"}], origin=(160, 40))
         .route_nets(1, [{"endpoints": group} for group in signals]))
project.patch(patch)
```

The engine orders logic left to right, keeps feedback groups together and makes four ordering passes to reduce crossings. Text occupies a header above the logic. Placement uses inclusive body and port bounds. External labels may need additional space. The default `origin` is `[40,40]`. Both coordinates must align to the 10-unit grid. `column_gap` and `row_gap` default to 100 and 60 and accept multiples of 10 from 20 through 1000. `pinned` accepts distinct component references by `id`, `agent_id` or `alias`. Overlapping fixed bodies fail the patch. Set `place_single_fanout_constants:false` to disable placing and orienting single-use Constant, Ground and Power sources near their consumers.

**Layout can disconnect existing wiring.** It keeps wire coordinates by default. To rebuild a wired sheet, capture its endpoints before editing, pass `clear_wires:true` and follow layout with `route_nets` in the same patch. Clearing removes wires after inference and keeps Tunnel components. The change reports `moved_components` (including facing changes) and `cleared_wires`.

### Batch routing

Use `route_nets` within `project_patch` to route a nonempty list of signals together. Supply `circuit` or `circuit_alias`. Each request takes 2–64 endpoints with the same addressing as `connect_net`. The optional `policy` is a [RoutingPolicy](#authoring-policy). For example, after placing components in a patch, add this operation using their aliases.

```json
{"op":"route_nets","circuit":1,"policy":{"tunnel_policy":"auto","max_wire_span":1200},"nets":[{"name":"enable","endpoints":[{"alias":"a","port":"io"},{"alias":"inv","port":"in0"}]},{"style":"wire","endpoints":[{"alias":"inv","port":"out"},{"alias":"top","port":"in"},{"alias":"bottom","port":"in"}]}]}
```

| Tunnel policy | Selection with the default `style:"auto"` |
| --- | --- |
| `never` | Wire every net directly. A blocked route fails the patch. |
| `global_only` | Use tunnels when the distinct endpoint count reaches `max_fanout_direct` (default 8). Smaller nets require direct wiring. |
| `congested` | Try wires first. Use tunnels on blockage or when endpoint span, crossings against existing routes or distinct endpoint count exceed an explicit limit. |
| `auto` | Apply the same thresholds with defaults of 1600 units, 14 crossings and 10 endpoints. Skip direct search when span or endpoint count already exceeds the limit. |

`style:"wire"` requires direct wiring. `style:"tunnel"` requests stubs where tunnels are enabled. The `never` policy and `zero_tunnel` preset always require wires. Supply `name` for a preferred tunnel label of up to 64 characters. Collisions receive suffixes such as `_2`, shortening the base as needed. Missing or unusable names use the first free `net_N`. In `auto`, crowded pins can reach a nearby tunnel by wire. If the labels cannot fit, a direct route may exceed a default threshold. Explicit thresholds and forced tunnel requests remain binding. If no permitted route succeeds, the entire patch rolls back.

The router starts with short local nets, grows branches from existing trunks, tries the opposite endpoint order on a blocked initial or recovery search, and retries congested or blocked routes for up to `congestion_passes` passes. `compact` discourages turns, `low_crossing` raises crossing costs and `balanced` is the default. The result's `nets` follow request order and report `mode`, `wires_added`, `tunnels_added`, `crossings`, `span` and `tunnel_label`. The `summary` includes `routed_wire`, `routed_tunnel`, `already_connected`, `total_wires_added`, `total_tunnels_added` and `total_crossings`. Shared crossings count once in the total. Added segments describe the plan before final normalization. Use `wires` for surviving segment IDs.

### Partitioning a sheet

Use `auto_partition` with `circuit` or `circuit_alias` and an optional [AuthoringPolicy](#authoring-policy). To choose groups explicitly, give each a unique definition `name`, a disjoint selection of `components` by ID, persistent ID or alias, and optional `alias`, `instance_alias` and grid `position`. The same directional cut and Pin restrictions as [manual extraction](#extracting-a-subcircuit) apply.

```json
{"op":"auto_partition","circuit":1,"groups":[{"name":"Decode","components":[{"alias":"decoder"},{"alias":"enable_gate"}],"alias":"decode","instance_alias":"stage"}],"policy":{"routing":{"tunnel_policy":"congested","max_crossings":3}}}
```

Omit `groups` and enable `subcircuits.auto_subcircuits` or supply `subcircuits.max_components_per_sheet` to infer connected groups. Shared low-fanout nets get priority. Pins, controls, clocks, displays, probes, text, tunnels and Wasm components remain on the parent. Automatic extraction skips singletons. The default automatic budgets are 128 components including generated Pins and 32 external ports per child. Explicit limits apply to both modes. The sheet limit constrains children and does not guarantee a particular parent size.

```json
{"op":"auto_partition","circuit":1,"name_prefix":"Stage","policy":{"subcircuits":{"auto_subcircuits":true,"max_components_per_sheet":64,"max_external_ports":12},"routing":{"tunnel_policy":"auto"}}}
```

Automatic names start at `Block_1` by default and skip existing names. Each extraction routes the child boundary as a batch, creates a labeled symbol and reconnects the parent as a second batch under `policy.routing`. The operation reports `before` and `after` parent counts for components, wires and tunnels. Each entry in `extracted` gives `circuit_id`, `name`, moved `component_count`, `port_count`, `instance_id` and `position`. Its `moved_components` list pairs each old `source_id` with its child `id`, `agent_id` and `position`, so a script can follow a watched signal into the new instance. A failed cut, layout or route rolls back every group.

### Extracting a subcircuit

Continue the [lights example](#connecting-ports) in the same session. The inverter has numeric ID 2. This patch moves it into a reusable definition, styles the symbol and connects the new instance to both LEDs. Replace `ID_FROM_CREATE` with the session ID.

```jsonl
{"tool":"project_patch","arguments":{"session":"ID_FROM_CREATE","dry_run":false,"ops":[{"op":"extract_subcircuit","circuit":1,"components":[{"id":2}],"name":"Inverter","alias":"inv","instance_alias":"stage","position":[50,-30]},{"op":"set_appearance","circuit_alias":"inv","width":80,"height":60,"title":"NOT","pin_labels":false,"ports":[{"pin":{"label":"in_0"},"side":"west","offset":30},{"pin":{"label":"out_0"},"position":[80,30]}]}]}}
{"tool":"project_check","arguments":{"session":"ID_FROM_CREATE"}}
```

For `extract_subcircuit`, identify the source with exactly one of `circuit` or `circuit_alias`. Supply a unique circuit `name` and a nonempty `components` array of distinct references, each with one of `id`, `agent_id` or `alias`. Leave the source circuit's Pins in place. Text can move with the selection. Keep all Tunnels sharing a nonempty label on the same side of the cut.

The Agent moves internal wires with the components and trims unused branches in the parent. Each crossing net gets a Pin of the inferred width (one bit for a widthless net). A driver inside makes it an output. External or undriven nets become inputs. A unique attached Pin or Tunnel name supplies the label where possible. Other labels use `in_0`, `out_0` and successive numbers. Conflicting widths return `width_mismatch`. Drivers on both sides require a bidirectional link and return `invalid_edit`.

Use `position:[x,y]` to place the instance anchor on the 10-unit grid. Otherwise the Agent centers the symbol near the selection and searches nearby for clearance. Both sheets use the [port router](#connecting-ports) and honor `fallback:"error"` (default) or `fallback:"tunnel"`. To customize the new symbol before routing the parent, put `set_appearance` immediately after extraction. Later operations can use `circuit_target_alias` to place additional instances and `instance_alias` as the first instance's component alias.

The change reports `new_circuit_id`, `new_circuit_agent_id`, `instance_id`, `instance_agent_id`, the chosen `position` and any aliases. Use `moved_components` to map each `source_id` to its new IDs. Inspect `boundary_pins` for names, directions, widths and locations. The normalized `wires` and generated `tunnels` include their owning `circuit`. A failed cut, route or hierarchy check discards the entire patch.

### Subcircuit appearance

Use `set_appearance` to replace a definition's symbol. Use `reset_appearance` with the same target to restore the derived interface. Choose exactly one of `circuit`, `circuit_alias`, `id`, `agent_id` or `alias`. Both operations report `circuit`, `bounds` and `interface_ports`. Existing parent wires keep their coordinates. Moving a port can therefore disconnect a wire or make a new contact. Check the parent after editing and reconnect ports as needed.

All layout fields are optional. The box starts at `[0,0]` relative to the anchor and faces east.

| Field | Meaning |
| --- | --- |
| `width`, `height` | Multiples of 10 from 20 through 2000. Omitted dimensions are sized from the text and ports. |
| `title`, `pin_labels` | The centered title defaults to the circuit name. Use `""` to omit it. Pin labels are shown by default. |
| `fill`, `stroke` | RGB byte triples. Defaults are `[244,248,252]` and `[23,39,56]`. |
| `ports` | Each entry identifies a `pin` by one of `id`, `agent_id`, `alias` or a unique exact `label`. Supply either `side` with optional `offset`, or `position:[x,y]` on the box boundary. |

Offsets run down from the top on `west` and `east`, and right from the left on `north` and `south`. Coordinates and offsets must be multiples of 10. The Agent reserves explicit locations first, then fills free slots at a preferred pitch of 20. Omitted Pins go west for inputs and east for outputs. Repeated Pins, overlapping ports, out-of-bounds locations and off-grid edits return `invalid_edit`.

### Saving and converting projects

Use native `.lrs` for new projects. Release packages include only native examples. The repository keeps legacy course copies in `examples/course/circ/` for compatibility checks. The Agent can still read, save and export the supported legacy `.circ` subset.

For CLI flags, put `{"ops":[...],"expected_sha256":"..."}` in an edits file (the hash is optional). A running `logisim-agent cli`, `project create` or `project open` process also accepts argument arrays on stdin.

```jsonl
["project","patch","--session","ID_FROM_OPEN","--ops","edits.json","--dry-run"]
["project","patch","--session","ID_FROM_OPEN","--ops","edits.json","--apply"]
["project","save","--session","ID_FROM_OPEN","--expected-sha256","SHA_FROM_OPEN_OR_LAST_SAVE"]
```

On the first `project_save` after `project_create`, omit `expected_sha256` to create a new file. An existing target returns `conflict`. To replace it deliberately, supply its current SHA-256. A missing or mismatched target then returns `conflict`. A new file has `backup_path:null`. After a successful save, snapshots report `saved:true` and the new `source_sha256`. This indicates a disk baseline even if later edits remain in memory.

For opened and previously saved projects, explicit save checks the current file against the session's last disk SHA even when the caller omits the hash. By default it atomically rotates the original bytes to `<file>.bak`. Use `--no-backup` or `backup:false` to skip rotation. A backup failure stops the save. A later target-write failure may leave a complete backup. Agent writers coordinate on a persistent empty `<file>.lock` sidecar. Partial imports are read-only. Saving preserves the current numeric IDs. Reopening allocates numeric IDs for the new session.

Use `project_convert` with `session` and `output` to write a separate `.lrs` or `.circ` copy. Conversion works before the first save, rebases plugin paths to the copy’s directory, and leaves the original session unsaved. The equivalent command in a running CLI session is `["project","convert","--session","ID","--output","board.lrs"]`. A new target is create-only. To replace an existing target, pass its byte SHA-256 as `expected_output_sha256` (CLI `--expected-output-sha256`). Replacement keeps a one-generation backup by default. The response identifies the copy by `path`, `format` and `sha256`. In both CLI and MCP, `project_save` continues to write the path and format opened by that session, including XML for an open `.circ`.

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

For a subcircuit, pass the owning circuit and the existing target definition separately, for example `{"op":"add_component","circuit":1,"kind":"subcircuit","circuit_id":2,"position":[100,100]}`. You can substitute the target definition’s `circuit_agent_id` or `circuit_target_alias` for `circuit_id`. The owner can also use `circuit_alias`. Its snapshot includes the target name and pin bindings in `circuit_name` and `interface_ports`. Edit its label, font, facing or position. Editing the target Pins updates instance interfaces. Recursive references and removal of a referenced definition are rejected.

Storage patches edit the document attributes. Use the simulation tools for live state. When narrowing a Counter below its current maximum, supply a fitting `counter_max` in the same operation.

## Persistent object IDs

Each circuit, component and wire in `project_snapshot` has a persistent `agent_id` alongside its numeric `id`. For example, a Pin snapshot includes `{"id":3,"agent_id":"c-0123456789abcdef0123456789abcdef","kind":"Pin"}`. Pass exactly one of `id`, `agent_id` or an available [batch alias](#batch-aliases) when moving, updating or removing a component, removing a wire, updating a plugin instance, or renaming, removing or setting the main circuit. Across sessions, use the saved `agent_id` directly. If you also supply `circuit`, it must match the owner. A new snapshot maps each persistent ID to its current numeric ID.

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
