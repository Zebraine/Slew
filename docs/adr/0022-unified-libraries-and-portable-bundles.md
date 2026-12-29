# 0022 — Unified libraries and portable bundles

## Status

Accepted, in progress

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
| `UpdateAvailable` | A new compatible source revision is available for explicit review. |
| `SourceOffline` | The source is unavailable. Continue using embedded definitions and disable pulls. |
| `Missing` / `Mismatch` | A required dependency is absent or incompatible. Report the cause and offer relinking. Unresolved tools retain static graphics and drive `E`. |

Resolve hints in order, first relative to the project, then in the user global
store (`$CONFIG/slew/libraries/` followed by configured directories in order),
then in the bundled library directory. Try the legacy absolute fallback last.
Check identity and compatibility before use. Never borrow modules from another
open document. Preferences v22 records up to 16 distinct search paths in
`libraries.directories`. Earlier versions start with no additional directories.
These host paths stay out of projects and portable settings exports.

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
provenance for independent editing. **Open Source** opens a separate document.

### Persistence and transfer

Keep the packed CBOR field numbers and bytes of `.lrs` v1 whenever the source
list is empty and every circuit is public and local. Otherwise write `LRS\0`,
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
definite-length CBOR containing a manifest, project and dependency files.
Preflight counts, byte budgets, safe relative paths, duplicates, SHA-256 of
each file, and the full dependency closure before writing. Validate Wasm
identity, ABI 5 and saved tool definitions through the standard host. In
`local` mode install dependencies beside the project. In `global` mode use the
user library store. Stage the import, rebase references and require explicit
resolution of conflicts before publishing any changes.

## Consequences

Embedded snapshots work offline and preserve reproducible circuit behavior at
the cost of larger documents and explicit update review. Bundles carry external
dependencies for transfer. Older readers reject v2. To return to v1, detach
snapshots, remove source records and make all circuits public. Disabling
resolution or bundle import leaves stored snapshots usable.

## Verification

Compare every v1 example byte for byte. Round-trip v2 after local ID remapping,
reject malformed provenance, cross-library helper references, version mismatches
and lossy XML export. Exercise preference migration and CLI transactions.
Verify resolution precedence, offline behavior, transitive dependencies,
contact previews and undo on pull. Test both bundle install modes and ensure
corrupt, unsafe or incompatible bundles leave destinations unchanged.
