"""Exercise the shipped CLI and examples from a freshly extracted native archive."""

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
    BOARDS,
    LIBRARIES,
    OFFICIAL_MODULES,
    archive_sha256,
    check_locked_plugins,
    check_native_example,
    cli_data,
    example_files,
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
        "README.md", "README.zh-CN.md", "LICENSE",
        "docs/README.md", "docs/desktop.md", "docs/cli.md",
        "docs/python-sdk.md", "docs/plugins.md", "docs/formats.md", "docs/roadmap.md",
    )}
    expected.update(p.relative_to(root) for p in (root / "assets").iterdir()
                    if p.suffix in {".png", ".svg"})
    expected.update(example_files(root))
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


def check_examples(root, package, binary):
    """Verify the full example inventory before rebuilding in this disposable extraction."""
    examples = package / "examples"
    files = example_files(root)
    paths = {package / rel for rel in files}
    expected = paths | {parent for path in paths for parent in path.parents if parent.is_relative_to(examples)}
    actual = set(examples.rglob("*")) | {examples}
    if actual != expected:
        raise ValueError(f"Unexpected or missing example paths {sorted(expected ^ actual)}")
    for rel in files:
        if (package / rel).read_bytes() != (root / rel).read_bytes():
            raise ValueError(f"Packaged example differs from its source {rel}")

    def cli(*args):
        return cli_data(binary, *args, cwd=package)

    for command, filename in (("sdk", "slew.py"), ("stubs", "slew.pyi")):
        exported = subprocess.check_output([binary, "python", command], cwd=package)
        if exported != (root / "crates/slew-cli/python" / filename).read_bytes():
            raise ValueError(f"Packaged Python export differs from {filename}")

    projects = sorted(rel for rel in files if rel.suffix == ".lrs")
    for rel in projects:
        # Force a fresh build so a skipped builder cannot pass a byte comparison.
        (package / rel).unlink()
    result = cli("run", examples / "scripts/build_all.py", "--python", sys.executable,
                 "--timeout", "1800", "--", "--verify")
    if not result["requests_served"] or result["exit_code"]:
        raise ValueError(f"Managed example rebuild failed {result}")
    for rel in projects:
        project = package / rel
        if project.read_bytes() != (root / rel).read_bytes():
            raise ValueError(f"Rebuilt example differs from shipped bytes {rel}")
        plugins = check_native_example(binary, project)
        report = cli("inspect", "check", project)
        if not report["ok"]:
            raise ValueError(f"Packaged project failed inspection {rel} {report['summary']}")
        if project.parent != examples:
            continue
        # The combinational adder has no clock. Check its settled sum before the one-tick deadline.
        until = ["--until", '{"target":"Sum","op":"eq","value":0}'] if project.stem == "adder" else []
        run = cli("sim", "run", project, "--ticks", "1", "--include-state", *until)
        state = run["state"]
        loaded = state["plugins"]
        if (run["fault"] or run["diagnostics"] or run["ticks_advanced"] != (0 if until else 1)
                or state["fault"] or state["diagnostics"] or state["pending_count"]
                or state["limited"] or not state["settled"]
                or {p["id"] for p in loaded} != plugins or any(p["status"] != "loaded" for p in loaded)):
            raise ValueError(f"Packaged simulation failed for {rel}")
        if project.stem == "instruments":
            stopped = cli("sim", "run", project, "--ticks", "20")
            if (plugins or stopped["stop_reason"] != "breakpoint" or stopped["ticks_advanced"] != 2
                    or stopped["fault"] or stopped["diagnostics"]):
                raise ValueError(f"Unexpected instrument panel stop {stopped}")
    print(f"Verified {len(LIBRARIES)} libraries and {len(BOARDS)} runnable boards, "
          f"{len(projects)} byte-identical rebuilds")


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
        binary = package / ("slew-cli.exe" if os.name == "nt" else "slew-cli")
        check_plugins(package, binary, plugin_check, locked)
        check_examples(root, package, binary)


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

        check_plugins(share_dir, cli_bin, plugin_check, locked, data_root=data_dir)
        check_examples(root, share_dir, cli_bin)


class ExampleTests(unittest.TestCase):
    @patch("package.cli_data")
    def test_portable_hints_are_required_for_boards_and_libraries(self, inspect):
        with tempfile.TemporaryDirectory() as tmp:
            board = Path(tmp) / "single-cycle.lrs"
            library = board.parent / "library/course-core.lrs"
            library.parent.mkdir()
            library.write_bytes(b"library")
            source = {"plugin": "org.slew.course", "path": "../plugins/course/course.wasm", "fallback": ""}
            link = {"id": "course-core", "path": "library/course-core.lrs", "fallback": "",
                    "content_sha256": hashlib.sha256(library.read_bytes()).hexdigest()}
            inspect.return_value = {"plugin_sources": [source], "circuit_libraries": [link]}
            check_native_example("cli", board)
            for dependency in (source, link):
                for field in ("path", "fallback"):
                    with (
                        self.subTest(dependency=dependency, field=field),
                        patch.dict(dependency, {field: "/tmp/local"}),
                        self.assertRaises(ValueError),
                    ):
                        check_native_example("cli", board)
            inspect.return_value = {"plugin_sources": [source]}
            with self.assertRaises(ValueError):
                check_native_example("cli", library)
            source["path"] = "../../plugins/course/course.wasm"
            check_native_example("cli", library)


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
