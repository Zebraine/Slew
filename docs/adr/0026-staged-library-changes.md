# 0026 — Validate a library draft on confirmation

## Status

Accepted, implemented. Extends [ADR 0022](0022-unified-libraries-and-portable-bundles.md) and [ADR 0025](0025-external-plugin-repositories-and-split.md) for the desktop manager.

## Context

Checking removal before a replacement can be selected prevents a project with live instances from changing sources. A conflicting installed module also prevents downloading its replacement. Users need to express both changes while retaining the ability to cancel.

## Decision

The manager owns a session draft keyed by circuit library ID, Wasm ID and version, or exact store path. Discovery, manifest fetch and update previews are read-only. Confirm starts cancellable verification of every requested download, then prepares a cloned project and checks store conflicts and final dependencies. Bound modules must satisfy every instance, including hidden helpers. Switching circuit sources reuses upstream circuit and Pin identities. Only reviewed updates can change an interface.

A permanent change requires a separate review of the affected paths. Keep verified download bytes in memory during review. Recheck the selected files, digests and dependencies under the store writer lease after approval. A private directory holds originals until the foreground accepts the matching revision. A failed write or a dropped worker reply rolls back published files. Restore without overwriting an unexpected new arrival.

The foreground accepts the validated document in one editor transaction, finalizes store publication, refreshes the registry and simulation, and reloads the current tab. Project Undo covers only the document. The draft never enters the document, preferences or undo history.

## Consequences

A failed check leaves the draft editable. A batch can retain up to 64 MiB of installation data, in addition to the candidate project. No store lease is held while awaiting user input. The lease coordinates cooperating writers. Several filesystem operations cannot guarantee crash recovery or isolation from unrelated processes. If an unexpected file prevents rollback, preserve the original in the private directory for recovery. Existing CLI installation and file formats remain independent of this workflow.

## Verification

Editor tests check circuit identity, wire preservation and one Undo. Store tests exercise conflicting names, file identity, rollback and cancellation. Application tests cover a failed second download, same- and different-digest switches, grouped usage diagnostics, stale replies and active store replacement. Rune tests exercise the manager in English and Simplified Chinese, including the footer, keyboard guards and a loopback repository.
