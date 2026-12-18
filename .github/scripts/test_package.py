"""Exercise the shipped Agent and showcase from a freshly extracted native archive."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile


def check_archive_metadata(archive):
    with archive.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
        stream.seek(0)
        if archive.name.endswith(".tar.gz") and stream.read(8)[3:8] != bytes(5):
            raise ValueError("Unexpected gzip flags or timestamp")
    if Path(str(archive) + ".sha256").read_text().split() != [digest, archive.name]:
        raise ValueError(f"Checksum mismatch for {archive.name}")
    if archive.suffix == ".zip":
        with zipfile.ZipFile(archive) as bundle:
            for entry in bundle.infolist():
                if entry.date_time != (1980, 1, 1, 0, 0, 0) or entry.external_attr != 0x20:
                    raise ValueError(f"Unexpected archive metadata for {entry.filename}")
    if archive.name.endswith(".tar.gz"):
        with tarfile.open(archive, "r:gz") as bundle:
            for entry in bundle:
                program = Path(entry.name).name in {"logisim-rs", "logisim-agent"}
                mode = 0o755 if entry.isdir() or program else 0o644
                if (entry.uid, entry.gid, entry.mtime, entry.uname, entry.gname, entry.mode) != (
                    0, 0, 0, "", "", mode
                ) or not (entry.isfile() or entry.isdir()):
                    raise ValueError(f"Unexpected archive metadata for {entry.name}")


def check_inventory(root, package, names):
    expected = {Path(p) for p in (
        "README.md", "README.zh-CN.md", "LICENSE", "examples/agent/README.md",
        "docs/agent.md",
    )}
    expected.update(p.relative_to(root) for p in (root / "assets").glob("*.png"))
    for group, suffixes in [("course", {".lrs"}), ("game", {".lrs", ".asm", ".hex"})]:
        expected.update(p.relative_to(root) for p in (root / "examples" / group).iterdir()
                        if p.suffix in suffixes)
    expected.update(Path("examples/agent") / f"{name}.lrs" for name in names)
    expected.update(Path("examples/agent/lumenOS") / name for name in (
        "README.md", "lumen_soc.lrs", "lumenos.hex", "bringup.hex",
        "build_lumen_soc.py", "verify_lumenos.py",
    ))
    expected.update(Path("examples/agent/pipeline-interrupt") / name for name in (
        "README.md", "pipeline-interrupt.lrs", "build_pipeline_interrupt.py",
    ))
    for rel in expected:
        if (package / rel).read_bytes() != (root / rel).read_bytes():
            raise ValueError(f"Packaged file differs from its source: {rel}")
    for plugin in ("course", "ttl", "ttl-combinational", "ttl-sequential", "input", "display", "lumen-io"):
        module = Path("plugins") / plugin / f"{plugin}.wasm"
        expected.add(module)
        if (package / module).read_bytes() != (root / module).read_bytes():
            raise ValueError(f"Packaged plugin differs from its source: {module}")
    if package.name.endswith("-apple-darwin"):
        contents = Path("Logisim rs.app/Contents")
        desktop = contents / "MacOS/logisim-rs"
        expected.update({desktop, contents / "Info.plist", Path("logisim-agent")})
    else:
        suffix = ".exe" if os.name == "nt" else ""
        desktop = Path("logisim-rs" + suffix)
        expected.update({desktop, Path("logisim-agent" + suffix)})
    report = Path("desktop-runtime.json")
    expected.add(report)
    runtime = json.loads(subprocess.check_output(
        [package / desktop, "--print-plugin-runtime"], text=True, encoding="utf-8", timeout=15,
    ))
    if runtime != {"engine": "wasmtime", "abi": 4, "private_disk_cache": package.name.endswith("-linux-gnu")}:
        raise ValueError(f"Unexpected desktop runtime: {runtime}")
    if runtime != json.loads((package / report).read_bytes()):
        raise ValueError("Packaged desktop engine record differs from the executable")
    directories = {parent for rel in expected for parent in rel.parents if parent != Path(".")}
    actual = {p.relative_to(package) for p in package.rglob("*")}
    if actual != expected | directories:
        raise ValueError(f"Unexpected or missing package paths: {sorted(actual ^ (expected | directories))}")
    if not all((package / rel).is_file() for rel in expected):
        raise ValueError("Expected regular files in the package")


def check_archive(archive, plugin_check=None):
    root = Path(__file__).resolve().parents[2]
    # Exercise the same probe and input trajectories with the Agent in the archive.
    showcase = runpy.run_path(str(root / "examples/agent/build_showcase.py"))
    names = showcase["NAMES"]
    session, call = showcase["session"], showcase["call"]
    check_archive_metadata(archive)
    with tempfile.TemporaryDirectory(prefix="logisim-package-test-") as tmp:
        shutil.unpack_archive(archive, tmp)
        package, = Path(tmp).iterdir()
        check_inventory(root, package, names)
        examples = package / "examples/agent"

        binary = package / ("logisim-agent.exe" if os.name == "nt" else "logisim-agent")
        lumen = examples / "lumenOS"
        inspected = json.loads(subprocess.check_output(
            [binary, "lrs", "inspect", "--input", lumen / "lumen_soc.lrs"], cwd=package,
        ))
        source, = inspected["data"]["plugin_sources"]
        if source["path"] != "../../../plugins/lumen-io/lumen-io.wasm" or source.get("fallback"):
            raise ValueError("Expected the package-relative Lumen I/O module")
        subprocess.run([sys.executable, "-B", lumen / "verify_lumenos.py"], cwd=package, check=True)
        pipeline = examples / "pipeline-interrupt"
        subprocess.run(
            [sys.executable, "-X", "utf8", "-B", pipeline / "build_pipeline_interrupt.py", "--verify"],
            cwd=package, check=True,
        )
        project = pipeline / "pipeline-interrupt.lrs"
        if project.read_bytes() != (root / project.relative_to(package)).read_bytes():
            raise ValueError("Packaged Agent did not reproduce the interrupt pipeline")
        with subprocess.Popen([binary, "cli"], cwd=package, stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, text=True, encoding="utf-8") as process:
            for module in sorted((package / "plugins").glob("*/*.wasm")):
                call(process, "plugin_catalog", path=str(module))
                if plugin_check:
                    subprocess.run([plugin_check, module], check=True)
            for group in ("course", "game"):
                for project in sorted((package / "examples" / group).glob("*.lrs")):
                    with session(process, project) as sid:
                        state = call(process, "simulation_open", session=sid)
                        if (state["error"] or state["diagnostics"] or state["pending_count"]
                                or state["limited"] or not state["plugins"]
                                or any(p["status"] != "loaded" for p in state["plugins"])):
                            raise ValueError(f"Packaged simulation failed for {project.name}")
            showcase["check_showcase"](process, examples)
            process.stdin.close()
            if process.wait():
                raise RuntimeError("Packaged Agent exited unsuccessfully")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("--plugin-check", type=Path, help="Native logisim-plugin-check executable")
    args = parser.parse_args()
    check_archive(args.archive.resolve(), args.plugin_check.resolve() if args.plugin_check else None)
