# 0022 — Unified libraries and portable bundles

## Status

Accepted, implemented

## Context

Users need to reuse circuit definitions and ABI 5 tools across projects and move
working designs between machines. Native projects already embed circuits, while
Wasm dependencies live outside the document. Editing a shared file must never
silently change an instance or disconnect a wire in a consuming project.

## Decision

Present native `.lrs` libraries and `.wasm` plugins on one library shelf. Derive
four lifecycle states at resolution time and keep them out of project files.

| State | Meaning and action |
| --- | --- |
| `Synced` | The resolved source matches the saved snapshot or module requirements. |
| `UpdateAvailable` | The source digest changed. Review interface and wiring impact before applying. |
| `SourceOffline` | The source is unavailable. Continue using embedded definitions and disable pulls. |
| `Missing` / `Mismatch` | A required dependency is absent or incompatible. Report the cause and offer relinking. Unresolved tools retain static graphics and drive `E`. |

Resolve hints in order, first relative to the project, then in the user global
store (`$CONFIG/slew/libraries/` followed by configured directories in order),
then in `plugins/` and `libraries/` beside the executable. Try the saved
absolute fallback after these three tiers. Wasm can also use a final basename
lookup in the configured plugin fallback directory. Validate module identity,
version and saved tool definitions. Never borrow modules from another document.

The v22 preferences file stores up to 16 distinct paths in
`libraries.directories` in search order. Resolve relative entries beside
the preferences file.
These host paths stay out of projects, bundles and portable settings exports.

### Circuit snapshots

A `CircuitLibrarySource` records a stable logical ID, display name, relative and
fallback hints, and SHA-256 of the exact source bytes at import or last pull.
`CircuitVisibility` exposes public definitions and hides private helpers when
publishing a library. Vendor selected definitions as read-only snapshots with
isolated local identities. Each `CircuitOrigin` records the source library,
upstream circuit agent ID, interface fingerprint, and a complete local Pin to
upstream Pin identity map. The project main sheet remains local and editable.

Vendor the reachable dependency closure in the same isolated namespace,
remapping references and appearance bindings. Mark internal dependencies
`transitive: true` and hide them from top-level pickers and exports. Only local
circuits and snapshots from the same library can reference these helpers.
Register transitive Wasm dependencies, resolving their hints relative to the
source library. Keep Wasm external to the project.

Pull updates explicitly. Match circuits and Pins by upstream `agent_id`, even
when local IDs, labels or ordering differ. Show `parent_contacts` before and
after the proposed update, including removed, moved or changed ports. Validate
the complete candidate and budgets, then replace snapshots in one undoable
transaction only after confirmation. Never overwrite the source, edit a
snapshot in place or follow a live `file#` link. **Detach to Local** removes
provenance for independent editing. **Open Source** opens the resolved
library through the normal project open flow.

### Persistence and transfer

Keep the packed CBOR field numbers and bytes of `.lrs` v1 whenever the circuit
source list is empty and every circuit is public and local. Otherwise write `LRS\0`,
big-endian u16 version 2 and a definite-length CBOR payload with version 2.
Append `circuit_libraries` at project slot 5 and `visibility` and nullable
`library_origin` at circuit slots 7 and 8. On disk both sides of `pin_map` use
persistent component agent IDs. Require matching header and payload versions,
strict fields, and the existing resource limits in both versions. Refuse lossy
legacy XML export.

Use 128-bit FNV-1a (32 lowercase hex digits) as a change indicator for interface
geometry and Pin signatures. Bind ports by source identity and compare actual
contacts before applying changes. Use SHA-256 for file integrity.

A portable `.lrsb` bundle begins with `LRSB\0`, big-endian u16 version 1 and
one definite-length packed CBOR map. The **64 MiB** frame includes one native
project, up to 32 Wasm modules and up to 64 optional circuit sources. Each
native file is limited to 8 MiB. The wire limit per Wasm member is 16 MiB
and the host admits modules up to 4 MiB. Export sorts modules by ID and
version and sources by ID. Store SHA-256 for each dependency and require
included circuit sources to match the project's saved hashes.

Inspection and import validate the [frame](../formats.md#portable-bundles),
filenames, hashes, native documents and complete Wasm dependencies before
publication. The host checks ABI 5 and saved tools against the exact bytes.
Stage dependencies beside the project in `local` mode or in the user store
in `global` mode. Reuse identical dependencies, reject conflicts by default,
publish the rebased project last and roll back ordinary I/O failures.

### Workflows

- The [desktop](../desktop.md#libraries) exposes visibility in the Inspector
  and read-only snapshots in the explorer. **Project → Manage Libraries…**
  handles discovery, installation, relinking and update review. The **File**
  menu exports the live project and imports a bundle into a chosen folder.
- [`slew-cli library` and `slew-cli bundle`](../cli.md#install-libraries-and-transfer-projects)
  manage stores and transfers. CLI access to user search paths requires
  `--library-config FILE` at startup. Protocol 2 exposes eight library and
  bundle tools plus the `set_circuit_visibility` patch operation.
- The [Python SDK](../python-sdk.md#reuse-a-circuit-library) exposes the
  same operations on clients, projects and builders. `slew-cli python api-index`
  lists their typed entry points.

## Consequences

Snapshots keep working when a source goes offline. This costs document space
and requires explicit review of upstream changes. A bundle can omit the
original circuit sources while retaining every embedded circuit and required
module. Global imports depend on the chosen store being searchable on reopen.

## Verification

Native codec tests compare v1 examples byte for byte and round-trip v2 after
local ID remapping. They reject malformed provenance, mismatched versions
and lossy XML export. Editor and workbench tests cover hidden helpers,
parent contacts, stale reviews and undo. Protocol 2 and SDK tests reopen
local and global transfers and simulate with the original files removed.
Bundle tests cover deterministic output, invalid paths, corrupt hashes,
incompatible modules, conflicts and rollback.
