#!/usr/bin/env python3
"""A stand-in for the GitHub CLI, for tests of the scripts that sign the
update manifest by hand (scripts/ci-owner-signing.sh): the subcommands they
use, answered from a directory instead of GitHub, as gh answers them.

The directory is $GH_STAND_IN:

    releases/<tag>/          a release's files
    releases/<tag>.draft     present: the release is a draft
    latest                   the tag of the release published last (absent:
                             none is published)
    created                  every release's createdAt
    attestations             one line per attestation: the file's SHA-256,
                             the run's ref, the commit (source and workflow)
    calls                    every call, one per line (written here)

Commands:

    gh attestation verify --help
    gh attestation verify <file> --repo R --signer-workflow W --source-ref REF
                          --source-digest C --signer-digest C --deny-self-hosted-runners
    gh release view [<tag>] -R R --json <fields> [--jq <expression>]
    gh release download <tag> -R R -D <dir> -p <pattern>...
    gh release upload <tag> <file>... -R R [--clobber]

--jq takes only the expressions the scripts use (JQ below). Anything else
fails with exit code 2, so that a script asking for something new is
noticed here, not answered wrongly.
"""

import fnmatch
import hashlib
import json
import os
import shutil
import sys

REPOSITORY = "tattsun/tsubame"
WORKFLOW = REPOSITORY + "/.github/workflows/release.yml"

JQ = {
    ".tagName": lambda r: r["tagName"],
    ".createdAt": lambda r: r["createdAt"],
    ".isDraft": lambda r: r["isDraft"],
    '[.assets[].name] | join(" ")': lambda r: " ".join(a["name"] for a in r["assets"]),
    '(.isDraft|tostring) + " " + ([.assets[].name] | join(" "))':
        lambda r: ("true" if r["isDraft"] else "false") + " " + " ".join(a["name"] for a in r["assets"]),
}


def fail(message, code=1):
    print(message, file=sys.stderr)
    sys.exit(code)


def options(args, valued, flags=()):
    """The positional arguments, the valued options (a list each) and the
    flags given."""
    positional, values, given = [], {}, set()
    i = 0
    while i < len(args):
        arg = args[i]
        if arg in valued:
            if i + 1 >= len(args):
                fail(f"flag needs an argument: {arg}")
            values.setdefault(arg, []).append(args[i + 1])
            i += 2
        elif arg in flags:
            given.add(arg)
            i += 1
        elif arg.startswith("-"):
            fail(f"stand-in gh: unknown flag {arg}", 2)
        else:
            positional.append(arg)
            i += 1
    return positional, values, given


def one(values, name):
    found = values.get(name, [])
    if len(found) != 1:
        fail(f"stand-in gh: {name} given {len(found)} times", 2)
    return found[0]


def repository(values):
    if one(values, "-R" if "-R" in values else "--repo") != REPOSITORY:
        fail("stand-in gh: another repository", 2)


def sha256(path):
    with open(path, "rb") as f:
        return hashlib.sha256(f.read()).hexdigest()


def release(root, tag):
    folder = os.path.join(root, "releases", tag)
    if not os.path.isdir(folder):
        fail("release not found")
    with open(os.path.join(root, "created")) as f:
        created = f.read().strip()
    names = sorted(os.listdir(folder))
    return folder, {
        "tagName": tag,
        "isDraft": os.path.exists(folder + ".draft"),
        "createdAt": created,
        "assets": [{"name": n, "size": os.path.getsize(os.path.join(folder, n))} for n in names],
    }


def latest(root):
    path = os.path.join(root, "latest")
    if not os.path.exists(path):
        fail("release not found")
    with open(path) as f:
        return f.read().strip()


def attestation(root, args):
    if args == ["--help"]:
        print("Usage:  gh attestation verify [<file-path>] [--owner | --repo] [flags]")
        print("      --source-digest string   the digest of the commit that built the file")
        return
    valued = ["--repo", "--signer-workflow", "--source-ref", "--source-digest", "--signer-digest"]
    positional, values, given = options(args, valued, ["--deny-self-hosted-runners"])
    if len(positional) != 1 or "--deny-self-hosted-runners" not in given:
        fail("stand-in gh: attestation verify <file> with --deny-self-hosted-runners", 2)
    repository(values)
    if one(values, "--signer-workflow") != WORKFLOW:
        fail("stand-in gh: another workflow", 2)
    wanted = (sha256(positional[0]), one(values, "--source-ref"), one(values, "--source-digest"))
    if one(values, "--signer-digest") != wanted[2]:
        fail("stand-in gh: the workflow's commit differs from the source's", 2)
    path = os.path.join(root, "attestations")
    lines = open(path).read().split("\n") if os.path.exists(path) else []
    if any(tuple(line.split()) == wanted for line in lines):
        print(f"Loaded digest sha256:{wanted[0]} for file://{positional[0]}")
        print("Verification succeeded!")
        return
    fail(f"Verification failed: no attestation of sha256:{wanted[0]} from {wanted[1]} at {wanted[2]}")


def view(root, args):
    positional, values, _ = options(args, ["-R", "--json", "--jq"])
    repository(values)
    if len(positional) > 1:
        fail("stand-in gh: one tag at most", 2)
    tag = positional[0] if positional else latest(root)
    _, record = release(root, tag)
    fields = one(values, "--json").split(",")
    for field in fields:
        if field not in record:
            fail(f"stand-in gh: --json {field}", 2)
    record = {k: record[k] for k in fields}
    if "--jq" in values:
        expression = one(values, "--jq")
        if expression not in JQ:
            fail(f"stand-in gh: --jq {expression}", 2)
        value = JQ[expression](record)
        print(json.dumps(value) if isinstance(value, bool) else value)
    else:
        print(json.dumps(record, indent=2))


def download(root, args):
    positional, values, _ = options(args, ["-R", "-D", "-p"])
    repository(values)
    if len(positional) != 1:
        fail("stand-in gh: download <tag>", 2)
    folder, record = release(root, positional[0])
    target = one(values, "-D")
    os.makedirs(target, exist_ok=True)
    names = set()
    for pattern in values.get("-p", []):
        matched = [a["name"] for a in record["assets"] if fnmatch.fnmatchcase(a["name"], pattern)]
        if not matched:
            fail("no assets match the file pattern")
        names.update(matched)
    for name in sorted(names):
        destination = os.path.join(target, name)
        if os.path.exists(destination):
            fail(f"{destination} already exists (use `--clobber` to overwrite file or `--skip-existing` to skip file)")
        shutil.copyfile(os.path.join(folder, name), destination)


def upload(root, args):
    positional, values, given = options(args, ["-R"], ["--clobber"])
    repository(values)
    if len(positional) < 2:
        fail("stand-in gh: upload <tag> <file>...", 2)
    folder, record = release(root, positional[0])
    present = {a["name"] for a in record["assets"]}
    for path in positional[1:]:
        name = os.path.basename(path)
        if name in present and "--clobber" not in given:
            fail(f"asset under the same name already exists: [{name}]")
    for path in positional[1:]:
        shutil.copyfile(path, os.path.join(folder, os.path.basename(path)))


def main(args):
    # gh writes LF line ends, also on Windows: a CR would stay in a shell's
    # $(gh ...).
    sys.stdout.reconfigure(newline="\n")
    sys.stderr.reconfigure(newline="\n")
    root = os.environ.get("GH_STAND_IN")
    if not root:
        fail("stand-in gh: GH_STAND_IN is not set", 2)
    with open(os.path.join(root, "calls"), "a") as f:
        f.write("gh " + " ".join(args) + "\n")
    commands = {
        ("attestation", "verify"): attestation,
        ("release", "view"): view,
        ("release", "download"): download,
        ("release", "upload"): upload,
    }
    command = commands.get(tuple(args[:2]))
    if not command:
        fail(f"stand-in gh: {' '.join(args[:2])}", 2)
    command(root, args[2:])


if __name__ == "__main__":
    main(sys.argv[1:])
