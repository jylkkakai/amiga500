#!/usr/bin/env python3
"""Prints the licenses of everything that is built into the Windows program."""

import json
import subprocess
from pathlib import Path

TARGET = "x86_64-pc-windows-msvc"
NAMES = ("LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "NOTICE", "UNLICENSE")


def output(*command):
    return subprocess.run(command, check=True, capture_output=True, encoding="utf-8").stdout


def texts(folder):
    files = sorted(file for file in folder.iterdir() if file.name.upper().startswith(NAMES))
    return [file.read_text(encoding="utf-8", errors="replace").strip() for file in files if file.is_file()]


tree = output("cargo", "tree", "--locked", "-p", "amiga-desktop", "-e", "normal", "--target", TARGET,
              "--prefix", "none", "-f", "{p}")
used = {tuple(line.split()[:2]) for line in tree.splitlines() if line.strip()}
packages = json.loads(output("cargo", "metadata", "--locked", "--format-version", "1"))["packages"]

# The same text is printed once, for all packages that have it.
licensed = {}
for package in packages:
    if (package["name"], "v" + package["version"]) not in used or package["source"] is None:
        continue
    name = f"{package['name']} {package['version']} ({package['license']})"
    found = texts(Path(package["manifest_path"]).parent)
    for text in found or [f"The package has no license text. See {package['repository']}"]:
        licensed.setdefault(text, []).append(name)

print("amiga500.exe contains these packages, and the standard library of Rust")
print("(MIT OR Apache-2.0, https://github.com/rust-lang/rust).")
for text, names in licensed.items():
    print("\n" + "=" * 78)
    print("\n".join(names))
    print("-" * 78)
    print(text)
