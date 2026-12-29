#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Build and verify a source archive without depending on a Git checkout."""
import argparse
import hashlib
from pathlib import Path
import re
import tempfile
import zipfile

from check import ROOT, check, documents, kernel_version


def stage_checksums(sums, archive, digest):
    """Refresh only an existing entry for this archive, preserving all other bytes."""
    if not sums.is_file():
        return None
    name = re.escape(archive.name.encode("ascii"))
    # Support both text and binary sha256sum markers, LF and CRLF.
    pattern = rb"(?m)^[0-9a-fA-F]{64}(?= [ *](?:\./)?" + name + rb"\r?$)"
    original = sums.read_bytes()
    updated, count = re.subn(pattern, digest.encode("ascii"), original)
    if count > 1:
        raise ValueError(f"Duplicate checksum entries for {archive.name} in {sums}")
    if updated == original:
        return None
    staged = archive.parent / sums.name
    staged.write_bytes(updated)
    return staged


def build(kernel=False):
    version, paths = check()
    if kernel:
        prefix = "ws73e-linux-kernel-" + kernel_version()
        paths = [p for p in paths if p.startswith(("linux/driver/", "linux/tests/",
                 "linux/patches/", "firmware/")) or p in
                 ("LICENSE", "docs/linux-kernel.md", "docs/usb-rx-experiment.md")]
        documents(paths)
    else:
        prefix = "ws73e-driver-" + version
    output = ROOT / "dist" / (prefix + "-source.zip")
    output.parent.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output.parent) as tmp:
        archive = Path(tmp) / output.name
        with zipfile.ZipFile(archive, "w") as z:
            for path in sorted(paths):
                info = zipfile.ZipInfo(prefix + "/" + path)
                info.create_system = 3
                info.external_attr = (0o100755 if path.endswith(".sh") else 0o100644) << 16
                z.writestr(info, (ROOT / path).read_bytes(), compress_type=zipfile.ZIP_DEFLATED)
        with zipfile.ZipFile(archive) as z:
            if z.testzip() or len(z.namelist()) != len(paths):
                raise ValueError("Source archive verification failed")
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        sums = output.parent / "SHA256SUMS"
        updated = stage_checksums(sums, archive, digest)
        archive.replace(output)
        if updated is not None:
            updated.replace(sums)
    print(f"{digest}  {output}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--linux-kernel", action="store_true",
                        help="package the standalone Linux module, firmware, docs and tests")
    build(parser.parse_args().linux_kernel)
