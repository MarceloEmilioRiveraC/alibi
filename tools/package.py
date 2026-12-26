"""Builds Alibi and puts everything it needs in one zip: dist/Alibi-<version>-windows-x64.zip.

    python tools/package.py            builds first
    python tools/package.py --as-is    packs the program that is already built
"""

import hashlib
import json
import os
import subprocess
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BUILT = ROOT / "target"
CONSOLE = ROOT / "tools" / "conpty"
CARGO = Path.home() / ".cargo" / "bin" / "cargo.exe"
TARGET = "x86_64-pc-windows-msvc"
ENV = dict(os.environ, CARGO_TARGET_DIR=str(BUILT))


def cargo(*args):
    return subprocess.run([CARGO, *args], cwd=ROOT, env=ENV, check=True, text=True,
                          encoding="utf-8", stdout=subprocess.PIPE).stdout


def used():
    """The name and version of every crate that ends up inside the program."""
    tree = cargo("tree", "-p", "alibi-app", "--target", TARGET, "-e", "normal", "--prefix", "none",
                 "--format", "{p}")
    return {tuple(line.split()[:2]) for line in tree.splitlines() if line.strip()}


def notices():
    """Every license text, once, with the crates it covers. A crate without one is named."""
    inside = used()
    packages = json.loads(cargo("metadata", "--format-version", "1", "--filter-platform", TARGET))["packages"]
    texts, bare = {}, []
    for p in sorted(packages, key=lambda p: p["name"]):
        if p["source"] is None or (p["name"], "v" + p["version"]) not in inside:
            continue
        name = f"{p['name']} {p['version']} ({p['license'] or 'see its license file'}) {p['repository'] or ''}"
        folder = Path(p["manifest_path"]).parent
        files = [f for f in folder.iterdir()
                 if f.is_file() and f.name.upper().startswith(("LICEN", "COPYING", "NOTICE", "COPYRIGHT"))]
        for file in files:
            text = file.read_text("utf-8", "replace").strip()
            key = hashlib.sha256(" ".join(text.split()).encode()).hexdigest()
            texts.setdefault(key, (text, []))[1].append(name)
        if not files:
            bare.append(name)
    line = "\n" + "=" * 80 + "\n"
    parts = ["Alibi includes the work of others. Their licenses follow.",
             "conpty.dll and OpenConsole.exe come from Windows Terminal\n"
             "(https://github.com/microsoft/terminal), Copyright (c) Microsoft Corporation, MIT License."]
    parts += ["\n".join(dict.fromkeys(names)) + "\n\n" + text for text, names in texts.values()]
    parts.append("These name their license but carry no text of it:\n\n" + "\n".join(bare))
    return line.join(parts), bare


def main():
    if "--as-is" not in sys.argv:
        cargo("build", "--release", "-p", "alibi-app")
    version = next(p["version"] for p in json.loads(cargo("metadata", "--no-deps", "--format-version", "1"))["packages"]
                   if p["name"] == "alibi-app")
    text, bare = notices()
    files = {
        "alibi.exe": BUILT / "release" / "alibi.exe",
        "conpty.dll": CONSOLE / "conpty.dll",
        "x64/OpenConsole.exe": CONSOLE / "x64" / "OpenConsole.exe",
        "LICENSE.txt": ROOT / "LICENSE",
    }
    out = ROOT / "dist" / f"Alibi-{version}-windows-x64.zip"
    out.parent.mkdir(exist_ok=True)
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for name, file in files.items():
            z.write(file, f"Alibi/{name}")
        z.writestr("Alibi/THIRD-PARTY.txt", text)
    digest = hashlib.sha256(out.read_bytes()).hexdigest()
    (out.parent / (out.name + ".sha256")).write_text(f"{digest}  {out.name}\n", newline="\n")
    print(out, f"{out.stat().st_size / 1e6:.1f} MB", digest, sep="\n")
    print(len(bare), "crates carry no license text:", *bare, sep="\n  ")


main()
