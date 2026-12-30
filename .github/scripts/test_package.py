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
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

from package import (
    OFFICIAL_MODULES,
    archive_sha256,
    check_locked_plugins,
    cli_data,
    read_plugins_lock,
)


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


def check_inventory(root, package, locked=None):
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
    for plugin in OFFICIAL_MODULES:
        module = Path("plugins") / plugin / f"{plugin}.wasm"
        expected.add(module)
        if locked is None and (package / module).read_bytes() != (root / module).read_bytes():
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


def check_plugins(root, binary, plugin_check, locked, *, data_root=None):
    if locked is not None:
        catalogs = check_locked_plugins(root, binary, locked, data_root=data_root)
    else:
        catalogs = {
            module: cli_data(binary, "inspect", "catalog", "--wasm", module, cwd=root)
            for module in sorted((root / "plugins").glob("*/*.wasm"))
        }
    for module, manifest in catalogs.items():
        if manifest["id"] != f"org.slew.{module.stem}":
            raise ValueError(f"Unexpected plugin identity in {module.name}")
        if plugin_check:
            subprocess.run([plugin_check, module], check=True)


def check_archive(archive, plugin_check=None, locked=None):
    root = Path(__file__).resolve().parents[2]
    check_archive_metadata(archive)
    with tempfile.TemporaryDirectory(prefix="slew-package-test-") as tmp:
        shutil.unpack_archive(archive, tmp)
        package, = Path(tmp).iterdir()
        suffix = ".zip" if os.name == "nt" else ".tar.gz"
        if not package.name.startswith("slew-v") or archive.name != package.name + suffix:
            raise ValueError(f"Unexpected package name: {archive.name}")
        check_inventory(root, package, locked)
        examples = package / "examples/cli"

        binary = package / ("slew-cli.exe" if os.name == "nt" else "slew-cli")
        check_plugins(package, binary, plugin_check, locked)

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
            if project.read_bytes() != (root / project.relative_to(package)).read_bytes():
                raise ValueError(f"Rebuilt circuit differs from the shipped project: {project.name}")
            rebuilt = cli("inspect", "file", project)
            source, = rebuilt["plugin_sources"]
            if source["path"] != f"../../../plugins/{plugin}/{plugin}.wasm" or source["fallback"] != "":
                raise ValueError(f"Non-portable dependency in {project.name}")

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


def check_deb(archive, plugin_check=None, locked=None):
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

        check_plugins(share_dir, cli_bin, plugin_check, locked, data_root=data_dir)
        for project in sorted((share_dir / "examples").rglob("*.lrs")):
            report = cli("inspect", "check", project)
            if not report["ok"]:
                raise ValueError(f".deb example failed inspection: {project}: {report['summary']}")
        run = cli("sim", "run", share_dir / "examples/course/single-cycle.lrs", "--ticks", "1", "--include-state")
        state = run["state"]
        if run["fault"] or run["ticks_advanced"] != 1 or state["fault"] or state["diagnostics"]:
            raise ValueError(f".deb simulation failed: {run}")


class PluginLockTests(unittest.TestCase):
    """Exercise the shared lock checks without a host build or official binaries."""

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.path = self.root / "plugins.lock.json"
        self.entries = []
        for name in OFFICIAL_MODULES:
            target = f"plugins/{name}/{name}.wasm"
            data = name.encode()
            (self.root / target).parent.mkdir(parents=True)
            (self.root / target).write_bytes(data)
            self.entries.append({
                "name": name, "id": f"org.slew.{name}", "version": "1", "abi": 5,
                "target_path": target, "size": len(data), "sha256": hashlib.sha256(data).hexdigest(),
                "url": f"https://github.com/Zebraine/slew-plugins/releases/download/v1/{name}.wasm",
            })
        self.doc = {"schema": 1, "repository": "Zebraine/slew-plugins", "tag": "v1", "entries": self.entries}
        self.path.write_text(json.dumps(self.doc), encoding="utf-8")

    def test_strict_release_selection(self):
        self.assertEqual(tuple(read_plugins_lock(self.path)), OFFICIAL_MODULES)
        for key, value in (("schema", True), ("repository", "other/plugins"), ("tag", "latest"),
                           ("entries", self.entries[:-1]), ("entries", self.entries[::-1])):
            self.path.write_text(json.dumps({**self.doc, key: value}), encoding="utf-8")
            with self.subTest(key=key), self.assertRaises(ValueError):
                read_plugins_lock(self.path)
        for key, value in (("target_path", "../course.wasm"), ("size", False), ("abi", 6),
                           ("sha256", "F" * 64), ("url", "https://example.com/other.wasm")):
            entries = [{**self.entries[0], key: value}, *self.entries[1:]]
            self.path.write_text(json.dumps({**self.doc, "entries": entries}), encoding="utf-8")
            with self.subTest(key=key), self.assertRaises(ValueError):
                read_plugins_lock(self.path)
        raw = json.dumps(self.doc).replace('"schema": 1', '"schema": 1, "schema": 1')
        self.path.write_text(raw, encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "Duplicate field"):
            read_plugins_lock(self.path)

    @patch("package.cli_data")
    def test_extracted_inventory_bytes_and_identity(self, catalog):
        locked = read_plugins_lock(self.path)
        catalog.side_effect = lambda *args, **kwargs: locked[args[-1].stem]
        check_plugins(self.root, "cli", None, locked)
        self.assertEqual(catalog.call_count, 7)
        extra = self.root / "stray.WASM"
        extra.touch()
        with self.assertRaisesRegex(ValueError, "Unexpected"):
            check_plugins(self.root, "cli", None, locked)
        extra.unlink()
        module = self.root / self.entries[0]["target_path"]
        module.write_bytes(b"")
        with self.assertRaisesRegex(ValueError, "size"):
            check_plugins(self.root, "cli", None, locked)
        module.write_bytes(b"COURSE")
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            check_plugins(self.root, "cli", None, locked)
        module.write_bytes(b"course")
        catalog.side_effect = None
        for key, value in (("id", "other"), ("abi", 4), ("version", "2")):
            catalog.return_value = {**self.entries[0], key: value}
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, "identity"):
                check_plugins(self.root, "cli", None, locked)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("--plugin-check", type=Path, help="Native slew-plugin-check executable")
    parser.add_argument("--plugins-lock", type=Path, metavar="FILE",
                        help="Check extracted modules against a reviewed release lock")
    args = parser.parse_args()
    archive = args.archive.resolve()
    plugin_check = args.plugin_check.resolve() if args.plugin_check else None
    locked = read_plugins_lock(args.plugins_lock) if args.plugins_lock is not None else None
    if archive.suffix == ".deb":
        check_deb(archive, plugin_check, locked)
    else:
        check_archive(archive, plugin_check, locked)
