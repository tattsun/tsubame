#!/usr/bin/env python3
"""Writes the update manifest of a release: tsubame-update-2.json, or for macOS tsubame-update-macos.json.

    release-manifest.py --version <a.b.c> --minimum-version <a.b.c>
                        --authenticode on|off [--publisher <name>]
                        [--sequence <n>] [--trial] [--platform windows|macos]
                        --output <file> <installer>...

The release workflow writes it for the installer it releases and signs it
with the CI key, or leaves it unsigned for a maintainer to check and sign
by hand (scripts/sign-update-manifest.ps1 or .sh; docs/release.md,
"Owner-signed releases"). The updater (crates/tsubame-update,
docs/updater.md) acts on it only with a signature. Its format is the one
crates/tsubame-update/src/manifest.rs reads, which the release workflow
runs on the result (`tsubame-update.exe read-manifest`).

- `product` is `tsubame`; with --trial (a trial or a rehearsal of the
  release workflow) `tsubame-trial`, which every updater refuses, so that
  a trial's manifest, though the CI key signs it, is useless in a release
  (docs/updater.md, "The CI key").
- Each installer is named tsubame-<version>-<arch>.msi and is listed with
  its size, its SHA-256, and the address the release will have it at.
- `sequence` is when the manifest was written (default: the time now, in
  seconds since 1970), so that it grows with every release and an updater
  never acts on an older manifest after a newer one. The signing scripts
  check it against the draft's date and the published manifest's.
- `minimum_version`: the oldest version the release updates
  (`MINIMUM_VERSION` in the release workflow).
- `authenticode`: whether the updater must check the installer's
  Authenticode signature (on when the release workflow signs, `SIGNING`),
  and `publisher`: the name that signature must have, for updaters built
  without one, and for any updater when the spare key signed the manifest
  (the release workflow's `PUBLISHER_NAME`; empty, and only empty, when
  `authenticode` is off).
- `keys`: the fingerprints of the two keys the offered version trusts, as
  compiled into it (crates/tsubame-update/src/keys.rs). An updater that
  trusts other keys accepts the change only under the rules in
  docs/updater.md.

With --platform macos it writes the macOS manifest,
tsubame-update-macos.json, in the same form: each installer is the macOS
installer package, tsubame-<version>-macos-<arch>.pkg, as macos-sign signed
and notarized it, and `authenticode` is off with no publisher (a package's
signature is checked by pkgutil and Gatekeeper; docs/updater.md, "macOS").
The Windows updaters never read it (manifest.rs, `Platform`).

Standard library only.
"""

import argparse
import hashlib
import json
import os
import re
import sys
import time

REPOSITORY = "tattsun/tsubame"
VERSION = re.compile(r"^(0|[1-9][0-9]{0,2})\.(0|[1-9][0-9]{0,2})\.(0|[1-9][0-9]{0,4})$")
NAMES = {
    "windows": (re.compile(r"^tsubame-(?P<version>[0-9.]+)-(?P<arch>x64|arm64)\.msi$"), "tsubame-{}-<x64|arm64>.msi"),
    "macos": (re.compile(r"^tsubame-(?P<version>[0-9.]+)-macos-(?P<arch>arm64|x64)\.pkg$"), "tsubame-{}-macos-<arm64|x64>.pkg"),
}
KEYS = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "crates", "tsubame-update", "src", "keys.rs")
LIMIT = 1024 * 1024 * 1024


def version(text):
    match = VERSION.match(text)
    if not match or int(match[1]) > 255 or int(match[2]) > 255 or int(match[3]) > 65535:
        raise argparse.ArgumentTypeError(f"not a version tsubame has: {text}")
    return text


def publisher(text):
    if len(text.encode("utf-8")) > 256 or text != text.strip() or any(ord(c) < 0x20 or 0x7F <= ord(c) < 0xA0 for c in text):
        raise argparse.ArgumentTypeError("not a publisher's name the updater reads")
    return text


def key(text):
    return tuple(int(part) for part in text.split("."))


def fingerprints():
    """The signing and spare keys' fingerprints compiled into the updater."""
    with open(KEYS, encoding="utf-8") as file:
        source = file.read()
    found = {}
    for name in ("SIGNING_FINGERPRINT", "SPARE_FINGERPRINT"):
        match = re.search(rf'pub const {name}: &str = "(SHA256:[A-Za-z0-9+/]{{43}})";', source)
        if not match:
            sys.exit(f"error: no {name} in {KEYS}")
        found[name] = match[1]
    return found["SIGNING_FINGERPRINT"], found["SPARE_FINGERPRINT"]


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as file:
        for chunk in iter(lambda: file.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--version", required=True, type=version)
    parser.add_argument("--minimum-version", required=True, type=version)
    parser.add_argument("--authenticode", required=True, choices=("on", "off"))
    parser.add_argument("--publisher", default="", type=publisher)
    parser.add_argument("--sequence", type=int, default=int(time.time()))
    parser.add_argument("--trial", action="store_true")
    parser.add_argument("--platform", choices=sorted(NAMES), default="windows")
    parser.add_argument("--output", required=True)
    parser.add_argument("installers", nargs="+")
    args = parser.parse_args()

    if key(args.minimum_version) > key(args.version):
        sys.exit(f"error: the minimum version {args.minimum_version} is above the version {args.version}")
    if args.sequence < 1:
        sys.exit("error: the sequence number must be at least 1")
    if (args.authenticode == "on") != (args.publisher != ""):
        sys.exit("error: a publisher is named exactly when authenticode is on")
    if args.platform == "macos" and args.authenticode == "on":
        sys.exit("error: a package has no Authenticode signature: the macOS manifest has authenticode off")
    pattern, form = NAMES[args.platform]
    installers = []
    for path in args.installers:
        name = os.path.basename(path)
        match = pattern.match(name)
        if not match or match["version"] != args.version:
            sys.exit(f"error: {name} is not named {form.format(args.version)}")
        if any(installer["arch"] == match["arch"] for installer in installers):
            sys.exit(f"error: two installers for {match['arch']}")
        size = os.path.getsize(path)
        if not 0 < size <= LIMIT:
            sys.exit(f"error: {name} has {size} bytes")
        installers.append(
            {
                "arch": match["arch"],
                "name": name,
                "url": f"https://github.com/{REPOSITORY}/releases/download/v{args.version}/{name}",
                "size": size,
                "sha256": sha256(path),
            }
        )
    signing, spare = fingerprints()
    manifest = {
        "format": 1,
        "product": "tsubame-trial" if args.trial else "tsubame",
        "sequence": args.sequence,
        "version": args.version,
        "minimum_version": args.minimum_version,
        "installers": installers,
        "authenticode": args.authenticode == "on",
        "publisher": args.publisher,
        "keys": {"signing": signing, "spare": spare},
    }
    text = json.dumps(manifest, indent=2) + "\n"
    with open(args.output, "w", encoding="ascii", newline="\n") as file:
        file.write(text)
    print(text, end="")
    return 0


if __name__ == "__main__":
    sys.exit(main())
