#!/usr/bin/env python3
"""Prints the names and license texts of all crates that are built into the programs.

usage: third-party.py TARGET-TRIPLE
Crates without a license file of their own are listed at the end; the SPDX text of their license applies.
"""

import json
import re
import subprocess
import sys
from pathlib import Path

LICENSE = re.compile(r"(licen[sc]e|copying|copyright|notice|unlicense|ofl|ufl)", re.IGNORECASE)
CODE = {".rs", ".py", ".html", ".json", ".toml", ".sh", ".c", ".h"}


def texts(crate: Path) -> list[Path]:
    found = [p for p in crate.rglob("*") if p.is_file() and p.suffix not in CODE and LICENSE.match(p.name)]
    return sorted(found)


def main() -> None:
    # Names of people are not in the code page of every Windows.
    sys.stdout.reconfigure(encoding="utf-8", newline="\n")
    command = ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", sys.argv[1]]
    meta = json.loads(subprocess.run(command, check=True, stdout=subprocess.PIPE).stdout)
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    seen: set[str] = set()
    todo = [i for i, p in packages.items() if p["name"] == "mesh-app"]
    while todo:
        i = todo.pop()
        if i in seen:
            continue
        seen.add(i)
        # Neither build nor test dependencies end up in the program.
        todo += [d["pkg"] for d in nodes[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]

    foreign = sorted((packages[i] for i in seen if packages[i]["source"]), key=lambda p: (p["name"], p["version"]))
    users: dict[str, list[str]] = {}
    without: list[str] = []
    print("i7mesh contains the following third-party software.\n")
    for p in foreign:
        name = f"{p['name']} {p['version']}"
        print(f"  {name}: {p['license'] or 'see its license file'}")
        found = texts(Path(p["manifest_path"]).parent)
        if not found:
            without.append(f"  {name}: {p['license']}, {p['repository'] or 'no repository given'}")
        for t in found:
            users.setdefault(t.read_text("utf-8", "replace").strip(), []).append(name)
    for text, names in users.items():
        print(f"\n{'=' * 80}\n{', '.join(dict.fromkeys(names))}\n{'-' * 80}\n{text}")
    print(f"\n{'=' * 80}\nWithout a license file in their package:")
    print("\n".join(without))


if __name__ == "__main__":
    main()
