#!/usr/bin/env python3
"""Fails unless each program of a signed tsubame.app carries exactly the
entitlements of its file in packaging/macos/:

    check-entitlements.py <tsubame.app>

sign-bundle.sh runs it after every signing. A signature verifies whatever
entitlements it was given, so a mistake in the signing (no --entitlements
for the bundle, another file) would leave the input method outside App
Sandbox, and nothing else would notice: it still reaches the host through
the Mach service (security review of 2026-12-16, M8). Compares what
`codesign -d --entitlements - --xml` reads from each program with the
file, as property lists, both ways: nothing missing, nothing added.

macOS only (codesign). Standard library only.
"""

import os
import plistlib
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))

# Each program, by its place in the bundle, and its entitlements file. The
# bundle's own signature is the input method's (its main program), and the
# settings app's (TSUBAME_SETTINGS_APP in ids.sh) its main program's.
PROGRAMS = [
    ("Contents/MacOS/tsubame", "tsubame.entitlements", True),
    ("Contents/MacOS/tsubame-host", "tsubame-host.entitlements", True),
    ("Contents/MacOS/tsubame-infer", "tsubame-infer.entitlements", False),
    (
        "Contents/Helpers/tsubame Settings.app/Contents/MacOS/tsubame-settings",
        "tsubame-settings.entitlements",
        True,
    ),
]


def signed(path):
    """The entitlements `path` was signed with: a dictionary, empty if it
    has none."""
    result = subprocess.run(
        ["codesign", "-d", "--entitlements", "-", "--xml", path],
        capture_output=True,
        check=False,
    )
    if result.returncode != 0:
        raise SystemExit(
            f"check-entitlements: codesign cannot read {path}: "
            f"{result.stderr.decode('utf-8', 'replace').strip()}"
        )
    text = result.stdout.strip()
    return plistlib.loads(text) if text else {}


def main(arguments):
    if len(arguments) != 1:
        print(__doc__.strip().splitlines()[2].strip(), file=sys.stderr)
        return 2
    app = arguments[0]
    failed = False
    for place, name, required in PROGRAMS:
        program = os.path.join(app, place)
        if not os.path.exists(program):
            if required:
                print(f"check-entitlements: {place} is missing from {app}")
                failed = True
            continue
        with open(os.path.join(HERE, name), "rb") as file:
            expected = plistlib.load(file)
        actual = signed(program)
        if actual == expected:
            print(f"check-entitlements: {place}: exactly {name} ({len(expected)} entitlements)")
            continue
        failed = True
        print(f"check-entitlements: {place} was not signed with {name}:")
        for key in sorted(set(expected) | set(actual)):
            if expected.get(key) != actual.get(key):
                print(f"    {key}: the file says {expected.get(key)!r}, the signature {actual.get(key)!r}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
