# Slew for Rune

This Linux desktop shell shares Slew’s workspace, simulation, and canvas replay.
It builds as a standalone Rust 1.100.0 workspace with its own lockfile and a
pinned Rune revision. Run these commands from the repository root.

```sh
cargo build --manifest-path apps/slew-rune/Cargo.toml --locked --release

# Offscreen tests need a Vulkan driver, including on headless machines.
sandbox=$(mktemp -d)
env -u DISPLAY -u WAYLAND_DISPLAY XDG_CONFIG_HOME="$sandbox/config" \
  XDG_CACHE_HOME="$sandbox/cache" XDG_DATA_HOME="$sandbox/data" \
  XDG_STATE_HOME="$sandbox/state" cargo test --manifest-path apps/slew-rune/Cargo.toml --locked

# Start a blank project, or open a file on Wayland or X11.
apps/slew-rune/target/release/slew-rune
env -u DISPLAY apps/slew-rune/target/release/slew-rune examples/cli/counter.lrs
env -u WAYLAND_DISPLAY apps/slew-rune/target/release/slew-rune examples/cli/counter.lrs
```

See the [Linux build requirements](../../README.md#build-from-source).
Use `--print-plugin-runtime` for a headless ABI and module cache check.
