# Desktop Workbench

[Docs index](README.md) · [Project README](../README.md) · [Plugins](plugins.md) · [Project formats](formats.md)

The desktop workbench uses standalone **GPUI 0.3** on top of the GUI-free `slew-editor`, simulator, file codecs and Wasmtime plugin host.

## First circuit

1. Choose **File → New**. Place a **Button** and an **LED** from the left catalogue on the canvas. Select either component to inspect its properties.
2. Choose **Wire** (`W`) and drag from the button output to the LED input. You can also start a branch from the middle of a wire.
3. Choose **Poke** (`P`) and press and hold the button. The LED lights up until you release it.
4. Save with `Ctrl+S` (choose a name ending in `.lrs`). The title bar indicates unsaved changes.

To try a clock, open [`examples/cli/counter.lrs`](../examples/cli/counter.lrs) via **File → Open…** and run **Simulate → Tick once** (`Ctrl+T`) six times. The `Count` probe reads **3**.

## Controls and shortcuts

- **Tools**: `V` Select, `W` Wire, `P` Poke, `T` Text, `U` Tunnel, `R` Rotate.
- **History & search**: `Ctrl+Z` Undo, `Ctrl+Shift+Z` Redo, `Ctrl+F` searches the focused catalogue or settings panel.
- **Simulation**: `Ctrl+T` Tick once, `Ctrl+K` Automatic ticks (4 Hz default; toolbar shows target and measured rates), `Ctrl+I` Step one event batch while paused.
- On macOS, substitute `Cmd` for `Ctrl` in these shortcuts.
- Open **File → Settings** to configure language (English or Simplified Chinese), tick frequency, theme, interface density, editor defaults, shortcuts, autosave and crash recovery.

## Combinational analysis

Generate combinational circuits from truth tables (up to **12 inputs**) or Boolean expressions (up to **32 inputs**). Both support up to **32 outputs**.

## Stable simulation

The desktop always runs in **Stable** mode: it converges combinational logic before sampling sequential state on the next clock edge. Circuits that fail preflight fall back to event propagation.

- **Ready** means propagation is enabled and settled.
- Selecting **Pause** followed by **Step Simulation** (`Ctrl+I`) propagates one event batch.
- Selecting a component displays its live values and interactive controls in the inspector.
- For independent headless mode selection (`auto`, `stable` or `event`), use the [CLI](cli.md).

## Frame pacing, themes and preferences

Slew stores `slew/preferences.json` under the user configuration directory. On Linux this is `$XDG_CONFIG_HOME` or `~/.config`, on macOS it is `~/Library/Application Support`, and on Windows it is `%APPDATA%`.

- **Frame rate**: **Settings → Appearance → Max frame rate** caps live canvas updates and camera motion at **60 Hz**, **120 Hz** (default) or **VSync**, bounded by the display refresh rate. The simulation clock runs independently on its own thread.
- **Themes & custom colors**: Choose **Light** or **Dark** mode and a built-in color scheme (**Default**, **Ayu**, **Gruvbox**, **Nord**, **Catppuccin** or **Solarized**). Default keeps your Indigo, Blue or Teal accent; named schemes provide their own accent. Under **Custom colors**, Light and Dark modes each store 8 workbench/canvas colors and 6 signal colors that override the active scheme and accent with live RGB slider or `#RRGGBB` preview.
- **Fonts**: **Settings → Editor** selects the default font family (Dialog, Monospace or Serif), size, bold and italic for new labels. Remembered templates retain edited fonts; if no system serif face is installed, Serif falls back to the proportional font with a warning.
- **Preferences schema**: Desktop and CLI write **v19** preferences. Older supported files through v18 load with the Default scheme and empty color overrides (and default a missing `appearance.max_frame_rate` to `120 Hz`). Saving removes retired runtime and simulation-mode keys.

## Exporting PNG images

1. Choose **File → Export Image…** in the circuit or appearance editor. The preview opens with the current camera and theme. Drag with the left or middle mouse button to pan; scroll or pinch to zoom around the pointer.
2. Enter a **View zoom** percentage, choose **Fit** or **100%**, or return with **Match view**. **Show grid** affects only the exported image.
3. Choose **1×**–**4×** or enter an **Export scale** from `0.25` to `8`. Pixel dimensions update live (up to 32,768 px per side and 33,554,432 total pixels).
4. Click **Choose Path…** to render on the CPU and save `<circuit>.png`. Cancelling the file picker returns to the framing preview; overwriting an existing file requires confirmation.

## Platform notes

- Linux packages target Ubuntu 24.04 and require a Vulkan driver, Wayland or X11, xkbcommon, Fontconfig, ALSA runtime libraries, and Noto Sans / Noto Sans Mono / Noto Sans CJK SC fonts.
- Dark mode outlines custom subcircuit artwork and plugin boundaries; plugin authors control interior contrast.
- Windows and macOS release packages are currently unsigned and unnotarized, and manual interactive verification has covered Linux (Wayland and X11) only.
