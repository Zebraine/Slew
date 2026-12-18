"""Share one SDK entry point between packaged and source-tree examples."""

import importlib.util
import os
import subprocess
import sys
from collections.abc import Iterator
from contextlib import contextmanager
from pathlib import Path
from tempfile import TemporaryDirectory
from typing import TYPE_CHECKING

ROOT = Path(__file__).resolve().parents[2]
BINARY = "logisim-cli.exe" if os.name == "nt" else "logisim-cli"
CLI = ROOT / BINARY if (ROOT / BINARY).is_file() else ROOT / "target/release" / BINARY
MANAGED = "LOGISIM_CLI_ADDR" in os.environ

if TYPE_CHECKING or importlib.util.find_spec("logisim_cli") is not None:
    import logisim_cli as sdk  # pyright: ignore[reportMissingModuleSource]
else:
    # Standalone Python can use the bundled SDK without installing a package.
    with TemporaryDirectory() as directory:
        subprocess.run([CLI, "python", "sdk", "--output", directory], check=True, stdout=subprocess.DEVNULL)
        sys.path.insert(0, directory)
        try:
            import logisim_cli as sdk
        finally:
            sys.path.pop(0)


def host(wasm_cache: Path | None = None) -> sdk.Context:
    if MANAGED:
        return sdk.managed()
    cache = wasm_cache.resolve() if wasm_cache else None
    return sdk.Context(sdk.Client(CLI, wasm_cache=cache), None)


@contextmanager
def open_project(client: sdk.Client, path: Path) -> Iterator[sdk.Project]:
    with client.open(path) as project:
        if project.info.get("partial") or project.info.get("warnings"):
            raise ValueError(f"Incomplete import of {path}: {project.info}")
        yield project
