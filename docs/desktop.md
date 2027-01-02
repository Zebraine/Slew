# Desktop Workbench

[Docs index](README.md) · [Project README](../README.md) · [Plugins](plugins.md) · [Project formats](formats.md)

The [Rune](https://github.com/anomalyco/rune) desktop workbench (`slew`) renders circuits on the GPU. It shares the editor, Stable simulator, file codecs and Wasmtime plugin host with the [headless CLI](cli.md).

## First circuit

1. Choose **File → New**. Place a **Button** and an **LED** from the left catalogue on the canvas. Select either component to inspect its properties.
2. Choose **Wire** (`W`) and drag from the button output to the LED input. You can also start a branch from the middle of a wire.
3. Choose **Poke** (`P`) and press and hold the button. The LED lights up until you release it.
4. Save with `Ctrl+S` (choose a name ending in `.lrs`). The title bar indicates unsaved changes.

**File → Open…** accepts binary `.lrs` projects and portable `.lrsb` bundles. **Save As…** writes a new `.lrs` project and switches the working file. See [saving and recovery](formats.md#saving-recovery-and-conversion).

To try a clock, open [`examples/counter.lrs`](../examples/counter.lrs) via **File → Open…** and run **Simulate → Tick once** (`Ctrl+T`) six times. The `Count` probe reads **3**.

## Controls and shortcuts

- **Tools**: `V` Select, `W` Wire, `P` Poke, `T` Text, `U` Tunnel, `R` Rotate.
- **History & search**: `Ctrl+Z` Undo, `Ctrl+Shift+Z` Redo, `Ctrl+F` searches the focused catalogue or settings panel.
- Press `Ctrl+T` to **Tick once** or `Ctrl+K` to toggle **Automatic ticks**. The toolbar shows the target rate (4 Hz by default) and the measured rate.
- Choose **Simulate → Tick frequency → Unlimited** to run as fast as the circuit can settle. Entering `0` under **Custom…** or in **Settings → Simulation** selects the same rate. For a fixed target, enter a whole number from 1 to 32,768 Hz. Changing the target leaves **Automatic ticks** on or off as before.
- On macOS, substitute `Cmd` for `Ctrl` in these shortcuts.
- Open **File → Settings** to configure language (English or Simplified Chinese), tick frequency, theme, interface density, editor defaults, shortcuts, autosave and crash recovery.

## Frame annotations

Under **Components → Built-in → Base**, use the checkboxes beside **Text**, **Frame** and **Callout** to show or hide each kind on the canvas and in **Export Image**. Hiding annotations deselects them and leaves the project unchanged. Placing a new annotation of a hidden kind shows that kind again.

Choose **Components → Built-in → Base → Frame** to mark a region behind the wiring and components. Click to place the current template at its top-left corner (initially 200 × 140), or drag between opposite corners in either direction. Placement and resizing snap to the 10-unit grid. A Frame has no ports and cannot rotate.

With **Select** (`V`), click the border or title badge to select the Frame. Drag a corner handle to resize it around the opposite corner. Components and wires take priority where they cross the border. The interior stays hollow for picking, even with a solid fill. A marquee drawn entirely inside selects the contents. Cross the border or badge to include the Frame.

In the Inspector, set **Width** and **Height** from 20 to 10,000, edit **Label** and the font for the top-left badge, and choose **Color** with optional transparency. A blank label hides the badge. **Fill opacity** ranges from 0% (outline only) to 100% of the chosen color’s opacity and defaults to 16%. The Inspector rounds to whole percentages. Save as [native `.lrs` v3 or later](formats.md#native-projects) to keep the annotation.

## Bus displays, pulses and breakpoints

To try all seven tools, open the [instruments.lrs board built by the Python example](python-sdk.md#build-and-run-a-board-with-breakpoints). Alternatively, use **Components → Built-in** to create the same connections.

1. Connect a 32-bit Constant holding `0x12345678` to **Input/Output → Hex Digit Display**. Set **Digits** to 8 to show the whole word. Changing the count enables decimal points for one digit and disables them for multiple digits. Enable them explicitly to add one input bit per dot.
2. Connect the same bus to **Wiring → Bit Slice**. Set the input width to 32, output width to 8 and LSB to 0. Connect the result to **Input/Output → LED Bar** with eight lights, most significant first. The bar reads `01111000`. Reverse the order or change polarity in the Inspector.
3. Connect the slice to **Gates → Reduction Gate**. Choose OR and wire the output to an LED. It lights because the byte contains a one. XOR instead tests odd parity.
4. Connect **Wiring → Reset Pulse** to **Wiring → Breakpoint** in Trigger mode. Leave the pulse active high for two ticks and set the breakpoint active low. After **Reset Simulation**, tick twice to pause at release. The footer reports the hit. Run or tick past a held condition. Use **Poke** on the pulse or its Inspector trigger to reload it, then tick twice for a new hit. The Inspector shows the remaining count.
5. For a bus mismatch, switch a Breakpoint to **Assert equal**. Connect the actual and expected buses at the chosen width. A connected low enable disables the comparison. Breakpoints observe settled values across instances. They never drive a net or create a simulation fault.
6. Choose **Base → Callout** to point to the breakpoint. Drag from the label to the tip. The leader starts at the badge corner nearest the tip. Select the line or badge and drag either endpoint to adjust it. Choose a straight or right-angle path, arrowheads and color in the Inspector. The leader can cross wires without connecting.

These features select [native v4](formats.md#native-projects) on save, except for the original single-digit display with its decimal point. Runtime hits and pulse counters stay out of the file.

## Dialogs and Settings

Each dialog has a title and a **×** (Close) button above a single horizontal rule. Scroll inside the pane you are using. When a dialog has final actions, they stay at the bottom right while the content scrolls. Use **Tab** and **Shift+Tab** to move focus. For destructive confirmations, click the action or focus it and press **Space**. Pressing **Enter** alone cannot confirm replacement or deletion.

Choose **File → Settings**. The category list and settings cards scroll independently. Press **Ctrl+F** to search across categories, then **Tab** to reach the results. **Esc** clears the search. Changes take effect as you make them. Close with **×**. Under **Advanced → Configuration**, you can copy the preferences path, import or export portable settings, or review a reset to defaults. Import preserves local paths, including library search directories.

## Libraries

The left explorer separates circuits and components across its two tabs: **Project** lists **Project Circuits** and imported circuit **Libraries** (hiding transitive helpers), while **Components** lists **Built-in** tools and loaded Wasm **Plugins**. Use `Ctrl+F` to search across all groups. To publish a circuit, open its layout, choose **Select** and clear the selection. In the Inspector, toggle **Public** (available to other projects) or **Private** (usable within this project). Save the project as `.lrs`.

Release packages include the official plugins. Before opening plugin examples from a source checkout, run `cargo run -p slew-cli -- library sync --lockfile plugins.lock.json` at the repository root. The [sync command](cli.md#sync-an-official-release) places verified modules in `plugins/` so the examples can resolve their saved paths.

### Browse & Install

Open **Project → Manage Libraries…** or use the **+** beside **Libraries** or **Plugins**. The three tabs share one draft. Use **Ctrl+F** (**Cmd+F** on macOS) to filter by name, identity, path, tool or circuit. The search stays in place when you choose a file or change tabs.

**Browse libraries** lists **Circuit libraries** first, then **Wasm plugins**. Within each type, files appear under **Project**, **User store**, **Configured directory**, **Bundled** and any fallback locations, in that order. Within each group, Slew sorts by title (ignoring case) and then by path. Each page shows headings only for groups with visible search results.

1. Choose **Add to Project** on a file in **Browse libraries**. To copy a local file into the user store, choose **Install Library File…**. After confirming the installation, you can add it from the list.
2. To switch sources, choose **Relink…** in **Project Libraries**, even on a **Synced** row. You can also add another copy in **Browse libraries**. The same circuit library ID or plugin ID and version turns the addition into a switch, even after **Remove from Project…**. Slew checks existing circuit and Pin identities or the plugin tools used in the project.
3. Check the pending badges and footer count. **Undo change** clears a row’s change. **Discard changes** clears the whole draft. Closing with **×** or **Esc** while changes are pending asks whether to discard them.
4. Choose **Confirm** to check all changes together. If a check fails, the manager keeps the draft and shows what to fix. After a successful commit, the manager stays open on the same tab. A single **Undo** restores all project edits. Store operations are permanent.

A Wasm module registers tools under **Components → Plugins**. A circuit library adds read-only snapshots of its public exports under **Project → Libraries**. Required private helpers stay hidden. Drag a snapshot onto a local circuit to place an instance or double-click to inspect it. Its banner offers **Detach to Local** and **Open Source**.

**Remove from Project…** removes an unused library’s embedded exports and helpers or unregisters the selected plugin version. It leaves files on disk. If instances remain at confirmation, the manager lists their parent circuits and IDs. Add a replacement or remove the instances before trying again. To keep a circuit library as editable local definitions, choose **Detach** instead. This preserves its connections and Wasm instances.

### Plugin repositories

New profiles include `Zebraine/slew-plugins` under **Settings → Libraries → Plugin repositories**. Profiles upgraded from v1–v22 start with an empty list. **Reset** replaces the saved list with just the official repository. **Remove** forgets a source, including the official one, and leaves installed files in place.

Enter a reference and choose **Add repository** to save up to 16 distinct sources in order. Use `owner/repo` for the latest GitHub release, `owner/repo@tag` for a specific release, or an HTTPS URL for the manifest itself. **Copy** copies the reference.

1. Open **Project → Manage Libraries… → Repositories**. All sources start collapsed. Choose **▸ Expand** to fetch a manifest and see its plugins. To inspect an unsaved source, enter a reference at the top and choose **Fetch** or press **Enter**.
2. Expand as many sources as you need. **▾ Collapse** keeps the manifest and pending changes. Expanding again uses the cached list until you close the manager. Choose **Refresh** to fetch a new list or **Cancel** to stop a request.
3. Press **Ctrl+F** to filter plugins across expanded sources by localized or original name, plugin ID, version or filename. This search runs locally. **Incompatible** explains the required ABI or minimum Slew version.
4. Choose **Stage for Project** to switch a local plugin to the repository copy or register a new one. **Installed** means the user store already has that exact module. You can still stage it to switch the project without downloading it again.
5. Use **Download & Install** to queue an installation. It also replaces a pending project removal of the same plugin ID and version. If the store has a conflicting filename or identity, stage **Delete from Store…** on that exact old entry in **Browse libraries** before confirming.
6. Choose **Confirm** to download and verify all queued modules across repositories. Inspect any permanent file changes before approving them.

Opening a project or the manager, switching tabs, checking local sources, searching, resolving dependencies and running a simulation all work offline. See [repository verification](plugins.md#repository-verification) for compatibility and trust checks.

### Delete a file from the user store

On **Browse libraries**, choose **Delete from Store…** to stage deletion. **Confirm** checks the complete draft and lists the exact paths to delete or replace. Choose **Apply changes** only after checking this list. **Cancel** returns to the draft. Pressing **Enter** alone cannot approve the operation. Other projects may depend on these files, and project **Undo** cannot restore them.

Only verified, direct `.lrs` and `.wasm` files in `$CONFIG/slew/libraries/` qualify, including manually copied files. Project neighbors, configured and bundled libraries, nested files, links and protected locations are excluded. Deletion is unavailable on platforms where Slew cannot verify file identity and link count, including Windows.

Slew checks the final project, including registrations without instances and tools in hidden helpers. If it still needs a Wasm file, remove the unused registration, switch to another copy or stage a verified replacement in the same draft. A circuit source can be deleted after review. Embedded snapshots remain usable. Another matching source may resolve instead, or the source may go offline until you relink it. Updates, **Open Source** and bundle export with locked sources require a usable source.

### Review changes

In **Project → Manage Libraries…**, choose **Check Updates** at the top right of **Project Libraries**. The badges indicate what you can do next.

| Badge | Action |
| --- | --- |
| **Synced** | The circuit source matches the saved digest or the module satisfies the saved requirements. |
| **Update available** | Choose **Preview & Update** to review the changed circuit source. |
| **Source offline** | Continue using embedded circuits. Choose **Relink…** to locate the source for updates. |
| **Missing** or **Mismatch** | Read the diagnostic and choose **Relink…**. Unresolved Wasm tools keep static graphics and output `E`. |

The preview lists added, removed and changed pins, then shows affected parent instances and contact positions. Check for disconnections and width mismatches. Choose **Stage update**, then **Confirm** to apply the reviewed change with the rest of the draft. Wires keep their coordinates. If the source changes during review, check again before applying it.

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
- With **Automatic ticks** on, the desktop worker can sleep when built-in storage and visible outputs stay unchanged for a full cycle of all clocks. The tick count stops while simulation stays enabled. Input, electrical edits and simulation controls wake the worker without replaying missed ticks. Changing only the rate leaves it asleep.
- Plugins may track clock edges silently if their state returns to exactly the same bytes after that cycle. Plugin output changes, transitions that need another pass and audio commands keep the worker awake. If total plugin state exceeds 4 MiB, any change to it keeps the worker awake.
- Blinking indicators, active timers, wall-clock plugins and combined clock periods longer than 4,096 ticks also keep the worker awake.
- **Pause** suspends propagation. **Run** resumes pending work. **Reset Simulation** restores the initial runtime state.
- Select a component to inspect live values and controls. A width mismatch is reported on the affected net. Unrelated logic keeps running.
- If feedback reaches the propagation limit, simulation pauses. Check the feedback path, then choose **Reset Simulation** or **Run**. For missing modules and runtime faults, see [Wasm plugins](plugins.md#resource-limits-and-faults).

## Frame pacing, themes and preferences

Slew stores `slew/preferences.json` under the user configuration directory. On Linux this is `$XDG_CONFIG_HOME` or `~/.config`, on macOS it is `~/Library/Application Support`, and on Windows it is `%APPDATA%`.

- **Frame rate**: **Settings → Appearance → Max frame rate** caps live canvas updates and camera motion at **60 Hz**, **120 Hz** (default) or **VSync**, bounded by the display refresh rate. The simulation clock runs independently on its own thread.
- **Themes & custom colors**: Choose **Light** or **Dark** mode and a built-in color scheme (**Default**, **Ayu**, **Gruvbox**, **Nord**, **Catppuccin** or **Solarized**). Default keeps your Indigo, Blue or Teal accent; named schemes provide their own accent. Under **Custom colors**, Light and Dark modes each store 8 workbench/canvas colors and 6 signal colors that override the active scheme and accent with live RGB slider or `#RRGGBB` preview.
- In **Settings → Editor → Default font family**, choose **System default** or an installed font for new labels. Remembered templates retain edited fonts. Use **Font family** in the Inspector to change text, component labels, circuit labels or appearance text. If a font is missing, the canvas and PNG exports use a fallback while the project keeps the original name.
- **Settings → Files & Recovery → File dialog** offers **System** (default) and **Built-in**. If the selected picker fails to open, Slew falls back to the other picker for that request. Both pickers support open, save and folder selection. The memory editor imports and exports standalone `.hex` images in `v2.0 raw` format.
- **Settings → Libraries** shows the **Global Library Store** beside `preferences.json`. Use **Add Directory…** and **Remove** to manage up to 16 distinct additional search directories. Slew searches them in order after the user store. Relative paths start at the preferences file’s directory.
- Desktop and CLI preferences use **v23**. Portable exports omit `libraries.directories` and `libraries.repositories`. Imports preserve both lists on this machine. `simulation.tick_hz` stores **Unlimited** as `0`.

## Performance Overlay

Press **F12** or click **FPS** in the status bar to show or hide the overlay. A custom F12 shortcut takes precedence. The overlay starts off each session and leaves preferences and projects unchanged. You can pan, zoom and select through the card in the upper-right corner of the canvas.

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
