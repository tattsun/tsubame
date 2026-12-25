#!/usr/bin/env python3
"""Lets Cargo reuse a build that a cache restored (docs/ci.md, "Build caches").

    python3 -I -B scripts/ci-build-cache.py record  <directory>
    python3 -I -B scripts/ci-build-cache.py restore <directory>
    python3 -I -B scripts/ci-build-cache.py --self-test

Cargo builds a package again when one of its source files is newer than
what was built from it, and a checkout makes every file new. `record`,
before a build directory is saved, writes into it which content every file
of the checkout had (Git's own hashes, from the index). `restore`, after
the directory was restored into another checkout, compares: a file with the
content it was built from gets an old time, so that Cargo sees no change;
every other file keeps the time of the checkout, newer than the build, so
Cargo builds what depends on it. Without a record, or with one that cannot
be read, every file stays new and everything is built.

Everything else that decides whether a build is current (the compiler, the
flags, the profile, the features, the lock file, environment variables a
build script asked about) Cargo compares by itself.
"""

import json
import os
import subprocess
import sys
import tempfile

RECORD = "ci-sources.json"
# Any time before the first build; not 0, which some tools take for "none".
OLD = 978307200  # 2001-01-01
# Not in Git, but a build script reads its time where the model's runtime is
# built: scripts/fetch-llama.sh writes it, always with the pin's own text.
# Not there in a job that does not fetch llama.cpp.
UNTRACKED = ("third_party/llama.cpp.verified",)


def sources():
    """Path to content, for every file of the checkout that Git tracks."""
    listed = subprocess.run(["git", "ls-files", "-s", "-z"], stdout=subprocess.PIPE, check=True).stdout.decode("utf-8")
    found = {}
    for entry in filter(None, listed.split("\0")):
        about, path = entry.split("\t", 1)
        found[path] = about.split()[1]
    for path in UNTRACKED:
        if os.path.isfile(path):
            with open(path, encoding="utf-8") as file:
                found[path] = file.read()
    return found


def record(directory):
    with open(os.path.join(directory, RECORD), "w", encoding="utf-8") as file:
        json.dump(sources(), file)


def restore(directory):
    """(files given an old time, files left as they are)."""
    try:
        with open(os.path.join(directory, RECORD), encoding="utf-8") as file:
            built = json.load(file)
    except (OSError, ValueError):
        return 0, len(sources())
    old = new = 0
    for path, content in sources().items():
        if built.get(path) == content and os.path.isfile(path) and not os.path.islink(path):
            os.utime(path, (OLD, OLD))
            old += 1
        else:
            new += 1
    return old, new


def self_test():
    with tempfile.TemporaryDirectory() as root:
        os.chdir(root)
        git = ["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid"]

        def write(path, text):
            with open(path, "w", encoding="utf-8") as file:
                file.write(text)

        subprocess.run([*git, "init", "-q"], check=True)
        for name in ("same", "changed", "gone"):
            write(name, name)
        subprocess.run([*git, "add", "-A"], check=True)
        os.mkdir("target")
        assert restore("target") == (0, 3), "without a record every file stays new"
        record("target")
        write("changed", "something else")
        write("added", "added")
        os.unlink("gone")
        subprocess.run([*git, "add", "-A", "same", "changed", "added", "gone"], check=True)
        found = restore("target")
        assert found == (1, 2), found
        assert os.stat("same").st_mtime == OLD
        assert os.stat("changed").st_mtime > OLD and os.stat("added").st_mtime > OLD
        write(os.path.join("target", RECORD), "{")
        assert restore("target")[0] == 0, "a broken record was believed"
        os.chdir("/")
    print("ci-build-cache.py: self-test passed")
    return 0


def main(arguments):
    if arguments == ["--self-test"]:
        return self_test()
    if len(arguments) != 2 or arguments[0] not in ("record", "restore"):
        raise SystemExit(__doc__)
    if arguments[0] == "record":
        record(arguments[1])
    else:
        old, new = restore(arguments[1])
        print(f"{old} files are as they were built, {new} are not")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
