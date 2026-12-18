# Project Formats

[Docs index](README.md) · [Project README](../README.md) · [Desktop](desktop.md) · [CLI](cli.md)

**File → Open…**, **Recent Projects** and `slew-cli` open both native `.lrs` and legacy `.circ` projects. New features and performance benchmarks target **native `.lrs` only**.

## Native `.lrs` v1

- The header contains `LRS\0` and a big-endian 16-bit version number (`1`). The packed CBOR payload must have the format tag `slew-project`. Earlier payload tags are rejected.
- Preserves persistent circuit, component and wire IDs. Subcircuit instances and custom appearance ports bind to these IDs, and wire endpoints keep their coordinates.
- Embeds all circuit definitions while keeping Wasm plugins as external dependencies resolved relative to the project directory.
- Default format for new projects and **Save As…**.
- Inspect native document fields without opening the desktop via `slew-cli inspect file PROJECT.lrs`.

## Legacy `.circ` (frozen)

- Supports reading, writing, explicit export, conversion and crash recovery for a frozen subset of **Logisim-ITA v2.16.2.2** XML.
- Incomplete imports report every omission and protect the original file from accidental overwrite.
- Imported `.circ` libraries are copied as editable snapshots with isolated namespaces rather than simulated `file#` live links.
- Other editors may discard extension attributes such as `agent-id`.
- Release packages ship native `.lrs` examples only. The ten archived course XML files under `examples/course/circ/` preserve their historical plugin identities for import tests. Use the native files in `examples/course/` to simulate with the bundled modules.

## Saving, recovery and conversion

- **Save** and crash recovery preserve the format of the opened file.
- **Save As…** changes the working file and format. Choosing **Legacy Logisim (*.circ)** checks whether XML can preserve all document features and refuses to write if the export would be lossy.
- To write a separate converted copy while keeping the current session bound to its original file, run:

```sh
slew-cli convert INPUT.lrs --output COPY.circ
slew-cli convert INPUT.circ --output COPY.lrs
```

- For development-era JSON `.lrs` files, migrate explicitly with:

```sh
slew-cli convert --migrate-legacy OLD.lrs --output NEW.lrs
```
