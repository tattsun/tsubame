#!/usr/bin/env python3
"""Whether an installer package made around a signed bundle is the release
workflow's unsigned one but for what signing writes (docs/release.md,
"macOS"; scripts/release-sign-macos.sh):

    compare-pkg.py <the workflow's .pkg> <the package made here> <the signed tsubame.app>

Expands both packages (pkgutil --expand-full) and checks:

- the same scripts, pages and agents' property lists, and the same
  Distribution but for the installed size;
- the package made here holds exactly the signed bundle;
- that bundle's files are the ones in the workflow's package, except what
  signing writes: the programs (any Mach-O file: the same ones must be
  there), a `_CodeSignature/CodeResources` seal, and `TsubameHostCodeHash`
  and `TsubameInferCodeHash` in an Info.plist.

Whatever programs the bundle holds, nothing here names them. macOS only
(pkgutil). Standard library only.
"""

import filecmp
import os
import plistlib
import re
import subprocess
import sys
import tempfile

BUNDLE = os.path.join("Library", "Input Methods", "tsubame.app")
MACHO = (b"\xcf\xfa\xed\xfe", b"\xce\xfa\xed\xfe", b"\xca\xfe\xba\xbe", b"\xca\xfe\xba\xbf")
SEAL = "_CodeSignature/CodeResources"


def files(top):
    found = set()
    for directory, _, names in os.walk(top):
        for name in names:
            found.add(os.path.relpath(os.path.join(directory, name), top).replace(os.sep, "/"))
    return found


def is_program(path):
    with open(path, "rb") as file:
        return file.read(4) in MACHO


def same_tree(a, b, what, problems):
    left, right = files(a), files(b)
    for path in sorted(left ^ right):
        problems.append(f"{what}: {path} is in only one of them")
    for path in sorted(left & right):
        if not filecmp.cmp(os.path.join(a, path), os.path.join(b, path), shallow=False):
            problems.append(f"{what}: {path} differs")


def info(path):
    with open(path, "rb") as file:
        values = plistlib.load(file)
    for pinned in ("TsubameHostCodeHash", "TsubameInferCodeHash"):
        values.pop(pinned, None)
    return values


def signed_from(unsigned, signed, problems):
    """`signed` is `unsigned` but for what signing writes."""
    what = "the workflow's bundle and the signed one"
    before, after = files(unsigned), files(signed)
    for path in sorted(before - after):
        problems.append(f"{what}: {path} is missing from the signed bundle")
    for path in sorted(after - before):
        if not path.endswith(SEAL):
            problems.append(f"{what}: {path} is only in the signed bundle")
    for path in sorted(before & after):
        a, b = os.path.join(unsigned, path), os.path.join(signed, path)
        if is_program(a) or is_program(b):
            if not (is_program(a) and is_program(b)):
                problems.append(f"{what}: {path} is a program in one of them only")
        elif path.endswith(SEAL):
            continue
        elif os.path.basename(path) == "Info.plist":
            if info(a) != info(b):
                problems.append(f"{what}: {path} differs in more than the programs' code hashes")
        elif not filecmp.cmp(a, b, shallow=False):
            problems.append(f"{what}: {path} differs")


def distribution(path):
    with open(path, "rb") as file:
        return re.sub(rb'\s+installKBytes="\d+"', b"", file.read())


def compare(workflow_pkg, here_pkg, app):
    problems = []
    with tempfile.TemporaryDirectory() as work:
        ci, here = os.path.join(work, "workflow"), os.path.join(work, "here")
        for package, folder in ((workflow_pkg, ci), (here_pkg, here)):
            subprocess.run(["pkgutil", "--expand-full", package, folder], check=True)
        inner = "tsubame.pkg"
        same_tree(os.path.join(ci, inner, "Scripts"), os.path.join(here, inner, "Scripts"), "the scripts", problems)
        same_tree(os.path.join(ci, "Resources"), os.path.join(here, "Resources"), "the pages", problems)
        agents = os.path.join("Library", "LaunchAgents")
        same_tree(os.path.join(ci, inner, "Payload", agents), os.path.join(here, inner, "Payload", agents), "the agents", problems)
        payload_ci, payload_here = files(os.path.join(ci, inner, "Payload")), files(os.path.join(here, inner, "Payload"))
        bundle = BUNDLE.replace(os.sep, "/") + "/"
        for path in sorted(p for p in payload_ci | payload_here if not p.startswith(bundle) and not p.startswith(agents.replace(os.sep, "/") + "/")):
            problems.append(f"the packages: {path} is neither the bundle nor an agent")
        same_tree(os.path.join(here, inner, "Payload", BUNDLE), app, "the signed bundle and the package made here", problems)
        signed_from(os.path.join(ci, inner, "Payload", BUNDLE), app, problems)
        if distribution(os.path.join(ci, "Distribution")) != distribution(os.path.join(here, "Distribution")):
            problems.append("the Distribution differs in more than the installed size")
    return problems


def main(arguments):
    if len(arguments) != 3:
        print(__doc__.strip().splitlines()[4].strip(), file=sys.stderr)
        return 2
    problems = compare(*arguments)
    for problem in problems:
        print(f"compare-pkg: {problem}", file=sys.stderr)
    if problems:
        print(f"compare-pkg: {len(problems)} differences", file=sys.stderr)
        return 1
    print("compare-pkg: the package holds the signed bundle, and is the workflow's but for the signatures")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
