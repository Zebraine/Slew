# Project Formats

[Docs index](README.md) · [Project README](../README.md) · [Desktop](desktop.md) · [CLI](cli.md)

**File → Open…**, **Recent Projects** and `slew-cli` open both native `.lrs` and legacy `.circ` projects. New features and performance benchmarks target **native `.lrs` only**.

## Native projects

`.lrs` is the default for new projects and **Save As…**. The desktop and CLI open all four versions automatically. Use `slew-cli inspect file PROJECT.lrs` to inspect the document. It embeds every circuit definition and keeps [Wasm dependencies](plugins.md#loading-and-dependency-resolution) external. Persistent IDs bind subcircuits and custom appearance ports. Wires retain their coordinates.

Each file starts with `LRS\0` and a big-endian 16-bit version, followed by a definite-length packed CBOR map tagged `slew-project`. The header and payload versions must match. The file limit is **8 MiB**. Slew saves the lowest version that can represent every circuit in the project. Higher versions take precedence when features are combined.

- **v1** is the baseline for public local circuits without circuit library sources. Wasm dependencies alone still use v1.
- **v2** applies when a circuit library source, private circuit or snapshot origin is present.
- **v3** applies when any circuit contains a [Frame annotation](desktop.md#frame-annotations). It retains the v2 library fields. Each Frame requires `properties.frame` with integer `width` and `height` (20–10,000 each) and a `fill_alpha` byte (0–255). The top-left `position` and opposite corner must both lie within ±1,000,000 on each axis. The title uses `label` and `font`. The RGB channels in `color` and the `color_alpha` byte are independent of the fill setting. Versions 1 and 2 reject the Frame kind and its properties. Removing the last Frame restores v1 or v2 when the project has no v4 features.
- **v4** applies when any circuit uses Bit Slice, Reduction Gate, Reset Pulse, LED Bar, Breakpoint, Callout or an extended Hex Digit Display. It retains the v3 Frame and library fields. A one-digit display with a decimal point keeps its original encoding in every version. Other displays store `hex_digits` (1–8) and `hex_show_dp` in `properties.io`. Versions 1–3 reject the new components and extended displays. Pulse countdowns, breakpoint state and hits stay in the simulator.

Changing the digit count through the Inspector or CLI defaults the decimal point to enabled only for one digit. An explicit `show_dp` overrides that default. A single digit with the dot disabled also requires v4. Removing the last v4 feature restores the appropriate version from v1 through v3 on the next native save.

The six new kinds append `bit_slice`, `reduction_gate`, `reset_pulse`, `led_bar`, `breakpoint` and `callout` after `frame` in the packed kind order. Their corresponding property records use the same names except for `reduction` on Reduction Gate. Each kind requires its own record. A Callout runs from `position` to `position + (dx, dy)`. Each offset is at most 10,000 in magnitude, the offsets cannot both be zero, and both endpoints must lie within ±1,000,000 on each axis.

In v2–v4, project slot 5 holds `circuit_libraries` (up to 64 sources). Each record contains an ID, display name, relative path hint, optional absolute fallback and `content_sha256` of the source bytes. When the CLI can store a relative circuit library path, a new import leaves the fallback empty. Circuit slots 7 and 8 hold `visibility` and nullable `library_origin`.

A local circuit has a null origin. An imported snapshot records its library ID, upstream circuit `agent_id`, interface fingerprint, `pin_map` and `transitive` flag. The map pairs each local Pin’s persistent component `agent_id` with its upstream Pin’s `agent_id` one to one. Slew rebuilds the local numeric IDs on open. The main circuit stays local. Legacy `.circ` export refuses to write a project that would lose a v4 feature, Frame annotations, library metadata or visibility.

## Portable bundles

Use a `.lrsb` file to move a project with its dependencies. [Desktop export](desktop.md#portable-bundles) and [CLI export](cli.md#install-libraries-and-transfer-projects) include the native project and every required Wasm module. Original circuit libraries are optional. Their bytes must match the saved SHA-256. Their dependency hints must be empty or relative, with no `..` components or absolute fallbacks. You can omit offline sources and still use the embedded snapshots.

A v1 bundle starts with `LRSB\0`, a big-endian 16-bit `1` and one definite-length packed CBOR map. Its six numeric slots, starting at zero, are `format` (`slew-bundle`), `version` (1), `project_name`, `project_bytes`, `wasm_modules` and `circuit_libraries`. Files are CBOR byte strings. Export is deterministic for the same inputs.

- Wasm records contain `plugin`, `version`, `filename`, `sha256` and `bytes`, sorted by plugin ID and version.
- Circuit source records contain `id`, `name`, `filename`, `sha256` and `bytes`, sorted by ID.
- The entire frame is limited to **64 MiB**. The project and up to 64 source files are each limited to 8 MiB. Up to 32 Wasm records can each hold 16 MiB on the wire. The host enforces a 4 MiB module limit. Envelope strings allow 512 UTF-8 bytes each and filenames at most 128 characters.

Inspection and import check the frame and native documents, reject unsafe or duplicate filenames, verify each dependency’s SHA-256 and check the full set of required modules against ABI 5, plugin IDs, versions and saved tool definitions. Inspection reports the project digest without installing files.

Import stages files, reuses byte-identical dependencies and publishes the project last. An existing project or a conflicting dependency stops import by default.

- **`local`** (default) writes `plugins/<safe-plugin-id>/<filename>` and `libraries/<filename>` beside the project.
- **`global`** writes dependencies directly into the user store. Slew clears project-relative Wasm hints and uses filenames for included circuit sources. Keep that store in the search path when reopening the project.

## Legacy `.circ` (frozen)

- Supports reading, writing, explicit export, conversion and crash recovery for a frozen subset of **Logisim-ITA v2.16.2.2** XML.
- Incomplete imports report every omission and protect the original file from accidental overwrite.
- Imported `.circ` libraries are copied as editable snapshots with isolated namespaces rather than simulated `file#` live links.
- Other editors may discard extension attributes such as `agent-id`.
- The repository and release packages ship [native examples](../examples/README.md). Legacy import and export tests use inline XML or temporary files to preserve coverage of historical plugin identities.

## Saving, recovery and conversion

- **Save** and crash recovery preserve the format of the opened file.
- **Save As…** changes the working file and format. Choosing **Legacy Logisim (*.circ)** checks whether XML can preserve all document features and refuses to write if the export would be lossy.
- To write a separate converted copy while keeping the current session bound to its original file, run:

```sh
slew-cli convert INPUT.lrs --output COPY.circ
slew-cli convert INPUT.circ --output COPY.lrs
```
