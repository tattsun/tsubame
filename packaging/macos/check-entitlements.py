#!/usr/bin/env python3
"""Fails unless each program of a signed tsubame.app has its entitlements:

    check-entitlements.py <tsubame.app> [<Team ID>]

Exactly those of its file in packaging/macos/: compares what
`codesign -d --entitlements - --xml` reads from each program with the
file, as property lists, both ways: nothing missing, nothing added.
sign-programs.sh runs it after every signing. A signature verifies
whatever entitlements it was given, so a mistake in the signing (no
--entitlements for the bundle, another file) would leave the input method
outside App Sandbox, and typing would still work: it still reaches the
host through the Mach service.

With a Team ID, the bundle was built and signed for that team, and its
host must also claim the team's app group, <Team ID>.<TSUBAME_GROUP_NAME
in ids.sh>, and no other: sign-programs.sh adds it at signing time,
since the Team ID is in no file of the repository, and the host keeps
the user's data in that group's container (docs/user-data.md). Without
one (a development build) the host claims none.

macOS only (codesign). Standard library only.
"""

import os
import plistlib
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
GROUPS = "com.apple.security.application-groups"
HOST = "Contents/MacOS/tsubame-host"

# Each program, by its place in the bundle, and its entitlements file. The
# bundle's own signature is the input method's (its main program), the
# settings app's (TSUBAME_SETTINGS_APP in ids.sh) its main program's, and
# the inference service's (TSUBAME_INFER_SERVICE) the inference program's.
PROGRAMS = [
    ("Contents/MacOS/tsubame", "tsubame.entitlements", True),
    (HOST, "tsubame-host.entitlements", True),
    (
        "Contents/XPCServices/io.github.tattsun.tsubame.infer.xpc/Contents/MacOS/tsubame-infer",
        "tsubame-infer.entitlements",
        False,
    ),
    (
        "Contents/Helpers/tsubame Settings.app/Contents/MacOS/tsubame-settings",
        "tsubame-settings.entitlements",
        True,
    ),
    ("Contents/MacOS/tsubame-update", "tsubame-update.entitlements", True),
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


def group_name():
    """TSUBAME_GROUP_NAME from ids.sh."""
    with open(os.path.join(HERE, "ids.sh"), encoding="utf-8") as file:
        for line in file:
            match = re.fullmatch(r"TSUBAME_GROUP_NAME=([a-z0-9.]+)\n?", line)
            if match:
                return match.group(1)
    raise SystemExit("check-entitlements: ids.sh names no TSUBAME_GROUP_NAME")


def main(arguments):
    if len(arguments) not in (1, 2):
        print(__doc__.strip().splitlines()[2].strip(), file=sys.stderr)
        return 2
    app = arguments[0]
    team = arguments[1] if len(arguments) == 2 else None
    if team is not None and not re.fullmatch(r"[A-Z0-9]{10}", team):
        print("check-entitlements: a Team ID is ten upper-case letters and digits", file=sys.stderr)
        return 2
    failed = False
    # The inference program belongs in its XPC service: one in
    # Contents/MacOS would be a program no check here covers.
    if os.path.exists(os.path.join(app, "Contents/MacOS/tsubame-infer")):
        print("check-entitlements: Contents/MacOS/tsubame-infer: the inference program belongs in its XPC service")
        failed = True
    for place, name, required in PROGRAMS:
        program = os.path.join(app, place)
        if not os.path.exists(program):
            if required:
                print(f"check-entitlements: {place} is missing from {app}")
                failed = True
            continue
        with open(os.path.join(HERE, name), "rb") as file:
            expected = plistlib.load(file)
        if GROUPS in expected:
            raise SystemExit(f"check-entitlements: {name} names an app group, which no file may")
        what = name
        if place == HOST and team is not None:
            expected[GROUPS] = [f"{team}.{group_name()}"]
            what = f"{name} and the app group {expected[GROUPS][0]}"
        actual = signed(program)
        if actual == expected:
            print(f"check-entitlements: {place}: exactly {what} ({len(expected)} entitlements)")
            continue
        failed = True
        print(f"check-entitlements: {place} was not signed with {what}:")
        for key in sorted(set(expected) | set(actual)):
            if expected.get(key) != actual.get(key):
                print(f"    {key}: wanted {expected.get(key)!r}, the signature has {actual.get(key)!r}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
