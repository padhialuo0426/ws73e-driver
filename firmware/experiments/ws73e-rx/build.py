"""Rebuild the WS73E RX fix from the archived vendor image. Never install, upload or replace an image."""
import argparse
import hashlib
from pathlib import Path
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
FIRMWARE = HERE.parents[1]
STOCK = FIRMWARE / "factory" / "ws73e" / "ws73.bin"
STOCK_SHA256 = "7fe985457cffab011c49ecef2d5e973c63b5d0bde29eaeeeec54fb5be3e4a633"
DEFAULT_SHA256 = "843464db4e438606f3a9ad263021a66ab53eeb14381b093d9126a59105d6bc95"
RAM = 0x400000
TEXT = 0x407BA6
REGIONS = [(0x4081E4, 0x4081F8), (0x408230, 0x408244)]


def digest(data):
    return hashlib.sha256(data).hexdigest()


def assemble(prefix):
    with tempfile.TemporaryDirectory() as directory:
        def run(tool, *args):
            subprocess.run([prefix + tool, *args], cwd=directory, check=True)

        run("as", "-march=rv32imc", "-mabi=ilp32", "-o", "rx.o", HERE / "resume.S")
        run("ld", "-m", "elf32lriscv", "-Ttext=" + hex(TEXT), "--no-relax",
            "-e", "0x408230", "-o", "rx.elf", "rx.o")
        run("objcopy", "-O", "binary", "rx.elf", "rx.bin")
        return (Path(directory) / "rx.bin").read_bytes()


def build(prefix):
    stock = STOCK.read_bytes()
    if digest(stock) != STOCK_SHA256 or stock[:64] != digest(stock[64:]).encode("ascii"):
        raise ValueError("Expected the exact USB E SDK 1.10.113 image with intact header")
    code = assemble(prefix)
    payload = bytearray(stock[64:])
    for begin, end in REGIONS:
        payload[begin - RAM:end - RAM] = code[begin - TEXT:end - TEXT]
    image = digest(payload).encode("ascii") + payload
    if len(image) != len(stock) or digest(image) != DEFAULT_SHA256:
        raise ValueError("Assembly differs from the tested RAM image")
    return image


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--prefix", default="riscv64-linux-gnu-",
                        help="GNU binutils prefix (on PATH or absolute)")
    parser.add_argument("output", type=Path, help="new file outside the release firmware tree")
    args = parser.parse_args()
    if FIRMWARE in args.output.resolve().parents:
        parser.error("Build outside the firmware tree")
    result = build(args.prefix)
    with args.output.open("xb") as output:
        output.write(result)
    print(DEFAULT_SHA256, args.output)
