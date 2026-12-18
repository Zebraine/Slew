# 0012 — Reorganize Headless Service as `logisim-cli`, Remove MCP and Move Policies into Python Scripts

## Status

Accepted (Steps 1 and 2 implemented, Step 3 pending)

## Context

The headless crate (`logisim-agent`) accumulated 34 tools, 20 patch operations, a 1,602-line MCP JSON-RPC transport, a 598-line hand-rolled CLI parser dumping full JSON schemas on `--help`, embedded Markdown documentation generation, and 11 circuit-level policy flags on `script run`. In practice:

1. **Fragmented CLI UX**: Seven incompatible invocation styles (`cli`, `mcp`, `test`, `lrs`, `schema`, `sdk`, `script`, plus verb groups where `project open` silently blocks on stdin) made discovery difficult for both humans and LLMs.
2. **Embedded documentation & massive help dumps**: Dumping all tool schemas on `--help` and compiling Markdown renderers into the binary violated progressive discovery and coupled prose to the binary.
3. **Misplaced policy control**: Routing, tunneling, partitioning, and layout strategies belong inside circuit-building scripts where different circuits need different policies—not as global CLI flags on the script runner.
4. **High MCP maintenance tax**: Maintaining a parallel JSON-RPC 2.0 protocol, four MCP revisions, and hand-written JSON schemas added ~1,600 lines of boilerplate across 12 test suites without beating terminal CLI + typed Python scripts for real hardware engineering workflows.
5. **Weak Python LSP ergonomics**: Returning untyped `dict[str, Any]` values and exposing minimal `.pyi` stubs under `schema --format python-stubs` prevented Pyright/Pylance/Ruff from assisting manual and LLM script authoring.

## Decision

Reorganize and simplify the headless tool in three focused steps while keeping all headless crates GUI-free, audio-free, `#![forbid(unsafe_code)]`, and built separately from GPUI:

1. **Step 1 — Rename to `logisim-cli`, adopt `clap`, remove MCP & CLI circuit policies**:
   - Rename `crates/logisim-agent` → `crates/logisim-cli` (binary `logisim-cli`) and `examples/agent/` → `examples/cli/` across workspace, CI, packaging, whitelist, and docs.
   - Remove MCP completely (`src/mcp*` and MCP test suites) and remove the top-level `schema` command and embedded Markdown renderer (`src/schema*`).
   - Adopt `clap` (using existing locked `clap 4.6.10` builder features) with seven cohesive, progressive-help top-level command groups:
     - `run <SCRIPT.py> [--timeout SEC] [--python PATH] [-- <SCRIPT_ARGS...>]` — host-only environment boundary; all routing/tunnel/partition/layout policies are controlled inside the script.
     - `python <stubs|sdk>` — write Python interface definitions (`.pyi`) and optional standalone SDK to a caller-chosen path for LSP and authoring support.
     - `inspect <file|check|netlist|metrics|catalog>` — stateless read-only file and plugin inspection (no manual session lifecycle).
     - `sim <run|test|truth-table|equiv>` — stateless file-oriented simulation, testbench/batch execution, truth tables, and equivalence checks.
     - `convert <INPUT> --output <OUTPUT> [--migrate-legacy]` — `.lrs`/`.circ` conversion and legacy JSON `.lrs` migration.
     - `serve [--jobs N]` — single clean newline-delimited JSON session protocol for programmatic clients and the Python SDK.
     - `config <catalog|get|patch>` — portable host preference inspection and editing.
   - Global host flags (`--root`, `--wasm-cache`, `--memory-limit-mib`) apply uniformly via `clap`.

2. **Step 2 — Typed Python SDK, editor interfaces and repository guides**
   - The standard-library Python 3.10+ SDK exposes `Client`, `CliError`, typed protocol results and batch-scoped `CircuitBuilder`, `ComponentRef` and `PortRef` helpers. `Project.edit` submits one atomic patch on clean exit. `PatchBuilder` remains available for raw operations.
   - Scripts choose `RoutingPolicy` and `SubcircuitPolicy` through `AuthoringPolicy`, with per-operation overrides and per-sheet `LayoutConfig`. The host validates the resulting requests.
   - Embed the [SDK](../../crates/logisim-cli/python/logisim_cli.py) and [documented stub](../../crates/logisim-cli/python/logisim_cli.pyi) as independent files. Compare their declarations via Python ASTs in integration tests. Exports need no interpreter. `python sdk` and `python stubs` print source or write to a file or existing directory. `python init DIR` creates a starter, Pyright configuration and stub. Replacement requires `--force`.
   - Maintain the [CLI guide](../cli.md) and [Python SDK guide](../python-sdk.md) in the repository. Command help owns flag details and the stub provides editor reference material.

3. **Step 3 — Migrate `examples/cli/` showcase scripts & end-to-end verification**:
   - Update `examples/cli/build_showcase.py`, `examples/cli/lumenOS/`, and `examples/cli/pipeline-interrupt/` to use `logisim-cli run` and the typed `logisim_cli` SDK with script-controlled policies.
   - Verify reproducible builds, equivalence proofs, desktop/CLI test suites, and Linux release packaging cleanly.

## Consequences

- **Benefits**: ~1,600+ lines of MCP and embedded Markdown boilerplate eliminated; progressive `clap` `--help` at every command level; clean separation between host execution boundaries and script-owned circuit policies; first-class Python LSP authoring via exported `.pyi` stubs.
- **Costs and Risks**: Breaking rename for callers invoking `logisim-agent` or `mcp`; intentional per the project policy to maintain only the latest standard without legacy compatibility drag.
- **Rollback**: Step-by-step commits allow inspecting or reverting any stage cleanly.

## Verification

- Step 1: `logisim-cli --help` and subcommand `--help` checks, zero `logisim-agent`/`mcp` references in active code/workflows, workspace + isolated `logisim-cli` tests, GUI-free dependency check, and local Linux package verification.
- Step 2 covers SDK and stub AST parity, compilation, lint and type checks, root and overwrite enforcement, the generated starter, managed multi-sheet editing and standalone plugin use.
- Step 3: End-to-end `examples/cli/` builds, LumenOS and pipeline-interrupt verification suites, workspace/isolated tests, and reproducible Linux archive check.
