#!/usr/bin/env bash
# Build the Windows 10 x64 package: target/dist/i7mesh-<version>-win10-x64.zip
#
# Stays on a stable toolchain on purpose. A nightly (2026-10-12) produced x86_64-pc-windows-gnu programs
# that crashed before main on Windows 10 while running under wine, so test a package on real Windows.
# Needs: rustup target add --toolchain "$TOOLCHAIN" x86_64-pc-windows-gnu, mingw-w64, zip, python3.
set -euo pipefail
cd "$(dirname "$0")/.."
TOOLCHAIN="${TOOLCHAIN:-1.99.1}"
TARGET=x86_64-pc-windows-gnu
# Messages of a panic name source files. They should not name the folders of whoever built the package.
export RUSTFLAGS="--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=cargo --remap-path-prefix=$PWD=i7mesh"
CARGO_PROFILE_RELEASE_STRIP=symbols CARGO_TARGET_DIR=target/windows \
    cargo "+$TOOLCHAIN" build --release --target "$TARGET"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
name="i7mesh-$version-win10-x64"
dist="target/dist"
rm -rf "$dist/$name" "$dist/$name.zip"
mkdir -p "$dist/$name"
cp "target/windows/$TARGET/release/i7mesh.exe" "target/windows/$TARGET/release/i7mesh-mcp.exe" "$dist/$name/"
cp fixtures/array.i7mesh "$dist/$name/sample-plates.i7mesh"
scripts/third-party.py "$TARGET" | sed 's/\r*$/\r/' > "$dist/$name/THIRD-PARTY.txt"
sed 's/$/\r/' > "$dist/$name/README.txt" <<TXT
i7mesh $version (development preview), Windows 10 64-bit

Run i7mesh.exe. No installer and no other files are needed.
Open sample-plates.i7mesh with File > Open.
Settings are kept in %APPDATA%\\i7mesh.
If it does not start, see %TEMP%\\i7mesh-error.log.

Claude Code (optional): claude mcp add i7mesh -- <full path>\\i7mesh-mcp.exe
Joining an already running window over a socket is not available on Windows.

Exports are +Y up unless Preferences > Export says Z. THIRD-PARTY.txt has the licenses of the libraries
in the programs. The program is unsigned, so Windows may warn on first run.
TXT
(cd "$dist" && zip -r9 -q "$name.zip" "$name")
ls -lh "$dist/$name.zip"
