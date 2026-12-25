#!/usr/bin/env python3
"""Writes the table tsubame uses to read Shift_JIS as Windows writes it.

Microsoft IME exports a user dictionary either as UTF-16 or, when its
"Unicode" box is not ticked, in the code page of Japanese Windows: code
page 932, Microsoft's variant of Shift_JIS. tsubame reads such files
without a third-party crate, with one table:

    crates/tsubame-core/src/user/cp932.bin

For each of the 60 lead bytes of a two-byte character (0x81-0x9F,
0xE0-0xFC) and each of the 188 trail bytes (0x40-0x7E, 0x80-0xFC), in
that order, the UTF-16 code unit it stands for, little-endian, or 0 if the
pair is not a character. Every character of code page 932 is in the Basic
Multilingual Plane, so one code unit is enough. Single bytes are decoded by
rule in cp932.rs (ASCII, and half-width katakana at 0xA1-0xDF).

The table is generated from Python's `cp932` codec, which implements the
mapping Microsoft publishes for this code page (Unicode's
VENDORS/MICSFT/WINDOWS/CP932.TXT, plus the user-defined area that Windows
maps to the Private Use Area). A test that runs on Windows in CI compares
every pair with what Windows itself makes of it (MultiByteToWideChar), so
a difference between Python's idea of code page 932 and Windows' fails CI.

Usage:  python3 -I scripts/gen-cp932-table.py [output path]
Run it again and `git diff` the result to check the committed table.
"""

import hashlib
import struct
import sys

LEADS = list(range(0x81, 0xA0)) + list(range(0xE0, 0xFD))
TRAILS = list(range(0x40, 0x7F)) + list(range(0x80, 0xFD))


def main() -> int:
    out = sys.argv[1] if len(sys.argv) > 1 else "crates/tsubame-core/src/user/cp932.bin"
    assert len(LEADS) == 60 and len(TRAILS) == 188
    table = bytearray()
    defined = 0
    for lead in LEADS:
        for trail in TRAILS:
            try:
                text = bytes([lead, trail]).decode("cp932")
            except UnicodeDecodeError:
                table += struct.pack("<H", 0)
                continue
            assert len(text) == 1, (hex(lead), hex(trail), text)
            unit = ord(text)
            assert 0 < unit <= 0xFFFF and not 0xD800 <= unit <= 0xDFFF, hex(unit)
            table += struct.pack("<H", unit)
            defined += 1
    with open(out, "wb") as f:
        f.write(table)
    print(f"{out}: {len(table)} bytes, {defined} characters, "
          f"sha256 {hashlib.sha256(table).hexdigest()}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
