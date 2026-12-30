# 0025 — Distribute plugins from external repositories

## Status

Accepted, implemented. Extends [ADR 0014](0014-single-stable-engine-and-abi5.md) and
[ADR 0022](0022-unified-libraries-and-portable-bundles.md). The first
[official lock](../../plugins.lock.json) pins all seven modules to
[v1.0.0](https://github.com/Zebraine/slew-plugins/releases/tag/v1.0.0).

## Context

Seven official modules share a release cycle with the host. Committed Wasm
and tests that read it prevent independent plugin releases. Projects already
refer to local modules by path and verify their definitions. Users need an
explicit way to acquire modules while retaining offline operation, reproducible
packages and control of the files in their library store.

## Decision

### Ownership and rollout

Slew owns the Wasmtime host (`slew-plugin`), wire contract (`slew-plugin-api`),
guest SDK (`slew-plugin-sdk`) and root `plugins.lock.json`. Release the contract
and SDK with the host. Guest repositories pin both to the same Slew Git tag
or exact published crate version. Keep ABI 5 and the existing resource limits.

`Zebraine/slew-plugins` owns the official guest implementations, including the
course component library. Like third-party repositories, it builds deterministic
Wasm with a locked toolchain and dependencies, runs `host-check` against the
pinned host, and publishes the verified modules and `slew-plugins.json` as
release assets. Slew retained guest sources and binaries through P3 and removed
them in P4 after verifying the external release. The seven installed paths
and saved definitions are unchanged.

### Repository references

Only explicit repository operations may fetch data. Expand `owner/repo` to
`https://github.com/owner/repo/releases/latest/download/slew-plugins.json`.
Expand `owner/repo@tag` to
`https://github.com/owner/repo/releases/download/tag/slew-plugins.json`.
Use single ASCII segments of 1–100 bytes for owner and repo and 1–128 for
tag, drawn from letters, digits, dot, underscore and hyphen. Reject dot
segments. A direct absolute HTTPS URL identifies the manifest itself.

Limit references and resolved URLs to 2,048 UTF-8 bytes. Require a host and
reject credentials, fragments, backslashes and control characters. Resolve
relative asset paths against the final manifest directory using URL semantics.
Reject network-path references, absolute paths, traversal, encoded separators
and dot segments. Absolute asset URLs may use another HTTPS host. Apply the
same scheme and authority checks at each redirect, limit redirects to five
and set finite connection and transfer deadlines. Allow HTTP only on literal
`127.0.0.1` with an explicit local/test option. Under that option allow
`file://` only for explicit local manifests with absolute local paths and
assets confined to the canonical manifest directory. Remote manifests and
redirects cannot opt into local access.

### Repository manifest

Use one UTF-8 JSON object of at most 1 MiB (1,048,576 bytes). This illustrative
entry shows all fields. The digest and sizes in both examples are illustrative.

```json
{
  "schema": 1,
  "entries": [
    {
      "kind": "wasm",
      "id": "org.slew.input",
      "version": "1.0.0",
      "name": "Interactive Input",
      "abi": 5,
      "filename": "input.wasm",
      "url": "input.wasm",
      "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
      "size": 123456,
      "min_slew_version": "0.8.0",
      "locales": { "zh-CN": "交互输入" }
    }
  ]
}
```

- Require integer schema 1 and 1–256 entries. Reject duplicate fields,
  unknown fields, repeated identities within a kind and case-insensitive
  filename collisions. Only `min_slew_version` and `locales` may be omitted.
  Reject nulls. The kind discriminator reserves `circuit` for future circuit
  libraries. P1 rejects unsupported kinds before any asset fetch or write.
- Require integer ABI 5 for `wasm`. Use 1–128 ASCII bytes from
  `[A-Za-z0-9._-]` for each ID and version, as in the ABI. A minimum Slew
  version is a release triple of decimal u32 components separated by dots
  (at most 32 bytes). Compare numerically and refuse incompatible installs.
- Names are nonblank, control-free display strings up to 1,024 UTF-8 bytes.
  Map up to 16 distinct locale tags (1–32 ASCII letters, digits or hyphens)
  to names under the same rules. Use the base name on a miss. These labels
  have no effect on identity or the plugin's own presentation dictionary.
- Require a portable basename matching `[A-Za-z0-9][A-Za-z0-9._-]*\.wasm`
  of at most 128 bytes. Reject reserved device names. Never derive a store
  path from URL components, HTTP headers or display text.
- Require exactly 64 lowercase hexadecimal digits for SHA-256 and integer
  byte size 1–4,194,304 (4 MiB). Apply the limits while reading, including
  after content decoding, regardless of declared content length.

### Verification and publication

1. Validate the manifest and compatibility before downloading the selected
   module. Bound the stream and require exact size.
2. Compare SHA-256 over the original module bytes with the selected digest.
3. Validate the Wasm with `wasmparser` and reject every import, including WASI.
4. Load those same bytes with the bounded Wasmtime host. Require ABI 5,
   a valid `Describe` manifest and exact case-sensitive ID and version equality.

Only then acquire `StoreWriter` for `$CONFIG/slew/libraries/`, recheck conflicts
under the lock, stage a temporary file in the store and publish atomically
without clobbering. Reuse an identical file. Refuse conflicting filenames or
identities and clean up on failure. Preserve existing project relinking,
saved-tool validation and undo rules. Installation never edits a project.

### Official release lock

Commit a reviewed, immutable selection in Slew. Use the following complete
schema with one entry per official module in ascending ASCII name order.

```json
{
  "schema": 1,
  "repository": "Zebraine/slew-plugins",
  "tag": "v1.0.0",
  "entries": [
    {
      "name": "input",
      "id": "org.slew.input",
      "version": "1.0.0",
      "abi": 5,
      "target_path": "plugins/input/input.wasm",
      "url": "https://github.com/Zebraine/slew-plugins/releases/download/v1.0.0/input.wasm",
      "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
      "size": 123456
    }
  ]
}
```

All fields are required. Apply the manifest bounds, duplicate checks and
identity rules. Require the official owner/repo, a concrete release tag,
unique module names (`course`, `display`, `input`, `lumen-io`, `ttl`,
`ttl-combinational`, `ttl-sequential`), exactly `plugins/<name>/<name>.wasm`
and an absolute HTTPS asset URL pinned to that release. Reject omissions,
extras and mutable latest URLs. A lock update is a separate reviewed change.

Developer and CI sync reads only the lock, reuses verified bytes and fetches
missing assets explicitly. Offline verification fails on missing or changed
bytes. Run the four checks against each lock entry. CI syncs before real
example checks, benchmarks and packaging. Preserve `examples/` relative
hints. Have `package.py` stage only verified entries at their locked paths,
and `test_package.py` check the exact extracted set, sizes, digests, catalog
identities and example simulations using the packaged CLI.

### Offline and test boundaries

Opening, resolving, rendering and simulating projects never access the network.
Keep transport outside `slew-core`, `slew-editor` and `slew-render`, including
their dependency trees. Keep `#![forbid(unsafe_code)]` in the host. Preferences
v23 add an ordered host-only `libraries.repositories` list of at most 16 distinct
references. Older settings default to an empty list. Preserve local preferences
on portable import and exclude repository settings from portable exports,
documents, bundles and undo history. CLI use of host settings remains explicit.

Generic unit and integration tests generate synthetic ABI 5 Wasm from inline
WAT, with no build-time or runtime dependency on official binaries. Exercise
actual guest calls and explicit state through the normal host. Real-project
tests such as `lumen_soc.lrs`, `pipeline-interrupt.lrs` and `game.lrs` use
verified official assets. Keep these checks separate from offline fixture tests.

## Consequences

Plugins can ship independently. A hash authenticates bytes relative to a
trusted manifest or reviewed lock. A compromised repository can still describe
malicious bytes. Keep host limits, zero imports and explicit user selection.
Revert a bad official update by restoring the previous lock and verified
artifacts. Disabling repository operations leaves installed modules usable.

## Verification

Build an external guest from the pinned API and SDK. Run generic tests without
official binaries. Cover reference parsing, size boundaries, redirects,
traversal, unsupported kinds, incompatible versions, hash and identity
mismatches, imports, concurrent conflicts and interrupted publication with
local fixtures. Check preferences migration and offline project open with no
transport. Sync twice, verify offline, compare package digests and replay the
real projects with the extracted CLI.
