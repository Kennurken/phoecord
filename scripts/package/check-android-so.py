#!/usr/bin/env python3
"""Checks the libpcl.so that the installers carry: the library PhoeCord puts into Discord on a phone.

    python -I scripts/package/check-android-so.py <libpcl.so>

It has to be there, be a stripped 64-bit ARM shared library, export the function of liblog.so that
it stands in for, and have its LOAD segments aligned to 16 KB, or phones with 16 KB pages refuse it
(ci.yml checks the debug build the same way, with readelf). Only the standard library, so it runs on
all three runners. package.yml runs it on the built file; that the packaged file is that very file
is compared byte for byte in .github/actions/pack.
"""

import struct
import sys

DYN, AARCH64, PT_LOAD, SHT_SYMTAB, SHT_DYNSYM = 3, 183, 1, 2, 11
PAGE = 0x4000
EXPORT = b"__android_log_write"


def problems(data):
    """What is wrong with these bytes; empty when nothing is."""
    if len(data) < 64 or data[:4] != b"\x7fELF":
        return ["not an ELF file"]
    if data[4] != 2 or data[5] != 1:
        return ["not a 64-bit little-endian ELF"]
    kind, machine = struct.unpack_from("<HH", data, 16)
    if kind != DYN or machine != AARCH64:
        return [f"not an AArch64 shared library (type {kind}, machine {machine})"]
    phoff, shoff = struct.unpack_from("<QQ", data, 32)
    phentsize, phnum, shentsize, shnum = struct.unpack_from("<HHHH", data, 54)

    out = []
    loads = [
        struct.unpack_from("<Q", data, at + 48)[0]
        for at in (phoff + i * phentsize for i in range(phnum))
        if struct.unpack_from("<I", data, at)[0] == PT_LOAD
    ]
    if not loads or any(a != PAGE for a in loads):
        out.append(f"LOAD segments are not aligned to 16 KB: {[hex(a) for a in loads]}")

    # name, type, flags, addr, offset, size, link, info, addralign, entsize
    sections = [struct.unpack_from("<IIQQQQIIQQ", data, shoff + i * shentsize) for i in range(shnum)]
    if any(s[1] == SHT_SYMTAB for s in sections):
        out.append("not stripped: it has a symbol table")
    exported = False
    for s in (s for s in sections if s[1] == SHT_DYNSYM):
        names = sections[s[6]][4]
        for at in range(s[4], s[4] + s[5], s[9]):
            name, info, _, shndx = struct.unpack_from("<IBBH", data, at)
            # A global function that is defined here.
            if info == 0x12 and shndx != 0:
                start = names + name
                exported |= data[start : data.index(b"\0", start)] == EXPORT
    if not exported:
        out.append(f"does not export {EXPORT.decode()}")
    return out


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    path = sys.argv[1]
    try:
        with open(path, "rb") as f:
            data = f.read()
    except OSError as e:
        sys.exit(f"::error::libpcl.so is missing: {e}")
    try:
        found = problems(data)
    except (struct.error, IndexError, ValueError, ZeroDivisionError):
        found = ["damaged ELF file"]
    for why in found:
        print(f"::error::{path}: {why}")
    if found:
        sys.exit(1)
    print(f"{path}: AArch64, stripped, 16 KB pages, {len(data)} bytes")


main()
