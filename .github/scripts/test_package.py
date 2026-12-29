"""Exercise the shipped CLI and showcase from a freshly extracted native archive."""

import argparse
import hashlib
import io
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

from package import archive_sha256, cli_data

# The shipped projects predate Protocol 2's seeded component and routing IDs.
# Pin the complete native bytes produced by the new generators independently.
REBUILD_SHA256 = {
    "lumen_soc.lrs": "9da2613cca068f94ca8e1a248080f4fd140740531943b0b1fefbf05b34e8e3db",
    "pipeline-interrupt.lrs": "fd27339fa7bfea6602155f398eb8b88d378c5ca490e5b288dfdb43e450cd5438",
}


def rebuild_contents(document):
    """Compare native inspections across ID generations, retaining every Pin binding."""
    for circuit in document["circuits"]:
        # Components retain their document order. Ports and wires are sorted by ID
        # on disk, so compare those by bound component and geometry respectively.
        indices = {part.pop("agent_id"): i for i, part in enumerate(circuit["components"])}
        if circuit["appearance"] is not None:
            ports = circuit["appearance"]["ports"]
            for port in ports:
                port["pin"] = indices[port["pin"]]
            ports.sort(key=lambda port: port["pin"])
        for wire in circuit["wires"]:
            del wire["agent_id"]
        circuit["wires"].sort(key=lambda wire: json.dumps(wire, sort_keys=True))
    return document


def check_archive_metadata(archive):
    with archive.open("rb") as stream:
        digest = archive_sha256(stream)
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
    if runtime != {"abi": 5, "private_disk_cache": package.name.endswith("-linux-gnu")}:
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
            return cli_data(binary, *args, cwd=package)

        def managed(script, *args):
            data = cli("run", script, "--python", sys.executable, "--", *args)
            if not data["requests_served"] or data["exit_code"]:
                raise ValueError(f"Script did not use the managed CLI: {script}")

        # The extracted scripts must work without the checkout or a Python install of the SDK.
        for command, filename in (("sdk", "slew.py"), ("stubs", "slew.pyi")):
            exported = subprocess.check_output([binary, "python", command], cwd=package)
            if exported != (root / "crates/slew-cli/python" / filename).read_bytes():
                raise ValueError(f"Packaged Python export differs from {filename}")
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
            if hashlib.sha256(project.read_bytes()).hexdigest() != REBUILD_SHA256[project.name]:
                raise ValueError(f"Protocol 2 rebuild differs from the approved bytes for {project.name}")
            rebuilt = cli("inspect", "file", project)
            shipped = cli("inspect", "file", root / project.relative_to(package))
            if rebuild_contents(rebuilt) != rebuild_contents(shipped):
                raise ValueError(f"Rebuilt circuit differs from the shipped project: {project.name}")
            source, = rebuilt["plugin_sources"]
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
                if (run["fault"] or run["ticks_advanced"] != 1 or state["fault"]
                        or state["diagnostics"] or state["pending_count"] or state["limited"]
                        or not state["plugins"] or any(p["status"] != "loaded" for p in state["plugins"])):
                    raise ValueError(f"Packaged simulation failed for {project.name}")


def parse_ar(data):
    if not data.startswith(b"!<arch>\n"):
        raise ValueError("Invalid ar archive magic")
    pos = 8
    members = []
    while pos < len(data):
        if pos + 60 > len(data):
            raise ValueError("Truncated ar member header")
        header = data[pos : pos + 60]
        if header[58:60] != b"`\n":
            raise ValueError("Invalid ar member trailer")
        name = header[:16].decode("ascii").rstrip(" /")
        mtime = header[16:28].decode("ascii").strip()
        uid = header[28:34].decode("ascii").strip()
        gid = header[34:40].decode("ascii").strip()
        mode = header[40:48].decode("ascii").strip()
        size = int(header[48:58].decode("ascii").strip())
        if (mtime, uid, gid, mode) != ("0", "0", "0", "100644"):
            raise ValueError(f"Non-deterministic ar metadata for {name}: {(mtime, uid, gid, mode)}")
        pos += 60
        payload = data[pos : pos + size]
        if len(payload) != size:
            raise ValueError(f"Truncated ar member payload: {name}")
        pos += size + (size % 2)
        members.append((name, payload))
    return members


def check_tar_bytes(payload, executable_names):
    if payload[3:8] != bytes(5):
        raise ValueError("Unexpected gzip flags or timestamp inside .deb tar.gz")
    with tarfile.open(fileobj=io.BytesIO(payload), mode="r:gz") as bundle:
        for entry in bundle:
            program = Path(entry.name).name in executable_names
            mode = 0o755 if entry.isdir() or program else 0o644
            if (entry.uid, entry.gid, entry.mtime, entry.uname, entry.gname, entry.mode) != (
                0, 0, 0, "", "", mode
            ) or not (entry.isfile() or entry.isdir()):
                raise ValueError(f"Unexpected .deb tar metadata for {entry.name}")


def check_deb(archive, plugin_check=None):
    root = Path(__file__).resolve().parents[2]
    raw = archive.read_bytes()
    digest = hashlib.sha256(raw).hexdigest()
    if Path(str(archive) + ".sha256").read_text().split() != [digest, archive.name]:
        raise ValueError(f"Checksum mismatch for {archive.name}")
    members = parse_ar(raw)
    if [name for name, _ in members] != ["debian-binary", "control.tar.gz", "data.tar.gz"]:
        raise ValueError(f"Unexpected .deb members: {[name for name, _ in members]}")
    if members[0][1] != b"2.0\n":
        raise ValueError(f"Unexpected debian-binary version: {members[0][1]!r}")
    check_tar_bytes(members[1][1], set())
    check_tar_bytes(members[2][1], {"slew", "slew-cli"})

    with tempfile.TemporaryDirectory(prefix="slew-deb-test-") as tmp:
        tmp_path = Path(tmp)
        control_dir = tmp_path / "control"
        data_dir = tmp_path / "data"
        control_dir.mkdir()
        data_dir.mkdir()
        with tarfile.open(fileobj=io.BytesIO(members[1][1]), mode="r:gz") as tar:
            tar.extractall(control_dir, filter="data")
        with tarfile.open(fileobj=io.BytesIO(members[2][1]), mode="r:gz") as tar:
            tar.extractall(data_dir, filter="data")

        control = (control_dir / "control").read_text(encoding="utf-8")
        for required in (
            "Package: slew\n",
            "Architecture: amd64\n",
            "Depends: libc6 (>= 2.39)",
            "libasound2t64 | libasound2",
            "libvulkan1",
        ):
            if required not in control:
                raise ValueError(f"Missing control field in .deb: {required}")

        md5_entries = {}
        for line in (control_dir / "md5sums").read_text(encoding="utf-8").splitlines():
            expected_md5, rel = line.split("  ", 1)
            md5_entries[rel] = expected_md5
        actual_files = sorted(
            p.relative_to(data_dir).as_posix() for p in data_dir.rglob("*") if p.is_file()
        )
        if sorted(md5_entries) != actual_files:
            raise ValueError("md5sums file list does not match data.tar.gz contents")
        for rel, expected_md5 in md5_entries.items():
            actual_md5 = hashlib.md5((data_dir / rel).read_bytes()).hexdigest()
            if actual_md5 != expected_md5:
                raise ValueError(f"md5sum mismatch for {rel}")

        if (data_dir / "usr/share/doc/slew/copyright").read_bytes() != (root / "LICENSE").read_bytes():
            raise ValueError("Debian copyright file differs from LICENSE")
        if (data_dir / "usr/share/icons/hicolor/scalable/apps/slew.svg").read_bytes() != (
            root / "assets/logo.svg"
        ).read_bytes():
            raise ValueError("Debian icon differs from assets/logo.svg")
        desktop_entry = (data_dir / "usr/share/applications/slew.desktop").read_text(encoding="utf-8")
        for required in ("Exec=/usr/bin/slew %f", "Icon=slew", "StartupWMClass=slew", "MimeType=application/x-slew-project;"):
            if required not in desktop_entry:
                raise ValueError(f"Missing .desktop entry line: {required}")
        mime_xml = (data_dir / "usr/share/mime/packages/slew.xml").read_text(encoding="utf-8")
        if "application/x-slew-project" not in mime_xml or '*.lrs' not in mime_xml:
            raise ValueError("Invalid .lrs MIME XML")

        slew_bin = data_dir / "usr/bin/slew"
        cli_bin = data_dir / "usr/bin/slew-cli"
        share_dir = data_dir / "usr/share/slew"
        runtime = json.loads(subprocess.check_output(
            [slew_bin, "--print-plugin-runtime"], text=True, encoding="utf-8", timeout=15,
        ))
        if runtime != {"abi": 5, "private_disk_cache": True}:
            raise ValueError(f"Unexpected desktop runtime in .deb: {runtime}")
        if runtime != json.loads((share_dir / "desktop-runtime.json").read_bytes()):
            raise ValueError("Packaged desktop-runtime.json differs in .deb")

        def cli(*args):
            return cli_data(cli_bin, *args, cwd=share_dir)

        for module in sorted((share_dir / "plugins").glob("*/*.wasm")):
            manifest = cli("inspect", "catalog", "--wasm", module)
            if manifest["id"] != f"org.slew.{module.stem}":
                raise ValueError(f"Unexpected plugin identity in .deb: {module.name}")
            if plugin_check:
                subprocess.run([plugin_check, module], check=True)
        for project in sorted((share_dir / "examples").rglob("*.lrs")):
            report = cli("inspect", "check", project)
            if not report["ok"]:
                raise ValueError(f".deb example failed inspection: {project}: {report['summary']}")
        run = cli("sim", "run", share_dir / "examples/course/single-cycle.lrs", "--ticks", "1", "--include-state")
        state = run["state"]
        if run["fault"] or run["ticks_advanced"] != 1 or state["fault"] or state["diagnostics"]:
            raise ValueError(f".deb simulation failed: {run}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("--plugin-check", type=Path, help="Native slew-plugin-check executable")
    args = parser.parse_args()
    archive = args.archive.resolve()
    plugin_check = args.plugin_check.resolve() if args.plugin_check else None
    if archive.suffix == ".deb":
        check_deb(archive, plugin_check)
    else:
        check_archive(archive, plugin_check)
