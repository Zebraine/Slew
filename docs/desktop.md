# Desktop Workbench

[Docs index](README.md) · [Project README](../README.md) · [Plugins](plugins.md) · [Project formats](formats.md)

The [Rune](https://github.com/anomalyco/rune) desktop workbench (`slew`) renders circuits on the GPU. It shares the editor, Stable simulator, file codecs and Wasmtime plugin host with the [headless CLI](cli.md).

## First circuit

1. Choose **File → New**. Place a **Button** and an **LED** from the left catalogue on the canvas. Select either component to inspect its properties.
2. Choose **Wire** (`W`) and drag from the button output to the LED input. You can also start a branch from the middle of a wire.
3. Choose **Poke** (`P`) and press and hold the button. The LED lights up until you release it.
4. Save with `Ctrl+S` (choose a name ending in `.lrs`). The title bar indicates unsaved changes.

To try a clock, open [`examples/cli/counter.lrs`](../examples/cli/counter.lrs) via **File → Open…** and run **Simulate → Tick once** (`Ctrl+T`) six times. The `Count` probe reads **3**.

## Controls and shortcuts

- **Tools**: `V` Select, `W` Wire, `P` Poke, `T` Text, `U` Tunnel, `R` Rotate.
- **History & search**: `Ctrl+Z` Undo, `Ctrl+Shift+Z` Redo, `Ctrl+F` searches the focused catalogue or settings panel.
- Press `Ctrl+T` to **Tick once** or `Ctrl+K` to toggle **Automatic ticks**. The toolbar shows the target rate (4 Hz by default) and the measured rate.
- Choose **Simulate → Tick frequency → Unlimited** to run as fast as the circuit can settle. Entering `0` under **Custom…** or in **Settings → Simulation** selects the same rate. For a fixed target, enter a whole number from 1 to 32,768 Hz. Changing the target leaves **Automatic ticks** on or off as before.
- On macOS, substitute `Cmd` for `Ctrl` in these shortcuts.
- Open **File → Settings** to configure language (English or Simplified Chinese), tick frequency, theme, interface density, editor defaults, shortcuts, autosave and crash recovery.

## Dialogs and Settings

Each dialog has a title and a **×** (Close) button above a single horizontal rule. Scroll inside the pane you are using. When a dialog has final actions, they stay at the bottom right while the content scrolls. Use **Tab** and **Shift+Tab** to move focus. For destructive confirmations, click the action or focus it and press **Space**. Pressing **Enter** alone cannot confirm replacement or deletion.

Choose **File → Settings**. The category list and settings cards scroll independently. Press **Ctrl+F** to search across categories, then **Tab** to reach the results. **Esc** clears the search. Changes take effect as you make them. Close with **×**. Under **Advanced → Configuration**, you can copy the preferences path, import or export portable settings, or review a reset to defaults. Import preserves local paths, including library search directories.

## Libraries

The left explorer separates circuits and components across its two tabs: **Project** lists **Project Circuits** and imported circuit **Libraries** (hiding transitive helpers), while **Components** lists **Built-in** tools and loaded Wasm **Plugins**. Use `Ctrl+F` to search across all groups. To publish a circuit, open its layout, choose **Select** and clear the selection. In the Inspector, toggle **Public** (available to other projects) or **Private** (usable within this project). Save the project as `.lrs`.

Release packages include the official plugins. Before opening plugin examples from a source checkout, run `cargo run -p slew-cli -- library sync --lockfile plugins.lock.json` at the repository root. The [sync command](cli.md#sync-an-official-release) places verified modules in `plugins/` so the examples can resolve their saved paths.

### Browse & Install

1. Choose **Project → Manage Libraries…** or the **+** beside **Libraries** (on **Project**) or **Plugins** (on **Components**). Select **Browse libraries**. Badges identify project neighbors, the user store, configured directories and bundled libraries.
2. Choose **Install Library File…** to copy a validated `.lrs` or `.wasm` file into your user store. Slew reuses an identical file and reports a conflict if the contents differ. Install any required Wasm files separately.
3. Choose **Add to Project** on a listed library. The manager stays open and reports each result so you can add several libraries before closing with **×**. A Wasm module registers its tools under **Components → Plugins**. A circuit library adds read-only snapshots of all public exports, including the helpers they need, under **Project → Libraries**. Transitive helpers stay hidden from the explorer and public exports.

Use **Ctrl+F** (**Cmd+F** on macOS) to search **Project Libraries** and **Browse libraries**. Each word must occur somewhere in the library’s name, identity, status, origin, path, public circuits or tools. The search stays in place across updates and file selection. Press **Esc** to clear it.

Drag a snapshot onto a local circuit to place an instance. Double-click its entry to inspect it. Its read-only banner offers **Detach to Local** to edit an independent copy, or **Open Source** to open the resolved library after handling any unsaved changes. To make all snapshots from one library editable together, choose **Detach** on its **Project Libraries** row.

Choose **Remove from Project…** on a **Project Libraries** row to review the impact. Removing an unused circuit library removes its embedded exports and helpers. Removing an unused Wasm plugin clears only the selected version’s registration. Both changes support **Undo** and leave files on disk untouched. **Esc** or **×** returns to the filtered list.

When circuits still use a library, the review lists the parent circuits and instance IDs. Choose **Back** to edit those instances or **Detach to Local** to keep the complete circuit library as editable local definitions with the same connections. Detaching preserves Wasm instances. Remove all instances of a plugin before removing its registration. If a plugin is missing or incompatible, use **Relink…** to locate a matching module.

### Plugin repositories

Under **Settings → Libraries → Plugin repositories**, use **Add official repository** for `Zebraine/slew-plugins` or enter a reference and choose **Add repository**. Use `owner/repo` for the latest GitHub release, `owner/repo@tag` for a specific release, or an HTTPS URL for the manifest itself. You can save up to 16 distinct sources in order. **Copy** copies the reference. **Remove** forgets it and leaves installed files in place.

1. Open **Project → Manage Libraries… → Repositories**. Choose a saved source or the official shortcut, or type a one-time reference. Only **Fetch** or **Enter** in the reference field requests the manifest.
2. Press **Ctrl+F** to filter the results by localized or original name, plugin ID, version or filename. This search runs locally. **Incompatible** explains the required ABI or minimum Slew version.
3. For a trusted source, choose **Download & Install** on an **Available** or **Update available** row. **Cancel** stops a pending request. Slew verifies the module before saving it in `$CONFIG/slew/libraries/`. A matching digest shows **Installed**. A different version or digest for the same ID shows **Update available**. Conflicting files are never overwritten.
4. The manager stays open. Already registered dependencies can become available immediately. To register a new module, switch to **Browse libraries** and choose **Add to Project**. Installation alone leaves the document and undo history unchanged.

Opening a project or the manager, switching tabs, checking local sources, searching, resolving dependencies and running a simulation all work offline. See [repository verification](plugins.md#repository-verification) for compatibility and trust checks.

### Delete a file from the user store

On **Browse libraries**, choose **Delete from Store…** to review the exact file, then **Delete File** to delete it permanently. Project Undo cannot restore a deleted file. Other projects or sessions may still depend on it. **Cancel**, **Esc** and **×** return to the filtered list. If the file changes during review, check the refreshed entry and confirm again.

Only verified, direct `.lrs` and `.wasm` files in `$CONFIG/slew/libraries/` qualify, including manually copied files. Project neighbors, configured and bundled libraries, nested files, links and protected locations are excluded. Deletion is unavailable on platforms where Slew cannot verify file identity and link count, including Windows.

Slew blocks deletion of Wasm dependencies used by the current project, including registrations without instances and tools in hidden helpers. A circuit source can be deleted after review. Embedded snapshots remain usable. Another matching source may resolve instead, or the source may go offline until you relink it. Updates, **Open Source** and bundle export with locked sources require a usable source.

### Review changes

In **Project → Manage Libraries…**, choose **Check Updates** at the top right of **Project Libraries**. The badges indicate what you can do next.

| Badge | Action |
| --- | --- |
| **Synced** | The circuit source matches the saved digest or the module satisfies the saved requirements. |
| **Update available** | Choose **Preview & Update** to review the changed circuit source. |
| **Source offline** | Continue using embedded circuits. Choose **Relink…** to locate the source for updates. |
| **Missing** or **Mismatch** | Read the diagnostic and choose **Relink…**. Unresolved Wasm tools keep static graphics and output `E`. |

The preview lists added, removed and changed pins, then shows affected parent instances and contact positions. Check for disconnections and width mismatches. **Apply Update** keeps existing wires in place and makes one undoable edit. If the source changes during review, check again before applying it.

## Portable bundles

- **File → Export Portable Bundle…** saves a copy of the current project, including unsaved edits and required Wasm modules. Choose a new `.lrsb` path. Leave **Include source circuit libraries** off unless you also need the original library files. Included sources must match the saved hashes and use [portable paths](formats.md#portable-bundles). Choose **Export**.
- **File → Import Portable Bundle…** checks the bundle and shows the main circuit, circuit count and dependencies. Choose a destination folder. Under **Install dependencies**, select **Local (beside project)** (default) for a self-contained folder or **Global Library Store** to share dependencies. Choose **Import**, review the file report, then choose **Open Project**. Existing projects and conflicting dependencies are protected.

## Combinational analysis

Choose **Project → Combinational Circuit Generator** to start with **Inputs & outputs** or resume this document’s draft. **Project → Analyze Circuit…** starts from the active definition. The same command in a circuit’s context menu targets that definition, even when a parent is open. The appearance editor’s **Generate** command edits the package separately.

The header shows the source, representation, variable counts and current job. On a narrow window use the section chooser. Changing sections leaves the representation unchanged. **Stop** cancels the current computation. **×** closes the workspace and keeps the draft for this open document. Opening another project clears it. Reanalysis and **New draft** ask before discarding edits.

### Circuit analysis

Use the arrows beside **Source circuit** to select a definition. **Analyze** checks the whole hierarchy using an isolated simulator. Each input and output Pin must be one bit. Analysis rejects feedback, unsupported components and signals that fail to settle. An unknown (`X`) or erroneous (`E`) output fails analysis. Only a deliberate synthesis don’t-care uses `x`.

An empty definition opens with no variables. A circuit previously generated in this document can reuse its remembered expressions while its definition still matches. On failure, read the diagnostic, then choose **Retry**, **New draft** or **Return to draft**. Failed and stopped analyses keep the previous draft.

### Editing logic

- **Inputs & outputs** supports 32 outputs, 32 expression inputs or 12 table inputs. Give each variable a unique name across both lists. Start with a letter, followed by letters, digits or underscores, up to 32 Unicode characters. Select a row to move, remove or rename it. **F2** starts renaming, **Enter** commits and **Esc** cancels. Review the loss count before removing logic or merging differing rows into `x`. Edit expressions that use an input before removing it.
- **Truth table** is available when **Settings → Circuit generation → Enable truth table generation** is on. Hiding it preserves existing data and leaves the expression editor available. Choose **Convert to truth table** to materialize up to 4,096 rows. Inputs are read-only. Click an output or press **Space** to cycle `0 → 1 → x → 0`, or type `0`, `1` or `X`. Use the arrow keys, **Home**, **End**, **Page Up** or **Page Down** to navigate. Page keys move ten rows. **Convert to expressions** asks before resolving don’t-cares and discarding the dense table.
- **Expressions** shows the applied expression separately from the draft for the selected output. Use `~`, `&`, `^`, `|`, parentheses and constants `0` or `1`. Expressions are limited to 16,384 bytes, 2,048 nodes and depth 64. **Simplify form** chooses sum of products (SOP) or product of sums (POS) for **Simplify**, which supports up to 12 inputs. **Enter**, **Ctrl+Enter** or **Cmd+Enter** applies just this output. When switching with a pending edit, choose **Apply**, **Revert** or **Keep editing**.

### Building a circuit

**Build options** defaults to **Create new circuit** with an editable, unique name. Choose **Standard gates** or **NAND only** and optionally **Two-input gates only**. Generation uses supplied expressions and minimizes other table columns as SOP. Bounded computations can stop at the 20,000,000-unit work limit. A generated circuit can contain up to 4,096 items and a project up to 65,536.

To update a definition, explicitly choose **Replace analyzed circuit**. Review the target name and ID, interface changes, parent count and affected contacts. Read-only or changed targets cannot be replaced. Choose **Generate** to prepare the circuit, then **Cancel** or **Replace**. Parent wires stay at their original coordinates, so check any moved or removed contacts. Creation and replacement each take one **Undo** to reverse.

## Stable simulation

The desktop and [CLI](cli.md) share **Stable** simulation. The simulator settles combinational logic before sampling state. If a level-triggered element changes, it repeats the process until the circuit settles. Only then can the clock advance.

To mute plugin sounds for a desktop session, set `SLEW_NO_AUDIO=1` before starting Slew. Any nonempty value except `0` disables playback. The CLI always runs silently.

- **Ready** means propagation is enabled and settled. Leave automatic ticks off and use **Tick once** to advance the clock manually.
- **Pause** suspends propagation. **Run** resumes pending work. **Reset Simulation** restores the initial runtime state.
- Select a component to inspect live values and controls. A width mismatch is reported on the affected net. Unrelated logic keeps running.
- If feedback reaches the propagation limit, simulation pauses. Check the feedback path, then choose **Reset Simulation** or **Run**. For missing modules and runtime faults, see [Wasm plugins](plugins.md#resource-limits-and-faults).

## Frame pacing, themes and preferences

Slew stores `slew/preferences.json` under the user configuration directory. On Linux this is `$XDG_CONFIG_HOME` or `~/.config`, on macOS it is `~/Library/Application Support`, and on Windows it is `%APPDATA%`.

- **Frame rate**: **Settings → Appearance → Max frame rate** caps live canvas updates and camera motion at **60 Hz**, **120 Hz** (default) or **VSync**, bounded by the display refresh rate. The simulation clock runs independently on its own thread.
- **Themes & custom colors**: Choose **Light** or **Dark** mode and a built-in color scheme (**Default**, **Ayu**, **Gruvbox**, **Nord**, **Catppuccin** or **Solarized**). Default keeps your Indigo, Blue or Teal accent; named schemes provide their own accent. Under **Custom colors**, Light and Dark modes each store 8 workbench/canvas colors and 6 signal colors that override the active scheme and accent with live RGB slider or `#RRGGBB` preview.
- In **Settings → Editor → Default font family**, choose **System default** or an installed font for new labels. Remembered templates retain edited fonts. Use **Font family** in the Inspector to change text, component labels, circuit labels or appearance text. If a font is missing, the canvas and PNG exports use a fallback while the project keeps the original name.
- **Settings → Files & Recovery → File dialog** offers **Built-in** (default) and **System**. If the operating system cannot open its picker, Slew opens the built-in picker for that request. Both pickers support open, save and folder selection. The memory editor imports and exports standalone `.hex` images in `v2.0 raw` format.
- **Settings → Libraries** shows the **Global Library Store** beside `preferences.json`. Use **Add Directory…** and **Remove** to manage up to 16 distinct additional search directories. Slew searches them in order after the user store. Relative paths start at the preferences file’s directory.
- Desktop and CLI preferences use **v23**. Portable exports omit `libraries.directories` and `libraries.repositories`. Imports preserve both lists on this machine. `simulation.tick_hz` stores **Unlimited** as `0`.

## Performance Overlay

Press **F12** or click **FPS** in the status bar to show or hide the overlay. A custom F12 shortcut takes precedence. The overlay starts off each session and leaves preferences and projects unchanged. It replaces the status bar’s rate readouts while visible. You can pan, zoom and select through the card in the upper-right corner of the canvas.

- **UI** shows frames submitted per second and the mean interval between submissions. An idle window can show zero FPS because sampling uses normal workbench updates.
- **Prepare + encode** shows CPU time for the last canvas pass. **GPU** counts draws and instances. Reading these values requires no GPU wait.
- **Atlas**, **Dedicated textures** and **Symbols** track texture pages, entries, dedicated textures and symbol cache usage. Atlas MiB measures allocated GPU texture capacity.
- **Ticks** compares the target and actual simulation rates. The readouts use binary units of 1,024 Hz per `1k` and 1,048,576 Hz per `1M`. **Circuit** counts components and wires in the active circuit.

## Exporting PNG images

Choose **File → Export Image…** in the circuit or appearance editor. The preview starts at the current view and canvas pixel size. On narrow windows, switch between **Preview** and **Options**.

1. Drag with the left or middle button to pan. Scroll or pinch to zoom around the pointer, or type a percentage from 0.01% to 1000%. **Fit all** centers the artwork and can zoom out further for large circuits. **Match view** restores the original view. With the preview focused, use the arrow keys to pan, **+** and **−** to zoom, **Shift** for larger steps and **F** to fit.
2. Enter the width and height in pixels or choose **1280 × 720**, **1920 × 1080**, **2560 × 1440** or **3840 × 2160**. **Lock aspect ratio** adjusts the other dimension as you type. Changing the ratio reveals more of the circuit to keep the framed region in view. The limits are 32,768 px per side and 33,554,432 pixels total. **Use largest safe size** reduces an oversized image proportionally.
3. Choose **Canvas** or **Transparent** and set **Show grid**. The grid starts with the workbench setting. The thin border marks the crop. The border and transparency checkerboard appear only in the preview.
4. Choose **Export…** to freeze the displayed circuit and its simulation state. Slew prepares the PNG in the background, then opens the file picker. Cancelling the picker or replacement confirmation returns to the same framing and resolution.

The GPU preview follows the simulation as it runs. Images use the canvas colors, detail level and origin setting, and omit selection, focus, hover and editing guides. Grid dots stay visible at preview size. The saved PNG renders at the requested resolution, so dot size and fine text edges can differ slightly.

## Platform notes

- **Linux x86-64** packages target Ubuntu 24.04. Install a Vulkan driver, Wayland or X11/XCB, xkbcommon, Fontconfig, ALSA runtime libraries and Noto Sans / Noto Sans Mono / Noto Sans CJK SC fonts. Interactive checks have covered Wayland and Xwayland.
- **Windows x86-64** uses DirectX 12. **macOS 15 or later** uses Metal on Apple Silicon. CI checks both platforms and release jobs build the native packages. Interactive verification on Windows and macOS is still pending. Windows packages are unsigned and macOS bundles are unsigned and unnotarized.
- Dark mode outlines custom subcircuit artwork and plugin boundaries; plugin authors control interior contrast.
