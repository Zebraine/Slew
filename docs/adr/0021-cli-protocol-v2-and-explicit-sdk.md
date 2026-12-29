# 0021 — CLI Protocol 2 and explicit Python SDK contracts

## Status

Accepted, implemented. W0 through W11 form a single cutover. See the [Protocol 1 to Protocol 2 migration table](../cli.md#migrate-from-protocol-1-to-protocol-2) for caller changes.

## Context

The headless service in [ADR 0007](0007-headless-agent-v070-platform.md) reported a version only on replies. A client could submit a write before discovering incompatible defaults. Authoring in [ADR 0008](0008-agent-native-authoring.md) also exposed multiple spellings of a direction and used one hash argument for different resources. A file hash alone cannot detect intervening unsaved edits. The managed SDK from [ADR 0011](0011-low-zoom-rendering-script-sdk-and-routed-authoring.md) and the current CLI from [ADR 0012](0012-logisim-cli-reorganization-and-python-sdk.md) need a shared, testable boundary.

## Decision

Cut over directly to Protocol 2. Every external service request carries `{"protocol":2,"tool":"…","arguments":{…}}`. Reject missing or mismatched versions before dispatch. Version every JSON reply, including errors and the reply to the separate, exact loopback authentication handshake. Clients validate the reply before accessing its payload and never retry a write on mismatch. Version external simulation suites at shell ingress. Rust callers can still construct typed requests directly.

Require named objects and unique keys, including nested selectors. Omit optional fields to choose defaults. Reject explicit null except for values with defined meaning such as an unconnected Splitter bit. Use `component_catalog` and lowercase directions throughout the service and SDK. Preserve user strings, guest properties and deterministic identity inputs independently of projections.

Use one `guard` for planning, patching, saving and conversion. Its optional fields are conjunctive. `revision` checks session-local changes including retired allocations. `source_sha256` checks the cached baseline. Only first publication or conversion may specify `destination_sha256` to replace known bytes. Keep locked publication, backups, root checks and original conversion bindings. Identify previews by session and base revision and distinguish projected state from live state.

| Wave | Delivery |
| --- | --- |
| W0 | Protocol envelope, schemas, directions, guards and caller migration |
| W1 | Transaction identity, attribution and typed operations |
| W2 | Constraint-driven placement |
| W3 | Strict routing, checked geometry and failure evidence |
| W4 | Structural symbols and binding materialization |
| W5 | Atomic extraction and multi-group proposals |
| W6 | Static electrical evidence across sheets |
| W7 | Comparable metrics and measured label geometry |
| W8 | Runtime outcomes, scope and deadlines |
| W9 | Bounded history and explanation evidence |
| W10 | Explicit comparison and evaluation contracts |
| W11 | Final migration, integration and release verification |

W5 supersedes the delayed parent reconnection in [ADR 0008](0008-agent-native-authoring.md). Extraction installs its inline appearance and verifies both routes in one operation. Every later appearance edit preserves wire coordinates. Plan all groups together against the normalized source, reserving placements on a shared parent in request order. Inference is available during planning. Patches require explicit membership, which can come from a resolved plan.

W6 keeps static checking definition-local by default and makes rooted hierarchy traversal explicit. Use the [electrical evidence contract](../cli.md#inspect-electrical-evidence) to distinguish per-definition findings from instance-qualified feedback paths. Traverse validated directional Pin bridges with bounded bit dependencies. Separate intentional analysis boundaries from coverage gaps. Report driver release as `never`, `possible` or `unknown`, keeping ABI 5 plugins opaque. Preserve physical pull evidence when width errors preclude bit checks.

W7 makes [metrics](../cli.md#inspect-layout) comparable by reporting the query and ranking all physical nets by wire length, span and ID. Continue a bounded page on one unchanged definition. Plans and patches inspect normalized candidates with the same defaults. Label analysis is optional. Keep geometric estimates in core and use the editor's document text operations and headless renderer for measured ink. Record resolved host fonts and round outward in world units. Component geometry defaults to estimates. Runtime values stay outside both modes.

W8 gives live state, controls and checkpoints one [runtime fault and execution report](../cli.md#scope-observations-and-read-stable-progress). Preserve assertion and deadline failures separately in test results. Bind observation cursors to one live runtime generation and resolved scope. Only a state read can continue a page. When requested, full state defaults to the selected instance. An `until` predicate requires an explicit tick budget. A match is [required by default](../cli.md#run-to-a-deadline). Runtime faults take priority over expiration.

W9 requires an unambiguous default port and explicit selection among multiple failing deadline leaves. Keep [committed history](../cli.md#capture-recent-committed-history) opt-in, bounded, charged to the runtime and restorable with checkpoints. Correlate recent observations by instance and terminal with a read-only explanation graph. Distinguish document lookup, mutable storage and opaque plugins. Preserve primary failures and avoid attributing unique causes from structural dependencies or timing.

W10 supersedes the automatic sweep selection and default four-state corners in [ADR 0007](0007-headless-agent-v070-platform.md). Require unique nonblank labels by default. Order and explicit maps are deliberate choices. [Plan the full cost](../cli.md#filter-rows-and-compare-interfaces) of binary, sampled or supplied vectors with one evaluation cap, a separate table row cap and the existing work and memory checks. Validate all inputs before evaluation. Keep preflight results distinct from execution evidence. Only completed binary sweeps with no differences establish exhaustive binary coverage. Generated X/E corners are opt-in. Both tools operate on document definitions independently of live simulation and history.

Script authors continue to choose routing and layout policies. Native `.lrs` v1, component schema numbering, Wasmtime ABI 5, Stable simulation, host preferences and configuration patch hashes remain independent. Keep the headless crate boundaries and safe Rust requirements.

## Consequences

Older clients must pin the previous binary and matching SDK until migrated. Roll back both together. There is no Protocol 1 adapter or automatic negotiation. A preview does not establish a lock on dependencies. A resolved cut checks its session and revision, typed prefix and choices, ROM inputs and plugin dependencies again at replay. This optimistic check cannot prevent a concurrent file change.

## Verification

Exercise sequential and parallel service framing, ordered recovery, authentication, suite versioning and Python reply validation. Check nested errors before dispatch, every direction projection, seeded native bytes, forks, previews, guard conflicts and publication races.

Compare the SDK and stub declarations, including overloads, against one another and the exported bytes against their sources. Check service and operation names against the Rust decoders, submit each operation to the planning service and visit every shell command and alias. Run type and lint checks, the isolated CLI suite and workspace tests. Verify native bytes from the example scripts and replay the packaged CLI against the bundled projects.
