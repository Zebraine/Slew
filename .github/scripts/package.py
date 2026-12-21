"""Package a native desktop build and the matching bundled Wasm plugins."""

import argparse
import gzip
import hashlib
import json
import os
import plistlib
import re
import shutil
import subprocess
import tarfile
import tempfile
import tomllib
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
TARGETS = (
    "x86_64-unknown-linux-gnu",
    "x86_64-pc-windows-msvc",
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
)
CLI_EXAMPLES = ("counter", "adder", "register-file")
PIPELINE_FILES = ("README.md", "pipeline-interrupt.lrs", "build_pipeline_interrupt.py")
LUMEN_FILES = (
    "README.md", "lumen_soc.lrs", "lumenos.hex", "bringup.hex",
    "build_lumen_soc.py", "verify_lumenos.py",
)


def build_matrix(release, macos_runner="macos-latest"):
    platforms = [
        ("ubuntu-24.04", TARGETS[0]),
        ("windows-2025", TARGETS[1]),
        (macos_runner, TARGETS[2]),
    ]
    # Intel macOS is retained only for this first release.
    if release == "0.1.0":
        platforms.append(("macos-15-intel", TARGETS[3]))
    return {"include": [{"os": os, "target": target} for os, target in platforms]}


def version():
    with (ROOT / "Cargo.toml").open("rb") as manifest:
        value = tomllib.load(manifest)["workspace"]["package"]["version"]
    if not re.fullmatch(r"\d+\.\d+\.\d+", value):
        raise ValueError("Release packaging requires a stable semantic version")
    ref = os.environ.get("GITHUB_REF", "")
    if ref.startswith("refs/tags/") and ref != f"refs/tags/v{value}":
        raise ValueError("Release tag does not match the workspace version")
    return value


def check_plugin_paths(dependencies, plugin_paths, circuit):
    for source in dependencies:
        if source["path"] not in plugin_paths or source.get("fallback"):
            raise ValueError(f"Non-portable plugin dependency: {circuit.name}")


def check_native_example(cli, circuit, plugin_paths):
    # Use the same native codec as the desktop before accepting the packaged bytes.
    result = subprocess.run(
        [cli, "inspect", "file", circuit],
        check=False, input="", capture_output=True, text=True, encoding="utf-8",
    )
    if result.returncode:
        raise ValueError(f"Cannot open {circuit.name}: {result.stdout or result.stderr}")
    project = json.loads(result.stdout)["data"]
    dependencies = project["plugin_sources"]
    if not dependencies and circuit.parent.name != "cli":
        raise ValueError(f"Missing plugin dependency: {circuit.name}")
    check_plugin_paths(dependencies, plugin_paths, circuit)


def archive_member(info):
    """Store portable metadata, retaining execute permission for the two programs."""
    info.uid = info.gid = info.mtime = 0
    info.uname = info.gname = ""
    program = Path(info.name).name in {"slew", "slew-cli"}
    info.mode = 0o755 if info.isdir() or program else 0o644
    return info


def write_zip(staging, archive):
    with zipfile.ZipFile(archive, "w") as bundle:
        for file in sorted(staging.rglob("*")):
            if file.is_file():
                # ZipInfo defaults to the ZIP epoch, independent of the staging file's mtime.
                entry = zipfile.ZipInfo(file.relative_to(staging.parent).as_posix())
                entry.compress_type = zipfile.ZIP_DEFLATED
                entry.create_system = 0
                entry.external_attr = 0x20  # Windows archive bit
                with file.open("rb") as source, bundle.open(entry, "w") as target:
                    shutil.copyfileobj(source, target)


def desktop_runtime(executable, target):
    info = json.loads(subprocess.check_output(
        [executable, "--print-plugin-runtime"], text=True, encoding="utf-8", timeout=15,
    ))
    required = {"abi": 5, "private_disk_cache": target == TARGETS[0]}
    if info != required:
        raise ValueError(f"Unexpected desktop plugin runtime: {info}")
    return info


def package(target, plugins, profile="release"):
    release = version()
    windows = "windows" in target
    macos = "apple" in target
    binary = "slew.exe" if windows else "slew"
    cli_binary = "slew-cli.exe" if windows else "slew-cli"
    build = ROOT / "target" / target / profile
    executable = build / binary
    cli_executable = build / cli_binary
    if not executable.is_file():
        raise FileNotFoundError(executable)
    if not cli_executable.is_file():
        raise FileNotFoundError(cli_executable)
    if set(plugins) != {"course", "ttl", "ttl-combinational", "ttl-sequential", "input", "display", "lumen-io"}:
        raise ValueError("Provide the course, ttl, ttl-combinational, ttl-sequential, input, display and lumen-io plugins")
    for plugin, module in plugins.items():
        source = ROOT / "plugins" / plugin / f"{plugin}.wasm"
        if module.read_bytes() != source.read_bytes():
            raise ValueError(f"Built module differs from committed bytes: {plugin}")
        # The isolated CLI performs the same ABI and manifest validation as the desktop.
        subprocess.run([cli_executable, "inspect", "catalog", "--wasm", module.resolve()],
                       check=True, stdout=subprocess.DEVNULL, timeout=60)
    name = f"slew-v{release}-{target}"
    destination = ROOT / "dist"
    destination.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="slew-package-") as temporary:
        staging = Path(temporary) / name
        staging.mkdir()
        (staging / "desktop-runtime.json").write_text(
            json.dumps(desktop_runtime(executable, target), indent=2) + "\n", encoding="utf-8",
        )
        (staging / "docs").mkdir()
        for document in (
            "README.md", "README.zh-CN.md", "LICENSE",
            "docs/README.md", "docs/desktop.md", "docs/cli.md",
            "docs/python-sdk.md", "docs/plugins.md", "docs/formats.md", "docs/roadmap.md",
        ):
            shutil.copyfile(ROOT / document, staging / document)
        shutil.copytree(ROOT / "assets", staging / "assets")
        plugin_paths = {f"../../plugins/{name}/{name}.wasm" for name in plugins}
        for group in ("course", "game", "cli"):
            examples = staging / "examples" / group
            examples.mkdir(parents=True)
            source_dir = ROOT / "examples" / group
            if group == "cli":
                circuits = [source_dir / f"{stem}.lrs" for stem in CLI_EXAMPLES]
            else:
                circuits = sorted(source_dir.glob("*.lrs"))
            if not circuits:
                raise ValueError(f"No {group} examples found")
            for circuit in circuits:
                destination_file = examples / circuit.name
                shutil.copyfile(circuit, destination_file)
                check_native_example(cli_executable, destination_file, plugin_paths)
            if group == "cli":
                for filename in ("README.md", "build_showcase.py", "showcase_sdk.py"):
                    shutil.copyfile(source_dir / filename, examples / filename)
                lumen = examples / "lumenOS"
                lumen.mkdir()
                for filename in LUMEN_FILES:
                    shutil.copyfile(source_dir / "lumenOS" / filename, lumen / filename)
                check_native_example(
                    cli_executable, lumen / "lumen_soc.lrs", {"../../../plugins/lumen-io/lumen-io.wasm"},
                )
                pipeline = examples / "pipeline-interrupt"
                pipeline.mkdir()
                for filename in PIPELINE_FILES:
                    shutil.copyfile(source_dir / "pipeline-interrupt" / filename, pipeline / filename)
                check_native_example(
                    cli_executable, pipeline / "pipeline-interrupt.lrs", {"../../../plugins/course/course.wasm"},
                )
            if group == "game":
                sources = sorted((ROOT / "examples" / group).glob("*.asm"))
                images = sorted((ROOT / "examples" / group).glob("*.hex"))
                if not sources or {s.stem for s in sources} != {s.stem for s in images}:
                    raise ValueError("Game programs require matching .asm and .hex files")
                for program in sources + images:
                    shutil.copyfile(program, examples / program.name)
        for plugin_name, module in plugins.items():
            directory = staging / "plugins" / plugin_name
            directory.mkdir(parents=True)
            shutil.copyfile(module, directory / f"{plugin_name}.wasm")
        if macos:
            contents = staging / "Slew.app" / "Contents"
            (contents / "MacOS").mkdir(parents=True)
            output = contents / "MacOS" / binary
            with (contents / "Info.plist").open("wb") as plist:
                plistlib.dump({
                    "CFBundleExecutable": binary,
                    "CFBundleIdentifier": "org.slew.desktop",
                    "CFBundleName": "Slew",
                    "CFBundlePackageType": "APPL",
                    "CFBundleShortVersionString": release,
                    "CFBundleVersion": release,
                    "LSMinimumSystemVersion": "15.0",
                    "NSHighResolutionCapable": True,
                }, plist)
        else:
            output = staging / binary
        shutil.copyfile(executable, output)
        output.chmod(0o755)
        cli_output = staging / cli_binary
        shutil.copyfile(cli_executable, cli_output)
        cli_output.chmod(0o755)
        if windows:
            archive = destination / f"{name}.zip"
            write_zip(staging, archive)
        else:
            archive = destination / f"{name}.tar.gz"
            with archive.open("wb") as raw, gzip.GzipFile(
                filename="", mode="wb", fileobj=raw, compresslevel=9, mtime=0
            ) as compressed, tarfile.open(fileobj=compressed, mode="w") as bundle:
                bundle.add(staging, arcname=name, filter=archive_member)
        with archive.open("rb") as built:
            digest = hashlib.file_digest(built, "sha256").hexdigest()
        archive.with_name(archive.name + ".sha256").write_text(
            f"{digest}  {archive.name}\n", encoding="utf-8"
        )
        print(archive)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target", nargs="?", choices=TARGETS)
    parser.add_argument("--profile", choices=("release", "dist"), default="release")
    parser.add_argument("--plugin", action="append", metavar="NAME=PATH")
    parser.add_argument("--version", action="store_true")
    parser.add_argument("--matrix", action="store_true")
    parser.add_argument("--macos-runner", default="macos-latest")
    args = parser.parse_args()
    if args.version:
        print(version())
    elif args.matrix:
        matrix = build_matrix(version(), args.macos_runner)
        print("matrix=" + json.dumps(matrix, separators=(",", ":")))
        print("package_count=" + str(len(matrix["include"])))
    elif args.target and args.plugin:
        plugins = {}
        for item in args.plugin:
            name, separator, path = item.partition("=")
            if not separator or not path or name in plugins:
                parser.error("Use distinct --plugin NAME=PATH entries")
            plugins[name] = Path(path)
        package(args.target, plugins, args.profile)
    else:
        parser.error("Provide a build target and --plugin, or use --version")
