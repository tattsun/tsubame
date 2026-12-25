#!/usr/bin/env python3
"""Whether a pull request changes nothing but documentation (docs/ci.md,
"Pull requests that change only documentation").

    python3 -I scripts/ci-docs-only.py [--self-test]

Run in a pull request's checkout, the merge of its head into its base
that GitHub makes (`refs/pull/<n>/merge`, two parents; fetch-depth 2). It
compares that merge with the base, the first parent, so it sees what the
pull request changes against the base as it is now, whatever was merged
into the branch before. It prints `docs-only=true` or `docs-only=false`
for $GITHUB_OUTPUT, and on stderr why.

Documentation here is: Markdown at the top of the repository or under
docs/, and the site (site/). A file of any other kind, a file deleted
(the Windows package copies two of docs/ into itself), or anything this
script cannot read gives `false`: ci.yml then runs all its steps. On
`true` it leaves out those that build and test the code. checks.yml, which
checks the links, the site and the icon, does not ask and runs whole.

What the macOS checks need is another question, with an answer of its own:
scripts/macos-ci-plan.py.
"""

import re
import subprocess
import sys

DOCUMENTATION = re.compile(r"^(?:[^/]+\.md|docs/(?:[^/]+/)*[^/]+\.md|site/.+)$")


def docs_only(changes):
    """(answer, why) for `git diff --name-status --no-renames` lines."""
    if not changes:
        return False, "no changed files seen"
    for line in changes:
        parts = line.split("\t")
        if len(parts) != 2:
            return False, f"a line this script cannot read: {line!r}"
        status, path = parts
        if status not in ("M", "A"):
            return False, f"{path}: status {status} (only added or modified documentation counts)"
        if not DOCUMENTATION.match(path):
            return False, f"{path}: not documentation"
    return True, f"{len(changes)} file(s), all documentation"


def git(*arguments):
    return subprocess.run(["git", *arguments], capture_output=True, text=True, check=True).stdout


def main():
    try:
        parents = git("rev-list", "--parents", "-n", "1", "HEAD").split()
        if len(parents) != 3:
            answer, why = False, "HEAD is not the merge of a pull request into its base"
        else:
            changes = git("diff", "--name-status", "--no-renames", "HEAD^1", "HEAD").splitlines()
            answer, why = docs_only(changes)
            for line in changes:
                print(f"  {line}", file=sys.stderr)
    except (OSError, subprocess.CalledProcessError) as error:
        answer, why = False, f"git failed: {error}"
    print(f"docs-only: {str(answer).lower()} ({why})", file=sys.stderr)
    print(f"docs-only={str(answer).lower()}")
    return 0


def self_test():
    yes = [
        ["M\tREADME.md"],
        ["M\tdocs/ci.md", "A\tdocs/new-page.md", "M\tCONTRIBUTING.md"],
        ["M\tsite/index.html", "A\tsite/picture.png"],
        ["M\tdocs/sub/page.md"],
    ]
    no = [
        [],
        ["M\tcrates/tsubame-core/src/lib.rs"],
        ["M\tdocs/ci.md", "M\t.github/workflows/ci.yml"],
        ["D\tdocs/windows-testing.md"],
        ["R100\tdocs/a.md\tdocs/b.md"],
        ["M\tcrates/tsubame-infer/README.md"],
        ["M\tcrates/tsubame-core/tests/fixtures/mozc-mini/README.md"],
        ["M\tdocs/picture.png"],
        ["M\tpackaging/windows/README.txt"],
        ["M\tsite"],
        ["T\tREADME.md"],
        ["garbage"],
    ]
    for changes in yes:
        assert docs_only(changes)[0], f"self-test: {changes} is documentation only"
    for changes in no:
        assert not docs_only(changes)[0], f"self-test: {changes} was taken for documentation only"
    print("self-test: documentation is told apart from the rest")


if __name__ == "__main__":
    arguments = sys.argv[1:]
    if arguments == ["--self-test"]:
        self_test()
        sys.exit(0)
    sys.exit(main())
