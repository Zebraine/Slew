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

## Libraries

The left explorer separates circuits and components across its two tabs: **Project** lists **Project Circuits** and imported circuit **Libraries** (hiding transitive helpers), while **Components** lists **Built-in** tools and loaded Wasm **Plugins**. Use `Ctrl+F` to search across all groups. To publish a circuit, open its layout, choose **Select** and clear the selection. In the Inspector, toggle **Public** (available to other projects) or **Private** (usable within this project). Save the project as `.lrs`.

### Browse & Install

1. Choose **Project → Manage Libraries…** or the **+** beside **Libraries** (on **Project**) or **Plugins** (on **Components**). Select **Browse libraries**. Badges identify project neighbors, the user store, configured directories and bundled libraries.
2. Choose **Install Library File…** at the top right to copy a validated `.lrs` or `.wasm` file into your user store. Slew reuses an identical file and reports a conflict if the contents differ. Install any required Wasm files separately.
3. Choose **Add to Project** on a listed library. The manager stays open and reports each result so you can add several libraries before closing with **×**. A Wasm module registers its tools under **Components → Plugins**. A circuit library adds read-only snapshots of all public exports, including the helpers they need, under **Project → Libraries**. Transitive helpers stay hidden from the explorer and public exports.

Use **Ctrl+F** (**Cmd+F** on macOS) to search both tabs. Each word must occur somewhere in the library’s name, identity, status, origin, path, public circuits or tools. The search stays in place across updates and file selection. Press **Esc** to clear it.

Drag a snapshot onto a local circuit to place an instance. Double-click its entry to inspect it. Its read-only banner offers **Detach to Local** to edit an independent copy, or **Open Source** to open the resolved library after handling any unsaved changes. To make all snapshots from one library editable together, choose **Detach** on its **Project Libraries** row.

Choose **Remove from Project…** on a **Project Libraries** row to review the impact. Removing an unused circuit library removes its embedded exports and helpers. Removing an unused Wasm plugin clears only the selected version’s registration. Both changes support **Undo** and leave files on disk untouched. **Esc** or **×** returns to the filtered list.

When circuits still use a library, the review lists the parent circuits and instance IDs. Choose **Back** to edit those instances or **Detach to Local** to keep the complete circuit library as editable local definitions with the same connections. Detaching preserves Wasm instances. Remove all instances of a plugin before removing its registration. If a plugin is missing or incompatible, use **Relink…** to locate a matching module.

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

Generate combinational circuits from truth tables (up to **12 inputs**) or Boolean expressions (up to **32 inputs**). Both support up to **32 outputs**.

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
- Desktop and CLI preferences use **v22**. The host keeps `libraries.directories` on this machine and excludes it from settings exports. `simulation.tick_hz` stores **Unlimited** as `0`.

## Performance Overlay

Press **F12** or click **FPS** in the status bar to show or hide the overlay. A custom F12 shortcut takes precedence. The overlay starts off each session and leaves preferences and projects unchanged. It replaces the status bar’s rate readouts while visible. You can pan, zoom and select through the card in the upper-right corner of the canvas.

- **UI** shows frames submitted per second and the mean interval between submissions. An idle window can show zero FPS because sampling uses normal workbench updates.
- **Prepare + encode** shows CPU time for the last canvas pass. **GPU** counts draws and instances. Reading these values requires no GPU wait.
- **Atlas**, **Dedicated textures** and **Symbols** track texture pages, entries, dedicated textures and symbol cache usage. Atlas MiB measures allocated GPU texture capacity.
- **Ticks** compares the target and actual simulation rates. The readouts use binary units of 1,024 Hz per `1k` and 1,048,576 Hz per `1M`. **Circuit** counts components and wires in the active circuit.

## Exporting PNG images

1. Choose **File → Export Image…** in the circuit or appearance editor. The image starts at the canvas’s physical pixel dimensions and captures the displayed view, colors, selection, grid, origin and simulation tick. The simulator keeps running. Choose **Refresh** to capture a newer tick or **Off** to omit live state.
2. Enter a width or height in pixels, or choose a preset. **Lock aspect ratio** keeps the ratio fixed across repeated edits. A change in aspect ratio reveals more of the circuit to contain the original region. The limits are 32,768 px per side and 33,554,432 pixels total. **Use largest safe size** reduces an oversized draft proportionally.
3. Drag with the left or middle button to pan. Scroll or pinch over the image to zoom, or enter a framing zoom from 0.01% to 6,400%. **Fit all** can zoom out further. **Match view** restores the original region and zoom. With the preview focused, use arrows to pan, **+** and **−** to zoom (hold **Shift** for larger steps), and **F** to fit.
4. Choose **Full** detail to include small labels and contacts. **Clean output** hides selection, focus and appearance guides. The checkerboard behind a transparent image appears only in the preview. **Inspect 1:1** displays one file pixel per device pixel. Pan to inspect and press **Esc** to leave inspection. Framing and inspection leave the file dimensions unchanged.
5. Wait for **Ready**, then choose **Export…** to save the previewed PNG. Cancelling the picker or replacement confirmation returns to the draft. On a narrow window, switch between **Preview** and **Options**.

## Platform notes

- **Linux x86-64** packages target Ubuntu 24.04. Install a Vulkan driver, Wayland or X11/XCB, xkbcommon, Fontconfig, ALSA runtime libraries and Noto Sans / Noto Sans Mono / Noto Sans CJK SC fonts. Interactive checks have covered Wayland and Xwayland.
- **Windows x86-64** uses DirectX 12. **macOS 15 or later** uses Metal on Apple Silicon. CI checks both platforms and release jobs build the native packages. Interactive verification on Windows and macOS is still pending. Windows packages are unsigned and macOS bundles are unsigned and unnotarized.
- Dark mode outlines custom subcircuit artwork and plugin boundaries; plugin authors control interior contrast.
