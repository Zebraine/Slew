# Wasm Plugins

[Docs index](README.md) · [Project README](../README.md) · [Desktop](desktop.md) · [CLI](cli.md)

Slew extends its component catalogue with standalone WebAssembly modules built against `slew-plugin-api` **Wasm32 ABI 5**. Graphics, ports, properties, actions and behavior are defined by the plugin and handled generically by the host.

- The desktop, CLI and checkers use **Wasmtime** exclusively. Build modules with `slew-plugin-sdk`, whose `export_plugin!` macro exports `slew_abi5`, `slew_buffer`, `slew_call` and the selected `slew_` extensions. Verify modules with `slew-plugin-check MODULE.wasm`.
- The host validates every module before compilation and forbids WASI and host imports. It never executes Java or inspects JAR files.

## Official plugins

The seven official modules use version `1.0.0` and the manifest IDs `org.slew.course`, `org.slew.ttl`, `org.slew.ttl-combinational`, `org.slew.ttl-sequential`, `org.slew.input`, `org.slew.display` and `org.slew.lumen-io`.

[Zebraine/slew-plugins](https://github.com/Zebraine/slew-plugins) maintains the guest sources, builds and module-specific checkers. Slew release packages include all seven verified modules. To use the examples in a source checkout, sync the plugins from the repository root.

```sh
cargo run -p slew-cli -- library sync --lockfile plugins.lock.json
```

The [sync command](cli.md#sync-an-official-release) downloads the pinned release assets into `plugins/<name>/<name>.wasm` and reuses matching files. Git ignores this directory. Add `--verify-only` to check every module offline without downloading or changing files.

## Implementing Stable simulation

`Describe` returns a manifest with exactly `abi` (5), `id`, `version`, `name` and `tools`.

Every tool configuration must return a valid `StableContract`. Declare each output port once with every input that can affect it. List dependencies for graphics and next state separately. Set `state_inputs` to `None` for a stateless tool. Missing or invalid contracts prevent binding.

Use `Evaluate` only for reset and explicit actions. During simulation, `StableOutputs` computes drives and graphics from the current inputs and explicit state. Once signals settle, `StableTransition` computes the next state. The host commits the sampled states together. Keep both operations deterministic and store all runtime state in the supplied state bytes.

## Loading and dependency resolution

Circuit libraries use the same [binary `.lrs` format](formats.md#native-projects) as projects. Wasm modules stay external to these documents. A [portable `.lrsb` bundle](formats.md#portable-bundles) includes the required modules.

In [**Project → Manage Libraries…**](desktop.md#libraries), **Add to Project** stages a module registration or embeds a circuit library’s public circuits and required helpers on **Confirm**. **Remove from Project…** stages removal. Slew checks remaining instances across local circuits, snapshots and hidden helpers when you confirm.

To switch a local module to a repository copy, expand the source in **Repositories** and choose **Stage for Project**. For a file already on disk, find it under **Browse libraries → Wasm plugins** by location and choose **Add to Project**. You can also choose **Project Libraries → Relink…**, including on a synced row. The same ID and version replace the binding even if you staged removal first. Every existing instance must match the replacement’s tool definition. Confirmed project edits share one **Undo**.

[**Delete from Store…**](desktop.md#delete-a-file-from-the-user-store) queues a permanent deletion. If a store module conflicts with the new download, queue deletion of that exact file in the same draft. Slew checks the final dependencies and asks you to review all permanent changes together. Project Undo leaves the store unchanged. Other projects may still use those files.

Slew searches three tiers in order for circuit sources and modules.

1. **Project** — resolve the saved relative hint against the project directory. When adding a circuit library, resolve its plugin hints relative to that library first.
2. **Global** — search `$CONFIG/slew/libraries/` beside desktop preferences, followed by the directories in **Settings → Libraries** in their listed order.
3. **Bundled** — search `plugins/` and then `libraries/` beside the executable.

Slew then tries the saved absolute fallback. For Wasm, **Settings → Advanced → Plugin fallback directory** enables one final lookup by filename. A module must match the saved plugin ID, version and tool definitions. An unresolved tool retains static graphics and drives `E`. Use **Relink…** in the manager to repair its dependency. An offline circuit source leaves embedded snapshots usable.

The CLI reads user search paths only with `--library-config FILE` before the command. Its user store is `libraries/` beside that file. Use `slew-cli library paths` to check the effective directories and `slew-cli library list --kind plugin` to see discovered modules. [Install or remove files](cli.md#install-libraries-and-transfer-projects) with `library install` or `library remove`. For a single write you can specify `--store DIR`. To transfer a project with its modules, export a [portable bundle](formats.md#portable-bundles).

## Repository verification

New profiles list `Zebraine/slew-plugins` under **Settings → Libraries → Plugin repositories**. **Remove** also removes it from the manager. **Reset** replaces the saved list with that single source. Upgrading v1–v22 preferences keeps the list empty.

Opening [**Manage Libraries… → Repositories**](desktop.md#plugin-repositories) makes no network requests. Expand a source to fetch its schema 1 manifest of at most 1 MiB. Each card lists its plugins and caches the manifest for this session. Search, tab changes and reopening a collapsed card use the cache. **Refresh** requests a new manifest.

For a one-time source, enter `owner/repo` for the latest GitHub release, `owner/repo@tag` for a tagged release, or a direct HTTPS manifest URL. Choose **Fetch** or press **Enter** to request the manifest. Only Wasm entries are supported. Plugins requiring an ABI other than 5 or a newer Slew release remain visible with installation disabled. Project loading, local library discovery, dependency resolution and simulation remain offline.

Choose sources you trust. The manifest supplies the expected hash, so a compromised publisher could change both a module and its hash. **Installed** requires the same ID, version and SHA-256 in the user store. A copy beside the project or in another search directory does not earn this badge.

**Download & Install** queues a store installation. **Stage for Project** also queues a project binding and reuses an exact installed copy when available. On **Confirm**, Slew checks each download’s size (up to 4 MiB) and SHA-256, rejects Wasm imports, then validates ABI 5 and the exact `Describe` ID and version in Wasmtime. The manager limits staged installation bytes to 64 MiB per batch. No modules are published if any check fails. A store installation alone refreshes local availability and leaves project history unchanged.

## Resource limits and faults

- Each plugin instance is capped at **16 MiB** of linear memory and **10,000,000** Wasmtime fuel units per request.
- A trap, invalid response or exhausted fuel pauses simulation and reports an error. The host discards the pending transition and the affected instance drives `E`. Choose **Reset Simulation** to recreate the instance.

## Lumen I/O peripherals

Load `plugins/lumen-io/lumen-io.wasm` from the [official plugins](#official-plugins) for the five peripherals used by [LumenOS 1.0](../examples/README.md#boards). All devices sample on rising clock edges and use active-high reset:

- **ANSI TTY**: 80×25 character display in 16 colors.
- **Ext Keyboard**: focus with Poke to send ASCII text, navigation keys and Ctrl+letter codes into its 255-byte FIFO (`Shift+Escape` releases focus). The `keys_hex` action accepts raw hex bytes such as `6c756d656e0a`.
- **Pixel Array**: 160×120 RGB332 framebuffer at 1× or 2× scale. Up to 128 nonzero off-screen words survive pin reset; writing zero frees an occupied off-screen slot.
- **RTC Clock**: follows host UTC while desktop simulation is enabled and visible (uptime advances 1 ms per 1,000 simulated clock cycles). The CLI uses the configured epoch (default `2026-01-01 00:00:00 UTC`).
- **Ext Buzzer**: displays queued tone state and plays audio in real time on the desktop through the default output device when available; pausing or resetting stops playback. The CLI stays silent.

## Wasmtime module cache

- Both desktop and CLI reuse up to **16** compiled modules in RAM within a **64 MiB** budget. Every open still checks the selected file and saved tool definitions, and every component instance keeps isolated runtime state.
- **Linux desktop**: after validating ownership and permissions, compiled machine code is cached in `wasmtime-cache-v1/` beside the preferences file on a trusted local filesystem. Storage or checksum failures fall back to source compilation with a warning on stderr. Close the desktop before deleting the cache directory.
- **Linux CLI**: defaults to RAM only. Pass `--wasm-cache DIR` before the subcommand (using a private absolute path without `..`, independent of `--root`) to reuse compiled modules across processes. Desktop and CLI maintain separate cache keys.
- **Windows and macOS**: compile from source on a memory cache miss.
