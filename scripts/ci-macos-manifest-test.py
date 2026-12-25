#!/usr/bin/env python3
"""What the job that signs the macOS update manifest does before it signs
(docs/release-ci.md, "macOS"), tried with keys made here and a GitHub that
is not there.

    python3 -I -B scripts/ci-macos-manifest-test.py

scripts/release-wait-macos-signed.sh, with stand-ins for `gh`, `curl` and
`sleep`: it takes the packages' SHA-256 from the log of the job that signed
them, as scripts/release-sign-macos.sh ends it, and from nothing that is not
exactly that. Then scripts/release-sign-macos-manifest.sh: it signs a
manifest for the packages that job signed, and for no others. Needs bash,
openssh and perl's shasum; asks nothing outside this machine. A few seconds,
most of them the keys.
"""

import hashlib
import os
import shutil
import subprocess
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
JOB = "macOS: signed"
VERSION = "1.2.3"
PACKAGE = f"tsubame-{VERSION}-macos-arm64.pkg"
UNINSTALLER = "tsubame-uninstall.pkg"
MANIFEST = "tsubame-update-macos.json"

# `gh api`: the run's jobs, as the script's --jq gives them, and how many
# artifacts of the name there are.
GH = """#!/bin/bash
case "$*" in
    *"/jobs?filter=latest"*) cat "$STAND_IN/jobs" ;;
    *"/artifacts?name=macos-signed "*) echo 1 ;;
    *) echo "gh $*: not expected" >&2; exit 2 ;;
esac
"""
# `curl`: the log of job 42, once it was asked for as often as "late" says.
CURL = """#!/bin/bash
while [ $# -gt 1 ]; do
    [ "$1" != --output ] || to=$2
    shift
done
[ "$1" = https://api.github.com/repos/owner/name/actions/jobs/42/logs ] || { echo "curl $1: not expected" >&2; exit 2; }
late=$(cat "$STAND_IN/late")
echo $((late - 1)) > "$STAND_IN/late"
[ "$late" -le 0 ] || { echo "curl: (22) The requested URL returned error: 404" >&2; exit 22; }
cp "$STAND_IN/log" "$to"
"""

wrong = 0


def check(what, right, output=""):
    global wrong
    print(f"{'ok' if right else 'WRONG'}: {what}")
    if not right:
        wrong += 1
        print(output)


def sums(folder):
    lines = []
    for name in (PACKAGE, UNINSTALLER):
        with open(f"{folder}/{name}", "rb") as file:
            lines.append(f"{hashlib.sha256(file.read()).hexdigest()}  {name}\n")
    return "".join(lines)


def signed(folder, package):
    """macos-sign's artifact, with a SHA256SUMS that fits its files."""
    os.mkdir(folder)
    for name, data in ((PACKAGE, package), (UNINSTALLER, b"uninstaller")):
        with open(f"{folder}/{name}", "wb") as file:
            file.write(data)
    with open(f"{folder}/SHA256SUMS", "w") as file:
        file.write(sums(folder))


def printed(folder):
    """The end of release-sign-macos.sh, which needs a Mac before it: what
    it prints for the packages in `folder`."""
    with open(f"{ROOT}/scripts/release-sign-macos.sh") as file:
        script = file.read()
    begin = script.index('(cd "$out" && shasum')
    done = subprocess.run(
        ["bash", "-euo", "pipefail", "-c", f"out=$1 signed_pkg=$2 signed_uninstaller=$3\n{script[begin:]}", "-", folder, PACKAGE, UNINSTALLER],
        env={"PATH": os.environ["PATH"]}, check=True, capture_output=True, text=True,
    )
    return done.stdout


def log(text):
    """As GitHub gives a job's log: each line after its time, with the
    colours of the commands."""
    lines = ["\x1b[36;1mscripts/release-sign-macos.sh --version 1.2.3\x1b[0m", *text.splitlines(), "Uploaded"]
    return "\ufeff" + "".join(f"2026-01-02T03:04:05.6789012Z {line}\r\n" for line in lines)


def main():
    work = tempfile.mkdtemp()
    try:
        wait(work)
        sign(work)
    finally:
        shutil.rmtree(work)
    return 1 if wrong else 0


def wait(work):
    signed(f"{work}/right", b"package")
    right = printed(f"{work}/right")
    line = right.splitlines()[-1]
    expected = "sha256sums=" + sums(f"{work}/right").replace("\n", ";") + "\n"
    os.mkdir(f"{work}/bin")
    for name, text in (("gh", GH), ("curl", CURL), ("sleep", "#!/bin/bash\n")):
        with open(f"{work}/bin/{name}", "w") as file:
            file.write(text)
        os.chmod(f"{work}/bin/{name}", 0o755)

    def run(jobs, text, late=0):
        for name, data in (("jobs", jobs), ("log", text), ("late", f"{late}\n"), ("output", "")):
            with open(f"{work}/{name}", "w", newline="") as file:
                file.write(data)
        done = subprocess.run(
            ["bash", f"{ROOT}/scripts/release-wait-macos-signed.sh", JOB, "macos-signed"],
            env={
                "PATH": f"{work}/bin:{os.environ['PATH']}", "STAND_IN": work, "GH_TOKEN": "none", "GITHUB_REPOSITORY": "owner/name",
                "GITHUB_RUN_ID": "1", "GITHUB_OUTPUT": f"{work}/output",
            },
            capture_output=True, text=True,
        )
        with open(f"{work}/output") as file:
            return done.returncode, file.read(), done.stdout + done.stderr

    good = "completed success 42\n"
    for what, jobs, text, late in (
        ("the SHA-256 of what the job signed", good, log(right), 0),
        ("a log that comes late", good, log(right), 3),
    ):
        code, output, said = run(jobs, text, late)
        check(what, code == 0 and output == expected, f"{code} {output!r}\n{said}")
    for what, jobs, text, late in (
        ("a job that failed", "completed failure 42\n", log(right), 0),
        ("two jobs of the name", good + "completed success 43\n", log(right), 0),
        ("a log that never comes", good, log(right), 1000),
        ("a log without the line", good, log(right.replace(line + "\n", "")), 0),
        ("a log with the line twice", good, log(f"{right}{line}\n"), 0),
        ("the line within another", good, log(right.replace(line, f"echo {line}")), 0),
        ("the line without a package", good, log(right.replace(line, "signed packages: ;")), 0),
        ("the line with something after it", good, log(right.replace(line, f"{line} more")), 0),
    ):
        code, output, said = run(jobs, text, late)
        check(f"{what}: refused", code == 1 and output == "" and "::error::" in said, f"{code} {output!r}\n{said}")


def sign(work):
    subprocess.run([f"{ROOT}/scripts/release-stand-in-keys.sh", f"{work}/keys", f"{work}/stand-in"], check=True, capture_output=True)
    with open(f"{work}/keys/ci") as file:
        key = file.read()
    given = sums(f"{work}/right").replace("\n", ";")
    signed(f"{work}/other", b"another package")
    signed(f"{work}/changed", b"package")
    with open(f"{work}/changed/{PACKAGE}", "ab") as file:
        file.write(b"!")

    def run(folder, given):
        out = f"{work}/manifest"
        shutil.rmtree(out, ignore_errors=True)
        done = subprocess.run(
            [
                "bash", f"{ROOT}/scripts/release-sign-macos-manifest.sh", "--version", VERSION, "--mode", "rehearsal",
                "--signed", f"{work}/{folder}", "--out", out, "--stand-in", f"{work}/stand-in",
            ],
            env={"PATH": os.environ["PATH"], "MINIMUM_VERSION": "0.1.0", "UPDATE_CI_KEY": key, **given},
            capture_output=True, text=True,
        )
        return done.returncode, os.path.exists(f"{out}/{MANIFEST}.sig"), done.stdout + done.stderr

    code, there, said = run("right", {"SUMS": given})
    check("a manifest for the packages the job signed", code == 0 and there, said)
    for what, folder, environment in (
        ("other packages, with a SHA256SUMS of their own", "other", {"SUMS": given}),
        ("a package changed after it was listed", "changed", {"SUMS": given}),
        ("packages nothing is known of", "right", {}),
        ("an empty list", "right", {"SUMS": ""}),
    ):
        code, there, said = run(folder, environment)
        check(f"{what}: nothing is signed", code not in (0, 2) and not there, f"{code}\n{said}")


if __name__ == "__main__":
    sys.exit(main())
