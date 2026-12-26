#!/usr/bin/env python3
"""Builds the release programs for one target and packs them into target/dist.

usage: package.py TARGET-TRIPLE

  x86_64-unknown-linux-gnu   i7mesh-<version>-linux-x64.tar.gz
  x86_64-pc-windows-msvc     i7mesh-<version>-windows-x64.zip, on Windows; this is what is released
  x86_64-pc-windows-gnu      the same name, cross-compiled on Linux with mingw-w64, to try things out

I7MESH_BUILD=<number> makes the version 0.1.<number>, as the release workflow does. Without it this is a
development build, which never replaces itself. The names of the packages, of the folder in them and of the
files are what the updater of older versions expects (crates/mesh-update/src/release.rs and archive.rs).
"""

import io
import os
import shutil
import subprocess
import sys
import tarfile
import tomllib
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PLATFORMS = {
    "x86_64-unknown-linux-gnu": "linux-x64",
    "x86_64-pc-windows-msvc": "windows-x64",
    "x86_64-pc-windows-gnu": "windows-x64",
}
# Only in debug builds: it lets a test choose the server that updates come from.
FORBIDDEN = b"I7MESH_TEST_RELEASE_PORT"

README = """i7mesh {version} (development preview), {system}

Run {program}. No installer and no other files are needed{needs}.
Open sample-plates.i7mesh with File > Open.
Settings are kept in {settings}.
{trouble}
Updates: Help > Check for Updates. The check at the start can be turned off in Window > Preferences >
Interface. An update replaces the programs in this folder, so it needs the right to write here.

Claude Code (optional): claude mcp add i7mesh -- {mcp}

Exports are +Y up unless Preferences > Export says Z. THIRD-PARTY.txt has the licenses of the libraries
in the programs.{signed}
"""


def version() -> str:
    whole = tomllib.loads((ROOT / "Cargo.toml").read_text("utf-8"))["workspace"]["package"]["version"]
    build = os.environ.get("I7MESH_BUILD")
    return f"{whole.rsplit('.', 1)[0]}.{build}" if build else f"{whole}-dev"


def build(target: str) -> Path:
    env = dict(os.environ)
    cargo_home = env.get("CARGO_HOME") or str(Path.home() / ".cargo")
    # Messages of a panic name source files. They should not name the folders of whoever built the package.
    # The unit separator allows for spaces in them.
    flags = [f"--remap-path-prefix={cargo_home}=cargo", f"--remap-path-prefix={ROOT}=i7mesh"]
    if target.endswith("msvc"):
        # Otherwise the programs need the Visual C++ runtime, which not every Windows has.
        flags += ["-C", "target-feature=+crt-static"]
    env.pop("RUSTFLAGS", None)
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(flags)
    env["CARGO_PROFILE_RELEASE_STRIP"] = "symbols"
    env["CARGO_TARGET_DIR"] = str(ROOT / "target" / "package")
    # The crypto library: from its sources, never one that happens to be installed, and with the assembly
    # it brings along where there is no NASM.
    env["AWS_LC_SYS_USE_SYSTEM"] = "0"
    env["AWS_LC_SYS_PREBUILT_NASM"] = "1"
    subprocess.run(["cargo", "build", "--release", "--locked", "--target", target], cwd=ROOT, env=env, check=True)
    return ROOT / "target" / "package" / target / "release"


def contents(target: str, programs: Path, v: str) -> dict[str, tuple[bytes, int]]:
    """Names in the package with their data and mode."""
    windows = "windows" in target
    exe = ".exe" if windows else ""
    files: dict[str, tuple[bytes, int]] = {}
    for name in (f"i7mesh{exe}", f"i7mesh-mcp{exe}"):
        data = (programs / name).read_bytes()
        if FORBIDDEN in data:
            sys.exit(f"{name} can be pointed at another release server; it must not be released")
        files[name] = (data, 0o755)
    files["sample-plates.i7mesh"] = ((ROOT / "fixtures" / "array.i7mesh").read_bytes(), 0o644)
    text = README.format(
        version=v,
        system="Windows 10 64-bit or later" if windows else "Linux x64",
        program="i7mesh.exe" if windows else "./i7mesh",
        needs="" if windows else " beyond a Vulkan driver",
        settings="%APPDATA%\\i7mesh" if windows else "~/.config/i7mesh",
        trouble="If it does not start, see %TEMP%\\i7mesh-error.log.\n" if windows else "",
        mcp="<full path>\\i7mesh-mcp.exe" if windows else "<full path>/i7mesh-mcp",
        signed=" The programs are unsigned, so Windows may warn on first run." if windows else "",
    )
    third = [sys.executable, str(ROOT / "scripts" / "third-party.py"), target]
    licenses = subprocess.run(third, cwd=ROOT, check=True, stdout=subprocess.PIPE).stdout.decode("utf-8")
    for name, t in (("README.txt", text), ("THIRD-PARTY.txt", licenses)):
        lines = "\n".join(line.rstrip("\r") for line in t.split("\n"))
        files[name] = ((lines.replace("\n", "\r\n") if windows else lines).encode("utf-8"), 0o644)
    return files


def pack(target: str, name: str, files: dict[str, tuple[bytes, int]]) -> Path:
    dist = ROOT / "target" / "dist"
    folder = dist / name
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir(parents=True)
    for n, (data, mode) in files.items():
        (folder / n).write_bytes(data)
        (folder / n).chmod(mode)
    if "windows" in target:
        out = dist / f"{name}.zip"
        with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
            for n in files:
                z.write(folder / n, f"{name}/{n}")
    else:
        out = dist / f"{name}.tar.gz"
        with tarfile.open(out, "w:gz") as t:
            for n, (data, mode) in files.items():
                # Without the name of whoever built it.
                entry = tarfile.TarInfo(f"{name}/{n}")
                entry.size, entry.mode, entry.mtime = len(data), mode, int((folder / n).stat().st_mtime)
                t.addfile(entry, io.BytesIO(data))
    return out


def main() -> None:
    if len(sys.argv) != 2 or sys.argv[1] not in PLATFORMS:
        sys.exit(__doc__)
    target = sys.argv[1]
    v = version()
    files = contents(target, build(target), v)
    out = pack(target, f"i7mesh-{v}-{PLATFORMS[target]}", files)
    print(f"{out.relative_to(ROOT).as_posix()}  {out.stat().st_size / 1e6:.1f} MB")


if __name__ == "__main__":
    main()
