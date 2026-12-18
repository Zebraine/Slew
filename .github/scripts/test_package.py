"""Exercise the shipped CLI and showcase from a freshly extracted native archive."""

import argparse
import hashlib
import json
import os
import plistlib
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from pathlib import Path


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
                program = Path(entry.name).name in {"slew", "slew-cli"}
                mode = 0o755 if entry.isdir() or program else 0o644
                if (entry.uid, entry.gid, entry.mtime, entry.uname, entry.gname, entry.mode) != (
                    0, 0, 0, "", "", mode
                ) or not (entry.isfile() or entry.isdir()):
                    raise ValueError(f"Unexpected archive metadata for {entry.name}")


def check_inventory(root, package):
    expected = {Path(p) for p in (
        "README.md", "README.zh-CN.md", "LICENSE", "examples/cli/README.md",
        "docs/README.md", "docs/desktop.md", "docs/cli.md",
        "docs/python-sdk.md", "docs/plugins.md", "docs/formats.md", "docs/roadmap.md",
        "examples/cli/build_showcase.py", "examples/cli/showcase_sdk.py",
    )}
    expected.update(p.relative_to(root) for p in (root / "assets").iterdir()
                    if p.suffix in {".png", ".svg"})
    for group, suffixes in [("course", {".lrs"}), ("game", {".lrs", ".asm", ".hex"})]:
        expected.update(p.relative_to(root) for p in (root / "examples" / group).iterdir()
                        if p.suffix in suffixes)
    expected.update(Path("examples/cli") / f"{name}.lrs" for name in ("counter", "adder", "register-file"))
    expected.update(Path("examples/cli/lumenOS") / name for name in (
        "README.md", "lumen_soc.lrs", "lumenos.hex", "bringup.hex",
        "build_lumen_soc.py", "verify_lumenos.py",
    ))
    expected.update(Path("examples/cli/pipeline-interrupt") / name for name in (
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
        contents = Path("Slew.app/Contents")
        desktop = contents / "MacOS/slew"
        expected.update({desktop, contents / "Info.plist", Path("slew-cli")})
        info = plistlib.loads((package / contents / "Info.plist").read_bytes())
        if (info["CFBundleIdentifier"], info["CFBundleName"], info["CFBundleExecutable"]) != (
            "org.slew.desktop", "Slew", desktop.name
        ):
            raise ValueError("Unexpected Slew bundle identity")
    else:
        suffix = ".exe" if os.name == "nt" else ""
        desktop = Path("slew" + suffix)
        expected.update({desktop, Path("slew-cli" + suffix)})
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
    check_archive_metadata(archive)
    with tempfile.TemporaryDirectory(prefix="slew-package-test-") as tmp:
        shutil.unpack_archive(archive, tmp)
        package, = Path(tmp).iterdir()
        suffix = ".zip" if os.name == "nt" else ".tar.gz"
        if not package.name.startswith("slew-v") or archive.name != package.name + suffix:
            raise ValueError(f"Unexpected package name: {archive.name}")
        check_inventory(root, package)
        examples = package / "examples/cli"

        binary = package / ("slew-cli.exe" if os.name == "nt" else "slew-cli")

        def cli(*args):
            result = subprocess.run([binary, *args], check=False, cwd=package, stdout=subprocess.PIPE)
            reply = json.loads(result.stdout)
            if result.returncode or not reply["ok"]:
                raise ValueError(f"Packaged CLI failed for {args}: {reply}")
            return reply["data"]

        def managed(script, *args):
            data = cli("run", script, "--python", sys.executable, "--", *args)
            if not data["requests_served"] or data["exit_code"]:
                raise ValueError(f"Script did not use the managed CLI: {script}")

        # The extracted scripts must work without the checkout or a Python install of the SDK.
        showcase = examples / "build_showcase.py"
        managed(showcase)
        subprocess.run([sys.executable, "-E", "-s", "-B", showcase], cwd=package, check=True)
        lumen = examples / "lumenOS"
        pipeline = examples / "pipeline-interrupt"
        managed(lumen / "build_lumen_soc.py")
        managed(lumen / "verify_lumenos.py", "--jobs", "4")
        managed(pipeline / "build_pipeline_interrupt.py", "--verify")
        for project, plugin in (
            (lumen / "lumen_soc.lrs", "lumen-io"),
            (pipeline / "pipeline-interrupt.lrs", "course"),
        ):
            if project.read_bytes() != (root / project.relative_to(package)).read_bytes():
                raise ValueError(f"Packaged CLI did not reproduce {project.name}")
            source, = cli("inspect", "file", project)["plugin_sources"]
            if source["path"] != f"../../../plugins/{plugin}/{plugin}.wasm" or source["fallback"] != "":
                raise ValueError(f"Non-portable dependency in {project.name}")

        for module in sorted((package / "plugins").glob("*/*.wasm")):
            manifest = cli("inspect", "catalog", "--wasm", module)
            if manifest["id"] != f"org.slew.{module.stem}":
                raise ValueError(f"Unexpected plugin identity in {module.name}")
            if plugin_check:
                subprocess.run([plugin_check, module], check=True)
        for project in sorted((package / "examples").rglob("*.lrs")):
            report = cli("inspect", "check", project)
            if not report["ok"]:
                raise ValueError(f"Packaged project failed inspection: {project}: {report['summary']}")
        for group in ("course", "game"):
            for project in sorted((package / "examples" / group).glob("*.lrs")):
                run = cli("sim", "run", project, "--ticks", "1", "--include-state")
                state = run["state"]
                if (run["failure"] or run["ticks_advanced"] != 1 or state["error"]
                        or state["diagnostics"] or state["pending_count"] or state["limited"]
                        or not state["plugins"] or any(p["status"] != "loaded" for p in state["plugins"])):
                    raise ValueError(f"Packaged simulation failed for {project.name}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("--plugin-check", type=Path, help="Native slew-plugin-check executable")
    args = parser.parse_args()
    check_archive(args.archive.resolve(), args.plugin_check.resolve() if args.plugin_check else None)
