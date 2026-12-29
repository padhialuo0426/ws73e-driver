#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Offline checks shared by CI, developers and the source packager (Python 3.9+)."""
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
from urllib.parse import unquote, urlsplit

ROOT = Path(__file__).resolve().parent.parent
MANIFEST = ROOT / "tools/source-files.txt"


def read(path):
    return (ROOT / path).read_text(encoding="utf-8")


def require(condition, message):
    if not condition:
        raise ValueError(message)


def sources():
    # Keep untracked local notes, credentials and compiler output out of releases.
    paths = []
    for name in read(MANIFEST).splitlines():
        p = ROOT / name
        require(name == p.relative_to(ROOT).as_posix() and p.resolve() == p and p.is_file(),
                f"Invalid or missing release file: {name}")
        require(name not in paths, f"Duplicate release file: {name}")
        paths.append(name)
    if (ROOT / ".git").exists():
        output = subprocess.check_output(["git", "ls-files", "-z"], cwd=ROOT)
        tracked = set(output.decode("utf-8").split("\0")) - {""}
        missing = sorted(f for f in tracked.difference(paths) if (ROOT / f).is_file())
        require(not missing, f"Tracked files missing from tools/source-files.txt: {missing}")
    return paths


def firmware():
    names = {"ws73.bin", "wifi_cali.bin", "btc_cali.bin"}
    variants = []
    for location in ("firmware/ws73e", "firmware/factory/ws73e"):
        sums = {}
        for line in read(location + "/SHA256SUMS").splitlines():
            digest, name = line.split("  ")
            require(name in names and name not in sums, f"Unexpected file: {location}/{name}")
            data = (ROOT / location / name).read_bytes()
            require(hashlib.sha256(data).hexdigest() == digest,
                    f"Firmware checksum mismatch: {location}/{name}")
            sums[name] = digest
        require(set(sums) == names, f"Incomplete firmware manifest: {location}")
        variants.append(sums)
    default, stock = variants
    for name in names - {"ws73.bin"}:
        require(default[name] == stock[name], f"Calibration differs: {name}")
    experiment = read("firmware/experiments/ws73e-rx/build.py")
    for label, sums in (("DEFAULT", default), ("STOCK", stock)):
        require(f'{label}_SHA256 = "{sums["ws73.bin"]}"' in experiment,
                f"{label} hash disagrees with the RX rebuild script")
    loader = read("windows/driver/Boot.cs")
    require(f'const string FirmwareSha256 = "{default["ws73.bin"]}";' in loader,
            "Windows loader main firmware hash mismatch")
    for variable, name in (("main", "ws73.bin"), ("wifi", "wifi_cali.bin"), ("btc", "btc_cali.bin")):
        expected = "FirmwareSha256" if variable == "main" else f'"{default[name]}"'
        call = f'var {variable} = Image(folder, "{name}", {expected},'
        require(any(line.strip().startswith(call) for line in loader.splitlines()),
                f"Windows loader file or hash mismatch: {name}")


def kernel_version():
    return re.search(r'^PACKAGE_VERSION="([0-9._-]+)"$', read("linux/driver/dkms.conf"), re.M)[1]


def versions():
    version = re.search(r'^version = "(\d+\.\d+\.\d+)"$', read("cli-tool/Cargo.toml"), re.M)[1]
    require(f'name = "ws73e-core"\nversion = "{version}"' in read("cli-tool/Cargo.lock"),
            "Cargo.lock is out of sync")
    require(f"$version.data.version -ne '{version}'" in read("windows/installer/install.ps1"),
            "Windows installer expects another CLI version")
    dkms = kernel_version()
    require("version=" + dkms in read("docs/linux-kernel.md"), "Stale DKMS install command")
    return version


def headings(text):
    # The project uses simple ATX headings and inline relative links.
    for heading in re.findall(r"^#+ (.+)$", text, re.M):
        yield re.sub(r"[^\w -]", "", heading.lower()).replace(" ", "-")


def documents(paths):
    files = set(paths)
    dirs = {parent.as_posix() for name in files for parent in Path(name).parents}
    for name in sorted(p for p in files if p.endswith(".md")):
        text = read(name)
        for block in re.finditer(r"^```(jsonl?)\n(.*?)^```", text, re.M | re.S):
            kind, body = block.groups()
            start = text.count("\n", 0, block.start(2)) + 1
            records = body.splitlines() if kind == "jsonl" else [body]
            require(records, f"{name}:{start}: empty {kind} example")
            for line, record in enumerate(records, start):
                try:
                    json.loads(record)
                except json.JSONDecodeError as error:
                    raise ValueError(f"{name}:{line + error.lineno - 1}: {error.msg}") from error
        for raw in re.findall(r"\]\(([^)\n]+)\)", text):
            link = urlsplit(raw)
            if link.scheme in ("http", "https", "mailto"):
                continue
            src = ROOT / name
            target = (src.parent / unquote(link.path)).resolve() if link.path else src
            key = target.relative_to(ROOT).as_posix()
            require(key in files or key in dirs, f"Missing link in {name}: {raw}")
            if link.fragment and key.endswith(".md"):
                require(unquote(link.fragment) in headings(read(key)),
                        f"Missing heading in {name}: {raw}")


def check():
    paths = sources()
    for name in paths:
        if name.endswith(".py"):
            compile(read(name), name, "exec")
    firmware()
    version = versions()
    documents(paths)
    return version, paths


if __name__ == "__main__":
    try:
        version, paths = check()
        print(f"OK: CLI {version}, {len(paths)} source files, firmware and documentation")
    except (ValueError, OSError, SyntaxError) as error:
        sys.exit(str(error))
