#!/usr/bin/env python3
"""Checks the links between the repository's Markdown files.

    python3 -I scripts/check-links.py [--self-test] [files]

Without file arguments it reads every Markdown file in the repository
that git knows or would add (tracked, or untracked and not ignored). For
every link in them, inline (`[text](target)`, images too), a reference
definition (`[name]: target`) or an HTML `href`/`src`:

* a relative target must name a file or directory in the repository;
* a `#fragment` on a Markdown file (or on the file itself) must be one of
  that file's anchors: a heading, as GitHub makes its id (lower case,
  punctuation and symbols dropped, spaces to hyphens, `-1`, `-2` for a
  repeated heading), or an explicit `<a id="...">` / `<a name="...">`;
* a target outside the repository is an error.

External links (`https:`, `mailto:` and any other scheme) are not
fetched or checked: CI must not depend on other people's servers, and a
pull request should not fail because a page elsewhere moved. Links in
code blocks and code spans are not links and are skipped. Fragments on
files that are not Markdown (`#L10` on source code) are not checked.

`--self-test` first runs the checks on small examples of each mistake
and of GitHub's heading ids, then on the repository. Standard library
only, so that it runs on any runner without installing anything.
"""

import os
import pathlib
import re
import subprocess
import sys
import tempfile
import unicodedata
import urllib.parse

ROOT = pathlib.Path(__file__).resolve().parent.parent

SCHEME = re.compile(r"^[A-Za-z][A-Za-z0-9+.-]*:")
FENCE = re.compile(r"^\s*(`{3,}|~{3,})")
HEADING = re.compile(r"^ {0,3}(#{1,6})[ \t]+(.*?)(?:[ \t]+#+)?[ \t]*$|^ {0,3}(#{1,6})[ \t]*$")
REFERENCE = re.compile(r"^ {0,3}\[[^\]]+\]:[ \t]*(<[^>]*>|\S+)")
HTML_TARGET = re.compile(r"<(?:a|img)\b[^>]*?\b(?:href|src)\s*=\s*[\"']([^\"']+)[\"']", re.IGNORECASE)
HTML_ANCHOR = re.compile(r"<[A-Za-z][^>]*?\b(?:id|name)\s*=\s*[\"']([^\"']+)[\"']")
HTML_TAG = re.compile(r"<[^>]+>")
# A backtick after a backslash is a literal one and opens nothing.
CODE_SPAN = re.compile(r"(?<![\\`])(`+)(.+?)(?<!`)\1(?!`)", re.DOTALL)
INLINE_LINK = re.compile(r"!?\[([^\]]*)\]\([^)]*\)")


def blank(text):
    """The text with every character but line ends replaced by a space,
    so that offsets and line numbers stay where they were."""
    return re.sub(r"[^\n]", " ", text)


def without_fences(text):
    """The file with fenced code blocks blanked out."""
    lines = text.split("\n")
    fence = None
    for i, line in enumerate(lines):
        m = FENCE.match(line)
        if fence is None:
            if m:
                fence = m.group(1)
                lines[i] = ""
        else:
            if m and m.group(1)[0] == fence[0] and len(m.group(1)) >= len(fence) \
                    and line.strip() == m.group(1):
                fence = None
            lines[i] = ""
    return "\n".join(lines)


def without_code(text):
    """The file with fenced code blocks and code spans blanked out."""
    text = without_fences(text)
    # A code span does not cross a blank line (a paragraph's end).
    return CODE_SPAN.sub(
        lambda m: blank(m.group(0)) if "\n\n" not in m.group(0) else m.group(0), text)


def heading_text(raw):
    """A heading's text as GitHub renders it, before its id is made."""
    spans = []

    def keep(m):
        spans.append(m.group(2).strip())
        return "\0%d\0" % (len(spans) - 1)

    text = CODE_SPAN.sub(keep, raw)
    text = INLINE_LINK.sub(lambda m: m.group(1), text)
    text = HTML_TAG.sub("", text)
    text = text.replace("*", "")
    text = re.sub(r"(?<![^\W_])_+|_+(?![^\W_])", "", text)
    return re.sub(r"\0(\d+)\0", lambda m: spans[int(m.group(1))], text).strip()


def slug(text):
    """GitHub's id for a heading with this rendered text (github-slugger):
    lower case; letters, marks, numbers, `_`, `-` and spaces kept, the
    rest dropped; spaces become hyphens."""
    out = []
    for c in text.lower():
        cat = unicodedata.category(c)
        if c in " -" or cat[0] in "LMN" or cat == "Pc":
            out.append("-" if c == " " else c)
    return "".join(out)


def anchors_of(text):
    """Every fragment a link may name in this Markdown text."""
    found = set()
    seen = {}
    for line in without_fences(text).split("\n"):
        m = HEADING.match(line)
        if m and m.group(1):
            base = slug(heading_text(m.group(2)))
            n = seen.get(base, 0)
            seen[base] = n + 1
            # A later heading with the id of an earlier one gets the
            # first free -N.
            candidate = base if n == 0 else "%s-%d" % (base, n)
            while candidate in found:
                n += 1
                seen[base] = n + 1
                candidate = "%s-%d" % (base, n)
            found.add(candidate)
        for a in HTML_ANCHOR.findall(line):
            found.add(a)
    return found


def destination(text, start):
    """The link destination that starts at `start` (just after `(`), or
    None: `<...>`, or up to the first space or the `)` that balances."""
    i = start
    while i < len(text) and text[i] in " \t":
        i += 1
    if i < len(text) and text[i] == "<":
        end = text.find(">", i)
        return None if end < 0 else text[i + 1:end]
    depth = 0
    j = i
    while j < len(text):
        c = text[j]
        if c == "\\":
            j += 2
            continue
        if c in " \t\n":
            break
        if c == "(":
            depth += 1
        elif c == ")":
            if depth == 0:
                break
            depth -= 1
        j += 1
    return text[i:j] if j > i else None


def links_of(text):
    """(line number, target) for every link in this Markdown text."""
    plain = without_code(text)
    found = []

    def line_of(offset):
        return plain.count("\n", 0, offset) + 1

    for m in re.finditer(r"\]\(", plain):
        target = destination(plain, m.end())
        if target is not None:
            found.append((line_of(m.start()), target))
    previous = ""
    for number, line in enumerate(plain.split("\n"), 1):
        # A definition cannot interrupt a paragraph: `[ and ]: 「 」` on a
        # continuation line is text.
        m = REFERENCE.match(line)
        if m and (not previous.strip() or REFERENCE.match(previous)):
            found.append((number, m.group(1).strip("<>")))
        previous = line
        for target in HTML_TARGET.findall(line):
            found.append((number, target))
    return found


class Checker:
    def __init__(self, root):
        self.root = pathlib.Path(root).resolve()
        self.anchors = {}

    def anchors_in(self, path):
        if path not in self.anchors:
            self.anchors[path] = anchors_of(path.read_text(encoding="utf-8"))
        return self.anchors[path]

    def check_file(self, path):
        """Error messages (line, text) for the links of one file."""
        errors = []
        text = path.read_text(encoding="utf-8")
        for number, target in links_of(text):
            problem = self.check_target(path, target)
            if problem:
                errors.append((number, "%s: %s" % (target, problem)))
        return errors

    def check_target(self, source, target):
        if SCHEME.match(target) or target.startswith("//"):
            return None
        path_part, _, fragment = target.partition("#")
        path_part = urllib.parse.unquote(path_part.split("?", 1)[0])
        if not path_part:
            resolved = source
        elif path_part.startswith("/"):
            resolved = self.root / path_part.lstrip("/")
        else:
            resolved = source.parent / path_part
        resolved = pathlib.Path(os.path.normpath(resolved))
        try:
            resolved.relative_to(self.root)
        except ValueError:
            return "points outside the repository"
        if not resolved.exists():
            return "no such file or directory"
        if fragment and resolved.is_file() and resolved.suffix.lower() == ".md":
            if urllib.parse.unquote(fragment) not in self.anchors_in(resolved):
                return "no heading or anchor #%s in %s" % (
                    fragment, resolved.relative_to(self.root).as_posix())
        return None


def markdown_files(root):
    out = subprocess.run(
        ["git", "-C", str(root), "ls-files", "-z", "--cached", "--others",
         "--exclude-standard", "--", "*.md", "*.MD"],
        check=True, capture_output=True).stdout.decode("utf-8")
    return sorted({root / p for p in out.split("\0") if p and (root / p).is_file()})


def run(root, files):
    checker = Checker(root)
    count = 0
    annotate = os.environ.get("GITHUB_ACTIONS") == "true"
    for path in files:
        path = pathlib.Path(path).resolve()
        for number, message in checker.check_file(path):
            rel = path.relative_to(checker.root).as_posix()
            if annotate:
                print("::error file=%s,line=%d,title=Broken link::%s" % (rel, number, message))
            print("%s:%d: broken link %s" % (rel, number, message))
            count += 1
    return count


def self_test():
    cases = [
        ("Goals", "goals"),
        ("Two lanes", "two-lanes"),
        ("Windows' controls, drawn in Windows 11's look", "windows-controls-drawn-in-windows-11s-look"),
        ("`unsafe`", "unsafe"),
        ("Choosing the look (TSU-53)", "choosing-the-look-tsu-53"),
        ("The user's data: user dictionary, learning", "the-users-data-user-dictionary-learning"),
        ("`tsubame-host` and *its* [protocol](x.md)", "tsubame-host-and-its-protocol"),
        ("snake_case `a_b` and _emphasis_", "snake_case-a_b-and-emphasis"),
        ("インストール（x64）", "インストールx64"),
        ("1. 使い方 — はじめに", "1-使い方--はじめに"),
        ("Latency → 2 ms", "latency--2-ms"),
        ('<a id="x"></a>With an anchor', "with-an-anchor"),
    ]
    for raw, want in cases:
        got = slug(heading_text(raw))
        assert got == want, "slug(%r) = %r, want %r" % (raw, got, want)

    doc = "\n".join([
        "# Title",
        "## Repeated",
        "## Repeated",
        "```sh",
        "# not a heading",
        "```",
        '1. <a id="item"></a>**An item**',
        "## Repeated-1",
    ])
    anchors = anchors_of(doc)
    assert anchors == {"title", "repeated", "repeated-1", "item", "repeated-1-1"}, anchors

    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        (root / "docs").mkdir()
        (root / "docs" / "a.md").write_text("# A\n\n## Some part\n", encoding="utf-8")
        (root / "code.rs").write_text("fn main() {}\n", encoding="utf-8")
        good = "\n".join([
            "# Top",
            "[a](docs/a.md) [part](docs/a.md#some-part) [self](#top)",
            "[dir](docs/) [code](code.rs#L1) [web](https://example.com/x#y)",
            "[mail](mailto:someone@example.com) ![img](<docs/a.md>)",
            '[ref]: docs/a.md#a',
            '<a href="docs/a.md#some-part">html</a>',
            "`[not](a-link.md)`",
            "```",
            "[not](either.md)",
            "```",
            "[parens](docs/a.md#some-part \"title\")",
        ])
        (root / "good.md").write_text(good, encoding="utf-8")
        assert Checker(root).check_file(root / "good.md") == [], Checker(root).check_file(root / "good.md")
        bad = "\n".join([
            "# Top",
            "[missing](docs/b.md)",
            "[anchor](docs/a.md#no-such-part)",
            "[self](#nowhere)",
            "[out](../../etc/passwd)",
            "",
            "[ref]: docs/a.md#gone",
            '<a href="nothing.md">x</a>',
            "text, and on the next line",
            "[ and ]: not a definition",
        ])
        (root / "bad.md").write_text(bad, encoding="utf-8")
        errors = Checker(root).check_file(root / "bad.md")
        lines = [n for n, _ in errors]
        assert lines == [2, 3, 4, 5, 7, 8], errors
    print("self-test passed")


def main(argv):
    args = argv[1:]
    if args and args[0] == "--self-test":
        self_test()
        args = args[1:]
    files = [pathlib.Path(a) for a in args] if args else markdown_files(ROOT)
    if not files:
        print("no Markdown files found", file=sys.stderr)
        return 1
    broken = run(ROOT, files)
    if broken:
        print("%d broken link(s) in %d file(s) checked" % (broken, len(files)))
        return 1
    print("links checked in %d Markdown files: all resolve" % len(files))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
