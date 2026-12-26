#!/usr/bin/env bash
# Cross-compiles the Windows package on Linux, to try something out: target/dist/i7mesh-<version>-windows-x64.zip
#
# What is released is built on Windows itself, for x86_64-pc-windows-msvc (.github/workflows/release.yml).
# Stays on the stable toolchain of rust-toolchain.toml on purpose. A nightly (2026-10-12) produced
# x86_64-pc-windows-gnu programs that crashed before main on Windows 10 while running under Wine, so test a
# package on real Windows.
# Needs: mingw-w64 and Python 3.11.
set -euo pipefail
exec python3 "$(dirname "$0")/package.py" x86_64-pc-windows-gnu
