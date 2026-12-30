"""Package a native desktop build and the matching bundled Wasm plugins."""

import argparse
import gzip
import hashlib
import io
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
OFFICIAL_MODULES = (
    "course", "display", "input", "lumen-io", "ttl", "ttl-combinational", "ttl-sequential",
)
SINGLE_CYCLE = ("single-cycle", "instruction-coverage", "single-interrupt", "nested-interrupt")
PIPELINES = (
    "ideal-pipeline", "bubble-pipeline", "redirect-pipeline", "dynamic-branch-prediction",
    "pipeline-interrupt", "pipeline-interrupt-benchmark",
)
GAMES = ("game", "ping-pong")
BOARDS = ("adder", "counter", "instruments", "register-file", "lumen_soc", *GAMES, *SINGLE_CYCLE, *PIPELINES)
LIBRARIES = ("course-core", "course-pipeline", "g16-core")


def example_files(root):
    """Collect only published source material and native circuit documents."""
    examples = root / "examples"
    files = {examples / "README.md"}
    for folder, names in ((examples, BOARDS), (examples / "library", LIBRARIES)):
        expected = {folder / f"{name}.lrs" for name in names}
        actual = set(folder.glob("*.lrs"))
        if expected != actual:
            raise ValueError(f"Unexpected or missing native examples {sorted(expected ^ actual)}")
        files.update(expected)
    assets = examples / "assets"
    files.update((assets / "lumenos.hex", assets / "bringup.hex", assets / "course/manifest.json"))
    files.update(assets / "course" / f"{name}.hex" for name in (*SINGLE_CYCLE, *PIPELINES))
    for name in ("snake", "ping-pong", "cpu-demo"):
        for ext in ("asm", "hex"):
            files.add(assets / f"{name}.{ext}")
    files.update(p for p in assets.rglob("*") if p.is_file())
    files.update((examples / "scripts").glob("*.py"))
    return {file.relative_to(root) for file in files}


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


def archive_sha256(stream):
    """Hash a binary archive without reading the entire package into memory."""
    digest = hashlib.sha256()
    while block := stream.read(1024 * 1024):
        digest.update(block)
    return digest.hexdigest()


def cli_data(binary, *args, cwd=None, timeout=None):
    """Require a successful Protocol 2 envelope before using a packaged CLI result."""
    result = subprocess.run(
        [binary, *args], check=False, cwd=cwd, timeout=timeout, stdin=subprocess.DEVNULL, capture_output=True,
    )
    if result.returncode or not result.stdout:
        raise ValueError(f"CLI failed for {args}: {result.stdout or result.stderr}")
    reply = json.loads(result.stdout)
    version = reply.get("protocol")
    if type(version) is not int or version != 2 or reply.get("ok") is not True:
        raise ValueError(f"Expected Protocol 2 success for {args}: {reply}")
    return reply["data"]


def read_plugins_lock(path):
    """Read the reviewed release selection independently of the packaged CLI."""
    def unique(pairs):
        obj = dict(pairs)
        if len(obj) != len(pairs):
            raise ValueError("Duplicate field in plugin lock")
        return obj

    def matches(value, pattern):
        return isinstance(value, str) and re.fullmatch(pattern, value)

    limit = 1024 * 1024
    with path.open("rb") as stream:
        raw = stream.read(limit + 1)
    if len(raw) > limit:
        raise ValueError("Plugin lock exceeds 1 MiB")
    lock = json.loads(raw.decode("utf-8"), object_pairs_hook=unique)
    if (not isinstance(lock, dict) or set(lock) != {"schema", "repository", "tag", "entries"}
            or type(lock["schema"]) is not int or lock["schema"] != 1
            or lock["repository"] != "Zebraine/slew-plugins"
            or not matches(lock["tag"], r"[A-Za-z0-9._-]{1,128}")
            or lock["tag"].lower() in {".", "..", "latest"}
            or not isinstance(lock["entries"], list) or len(lock["entries"]) != len(OFFICIAL_MODULES)):
        raise ValueError("Expected a schema-1 lock for seven official modules at a concrete tag")
    prefix = f"https://github.com/{lock['repository']}/releases/download/{lock['tag']}/"
    fields = {"name", "id", "version", "abi", "target_path", "url", "sha256", "size"}
    entries = {}
    identities = set()
    for name, item in zip(OFFICIAL_MODULES, lock["entries"], strict=True):
        if (not isinstance(item, dict) or set(item) != fields or item["name"] != name
                or item["target_path"] != f"plugins/{name}/{name}.wasm"
                or type(item["size"]) is not int or not 1 <= item["size"] <= 4 * 1024 * 1024
                or type(item["abi"]) is not int or item["abi"] != 5
                or not matches(item["sha256"], r"[0-9a-f]{64}")
                or not all(matches(item[key], r"[A-Za-z0-9._-]{1,128}") for key in ("id", "version"))
                or (item["id"], item["version"]) in identities
                or not isinstance(item["url"], str) or not item["url"].startswith(prefix)):
            raise ValueError(f"Invalid lock entry for {name}")
        asset = item["url"][len(prefix):]
        if (len(asset) > 128 or not matches(asset, r"[A-Za-z0-9][A-Za-z0-9._-]*\.wasm")
                or matches(asset.split(".")[0].upper(), r"CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9]")):
            raise ValueError(f"Invalid release asset for {name}")
        identities.add((item["id"], item["version"]))
        entries[name] = item
    return entries


def check_locked_plugins(root, cli, entries, *, data_root=None):
    """Verify the actual archive tree, including any stray Wasm outside plugins/."""
    expected = {root / entry["target_path"] for entry in entries.values()}
    actual = {p for p in (data_root or root).rglob("*") if p.suffix.lower() == ".wasm"}
    if expected != actual:
        raise ValueError(f"Unexpected or missing locked modules: {sorted(actual ^ expected)}")
    catalogs = {}
    for name, entry in entries.items():
        module = root / entry["target_path"]
        if module.is_symlink() or not module.is_file() or module.stat().st_size != entry["size"]:
            raise ValueError(f"Locked module type or size mismatch: {name}")
        with module.open("rb") as stream:
            if archive_sha256(stream) != entry["sha256"]:
                raise ValueError(f"Locked module SHA-256 mismatch: {name}")
        manifest = cli_data(cli, "inspect", "catalog", "--wasm", module, cwd=root, timeout=60)
        if (type(manifest.get("abi")) is not int
                or any(manifest.get(k) != entry[k] for k in ("abi", "id", "version"))):
            raise ValueError(f"Locked catalog identity mismatch: {name}")
        catalogs[module] = manifest
    return catalogs


def check_native_example(cli, circuit):
    """Check exact dependency identities and project-relative hints using the native codec."""
    project = cli_data(cli, "inspect", "file", circuit)
    name = circuit.stem
    prefix = "../.." if name in LIBRARIES else ".."
    plugins = ()
    libraries = ()
    if name in (*GAMES, "g16-core"):
        plugins = ("input", "display")
        if name in GAMES:
            libraries = ("g16-core",)
    elif name == "lumen_soc":
        plugins = ("lumen-io",)
    elif name in (*SINGLE_CYCLE, *PIPELINES, "register-file", "course-core"):
        plugins = ("course",)
        if name in SINGLE_CYCLE:
            libraries = ("course-core",)
        elif name in PIPELINES:
            libraries = ("course-core", "course-pipeline")
    sources = project["plugin_sources"]
    expected = [(f"org.slew.{p}", f"{prefix}/plugins/{p}/{p}.wasm", "") for p in plugins]
    if sorted((s["plugin"], s["path"], s["fallback"]) for s in sources) != sorted(expected):
        raise ValueError(f"Non-portable or missing plugin dependency in {circuit.name}")
    links = project.get("circuit_libraries", [])
    expected = [(lib, f"library/{lib}.lrs", "") for lib in libraries]
    if sorted((s["id"], s["path"], s["fallback"]) for s in links) != sorted(expected):
        raise ValueError(f"Non-portable or missing circuit dependency in {circuit.name}")
    for lib in links:
        if hashlib.sha256((circuit.parent / lib["path"]).read_bytes()).hexdigest() != lib["content_sha256"]:
            raise ValueError(f"Stale circuit snapshot in {circuit.name}")
    return {s["plugin"] for s in sources}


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


DESKTOP_ENTRY = """[Desktop Entry]
Type=Application
Name=Slew
GenericName=Digital Logic Simulator
Comment=Cleanroom digital logic editor and simulator
Exec=/usr/bin/slew %f
Icon=slew
Terminal=false
Categories=Education;Electronics;Science;Engineering;
MimeType=application/x-slew-project;
StartupWMClass=slew
"""

MIME_XML = """<?xml version="1.0" encoding="UTF-8"?>
<mime-info xmlns="http://www.freedesktop.org/standards/shared-mime-info">
  <mime-type type="application/x-slew-project">
    <comment>Slew digital logic project</comment>
    <magic priority="60">
      <match type="string" offset="0" value="LRS\\0"/>
    </magic>
    <glob pattern="*.lrs"/>
  </mime-type>
</mime-info>
"""


def write_tar_gz_bytes(root):
    """Create a deterministic tar.gz with ./ root-relative paths and zeroed metadata."""
    buf = io.BytesIO()
    with (
        gzip.GzipFile(filename="", mode="wb", fileobj=buf, compresslevel=9, mtime=0) as gz,
        tarfile.open(fileobj=gz, mode="w", format=tarfile.GNU_FORMAT) as tar,
    ):
        root_info = tarfile.TarInfo("./")
        root_info.type = tarfile.DIRTYPE
        root_info.mode = 0o755
        root_info.mtime = 0
        root_info.uid = root_info.gid = 0
        root_info.uname = root_info.gname = ""
        tar.addfile(root_info)
        for path in sorted(root.rglob("*")):
            rel = path.relative_to(root).as_posix()
            arcname = f"./{rel}/" if path.is_dir() else f"./{rel}"
            info = tarfile.TarInfo(arcname)
            info.mtime = 0
            info.uid = info.gid = 0
            info.uname = info.gname = ""
            if path.is_dir():
                info.type = tarfile.DIRTYPE
                info.mode = 0o755
                tar.addfile(info)
            else:
                data = path.read_bytes()
                info.type = tarfile.REGTYPE
                info.size = len(data)
                info.mode = 0o755 if (path.stat().st_mode & 0o111) else 0o644
                tar.addfile(info, io.BytesIO(data))
    return buf.getvalue()


def ar_member(name, payload):
    if len(name) > 16:
        raise ValueError(f"ar member name too long: {name}")
    header = (
        f"{name:<16}{0:<12}{0:<6}{0:<6}{'100644':<8}{len(payload):<10}`\n"
    ).encode("ascii")
    assert len(header) == 60
    pad = b"\n" if len(payload) % 2 else b""
    return header + payload + pad


def write_deb(staging, destination, release, locked=None):
    """Build a reproducible Debian amd64 package (deb 2.0 ar archive) from staged Linux files."""
    with tempfile.TemporaryDirectory(prefix="slew-deb-") as tmp:
        tmp_path = Path(tmp)
        data_root = tmp_path / "data"
        usr_bin = data_root / "usr/bin"
        usr_share = data_root / "usr/share/slew"
        usr_doc = data_root / "usr/share/doc/slew"
        usr_apps = data_root / "usr/share/applications"
        usr_icons = data_root / "usr/share/icons/hicolor/scalable/apps"
        usr_mime = data_root / "usr/share/mime/packages"
        for d in (usr_bin, usr_share, usr_doc, usr_apps, usr_icons, usr_mime):
            d.mkdir(parents=True)

        for prog in ("slew", "slew-cli"):
            dst = usr_bin / prog
            shutil.copyfile(staging / prog, dst)
            dst.chmod(0o755)

        shutil.copyfile(staging / "desktop-runtime.json", usr_share / "desktop-runtime.json")
        shutil.copytree(staging / "plugins", usr_share / "plugins")
        shutil.copytree(staging / "examples", usr_share / "examples")

        shutil.copyfile(staging / "LICENSE", usr_doc / "copyright")
        for doc in ("README.md", "README.zh-CN.md"):
            shutil.copyfile(staging / doc, usr_doc / doc)
        shutil.copytree(staging / "docs", usr_doc / "docs")
        shutil.copytree(staging / "assets", usr_doc / "assets")

        (usr_apps / "slew.desktop").write_text(DESKTOP_ENTRY, encoding="utf-8")
        shutil.copyfile(staging / "assets/logo.svg", usr_icons / "slew.svg")
        (usr_mime / "slew.xml").write_text(MIME_XML, encoding="utf-8")

        if locked is not None:
            check_locked_plugins(usr_share, usr_bin / "slew-cli", locked, data_root=data_root)

        md5_lines = []
        total_bytes = 0
        for path in sorted(data_root.rglob("*")):
            if path.is_file():
                data = path.read_bytes()
                total_bytes += len(data)
                rel = path.relative_to(data_root).as_posix()
                md5_lines.append(f"{hashlib.md5(data).hexdigest()}  {rel}\n")
        installed_kib = (total_bytes + 1023) // 1024

        control_root = tmp_path / "control"
        control_root.mkdir()
        control_text = (
            f"Package: slew\n"
            f"Version: {release}\n"
            f"Section: electronics\n"
            f"Priority: optional\n"
            f"Architecture: amd64\n"
            f"Installed-Size: {installed_kib}\n"
            f"Maintainer: Slew contributors <https://github.com/Zebraine/slew>\n"
            f"Homepage: https://github.com/Zebraine/slew\n"
            f"Depends: libc6 (>= 2.39), libasound2t64 | libasound2, libfontconfig1, "
            f"libvulkan1, libwayland-client0, libx11-6, libxcb1, libxkbcommon0, libxkbcommon-x11-0\n"
            f"Recommends: fonts-noto-core, fonts-noto-mono, fonts-noto-cjk, mesa-vulkan-drivers\n"
            f"Description: Cleanroom digital logic editor and simulator\n"
            f" Slew pairs a native Rune desktop workbench with a scriptable headless CLI\n"
            f" (slew-cli) and sandboxed Wasmtime ABI 5 hardware plugins.\n"
            f" .\n"
            f" Built on Ubuntu 24.04 for glibc 2.39+ systems (Ubuntu 24.04+, Debian 13+).\n"
        )
        (control_root / "control").write_text(control_text, encoding="utf-8")
        (control_root / "md5sums").write_text("".join(md5_lines), encoding="utf-8")

        control_tar = write_tar_gz_bytes(control_root)
        data_tar = write_tar_gz_bytes(data_root)
        deb_path = destination / f"slew_{release}_amd64.deb"
        with deb_path.open("wb") as out:
            out.write(b"!<arch>\n")
            out.write(ar_member("debian-binary", b"2.0\n"))
            out.write(ar_member("control.tar.gz", control_tar))
            out.write(ar_member("data.tar.gz", data_tar))
        with deb_path.open("rb") as built:
            digest = archive_sha256(built)
        deb_path.with_name(deb_path.name + ".sha256").write_text(
            f"{digest}  {deb_path.name}\n", encoding="utf-8"
        )
        print(deb_path)


def desktop_runtime(executable, target):
    info = json.loads(subprocess.check_output(
        [executable, "--print-plugin-runtime"], text=True, encoding="utf-8", timeout=15,
    ))
    required = {"abi": 5, "private_disk_cache": target == TARGETS[0]}
    if info != required:
        raise ValueError(f"Unexpected desktop plugin runtime: {info}")
    return info


def package(target, plugins, profile="release", plugins_lock=None):
    release = version()
    locked = read_plugins_lock(plugins_lock) if plugins_lock is not None else None
    if locked is not None and not plugins:
        plugins = {name: plugins_lock.parent / entry["target_path"] for name, entry in locked.items()}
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
    if set(plugins) != set(OFFICIAL_MODULES):
        raise ValueError("Provide the course, ttl, ttl-combinational, ttl-sequential, input, display and lumen-io plugins")
    if locked is None:
        for plugin, module in plugins.items():
            source = ROOT / "plugins" / plugin / f"{plugin}.wasm"
            if module.read_bytes() != source.read_bytes():
                raise ValueError(f"Built module differs from committed bytes: {plugin}")
            cli_data(cli_executable, "inspect", "catalog", "--wasm", module.resolve(), timeout=60)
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
        files = sorted(example_files(ROOT))
        for rel in files:
            (staging / rel).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / rel, staging / rel)
        for rel in files:
            if rel.suffix == ".lrs":
                check_native_example(cli_executable, staging / rel)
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
        if locked is not None:
            check_locked_plugins(staging, cli_output, locked)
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
            digest = archive_sha256(built)
        archive.with_name(archive.name + ".sha256").write_text(
            f"{digest}  {archive.name}\n", encoding="utf-8"
        )
        print(archive)
        if target == TARGETS[0]:
            write_deb(staging, destination, release, locked)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target", nargs="?", choices=TARGETS)
    parser.add_argument("--profile", choices=("release", "dist"), default="release")
    parser.add_argument("--plugin", action="append", metavar="NAME=PATH")
    parser.add_argument("--plugins-lock", type=Path, metavar="FILE",
                        help="Verify a release lock and use its sibling plugin tree unless --plugin is supplied")
    parser.add_argument("--version", action="store_true")
    parser.add_argument("--matrix", action="store_true")
    parser.add_argument("--macos-runner", default="macos-latest")
    args = parser.parse_args()
    if args.version:
        print(version())
    elif args.matrix:
        matrix = build_matrix(version(), args.macos_runner)
        print("matrix=" + json.dumps(matrix, separators=(",", ":")))
        # Linux x86-64 emits both .tar.gz and .deb packages.
        linux_deb = sum(1 for item in matrix["include"] if item["target"] == TARGETS[0])
        print("package_count=" + str(len(matrix["include"]) + linux_deb))
    elif args.target and (args.plugin or args.plugins_lock):
        plugins = {}
        for item in args.plugin or []:
            name, separator, path = item.partition("=")
            if not separator or not path or name in plugins:
                parser.error("Use distinct --plugin NAME=PATH entries")
            plugins[name] = Path(path)
        package(args.target, plugins, args.profile, args.plugins_lock)
    else:
        parser.error("Provide a build target and --plugin or --plugins-lock, or use --version")
