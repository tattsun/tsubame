#!/usr/bin/env python3
"""Checks the links between the repository's Markdown files, and the
official site's (site/).

    python3 -I scripts/check-links.py [--self-test] [files]

Without file arguments it reads every Markdown file in the repository
that git knows or would add (tracked, or untracked and not ignored), and
every file under site/. For every link in the Markdown files, inline
(`[text](target)`, images too), a reference definition (`[name]: target`)
or an HTML `href`/`src`:

* a relative target must name a file or directory in the repository;
* a `#fragment` on a Markdown file (or on the file itself) must be one of
  that file's anchors: a heading, as GitHub makes its id (lower case,
  punctuation and symbols dropped, spaces to hyphens, `-1`, `-2` for a
  repeated heading), or an explicit `<a id="...">` / `<a name="...">`;
  on a page of the site, one of its `id`s;
* a target outside the repository is an error.

The site is published alone, at an address that is not the server's root
(`/tsubame/`), and promises to load nothing from anywhere else
(docs/site.md). So in its pages and SVG images (every `href` and `src`)
and style sheets (`url()`, `@import`):

* a relative target must name a file in site/ (a directory: one with an
  `index.html`), and a `#fragment` an `id` of that page;
* a target starting with `/` is an error: it would leave `/tsubame/`;
* only a link one follows (`<a href>`) may point elsewhere: anything a
  page loads by itself (a style sheet, an icon, an image, a script, a
  font) must come from site/;
* every page carries the Content-Security-Policy with `default-src
  'none'`, which makes a browser refuse the rest, and names no source
  but `'self'` and `'none'` (no other site, no inline script);
* a page's download links agree: a release's file is linked from that
  release, each kind of file (its name without the version) from one
  release, a file name the text shows is one the page links, and the
  release page it links and every `v1.2.3` in its text are the newest
  release it links files from, but for one in an element with
  `data-as-of`, which says what was measured or recorded with that
  version: it may be older, not newer; a page that links no release's
  file links no release's page and shows no other `v1.2.3` either
  (docs/site.md, "On each release");
* no file is a symbolic link (the upload to GitHub Pages follows them).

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

# The directory GitHub Pages publishes (.github/workflows/pages.yml).
# Its pages, images (SVG, which can load things too) and style sheets are
# read.
SITE = "site"
HTML_COMMENT = re.compile(r"<!--.*?-->", re.DOTALL)
TAG = re.compile(r"<([A-Za-z][A-Za-z0-9-]*)\b((?:[^>\"']|\"[^\"]*\"|'[^']*')*)>")
ATTRIBUTE = re.compile(r"""([A-Za-z_:][-A-Za-z0-9_:.]*)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+))""")
CSS_TARGET = re.compile(r"""url\(\s*(?:"([^"]*)"|'([^']*)'|([^)\s]*))\s*\)|@import\s+(?:"([^"]*)"|'([^']*)')""")
CSP = re.compile(r"""<meta\b[^>]*http-equiv\s*=\s*["']Content-Security-Policy["'][^>]*content\s*=\s*["'][^"']*default-src\s+'none'""", re.IGNORECASE)
CSP_CONTENT = re.compile(r"""<meta\b[^>]*http-equiv\s*=\s*["']Content-Security-Policy["'][^>]*content\s*=\s*(?:"([^"]*)"|'([^']*)')""", re.IGNORECASE)
# The only sources the site's policy names: its own files, or nothing.
CSP_SOURCES = ("'self'", "'none'")

# The download links: a release's files and its page on GitHub, and the
# file names and versions the page's text shows. ASCII: Japanese has no
# spaces around them, and `最新版はv1.2.3です` shows a version as well.
RELEASE_FILE = re.compile(r"^https://github\.com/[^/]+/[^/]+/releases/download/([^/?#]+)/([^/?#]+)$")
RELEASE_PAGE = re.compile(r"^https://github\.com/[^/]+/[^/]+/releases/tag/([^/?#]+)$")
VERSIONED_FILE = re.compile(r"(?<![\w.-])([A-Za-z]\w*)-(\d+\.\d+\.\d+)-([\w-]+\.(?:msi|pkg))(?![\w.-])", re.ASCII)
VERSION_TEXT = re.compile(r"(?<![\w.])v\d+\.\d+\.\d+(?![\w.])", re.ASCII)
# What stays true of an older version: a figure, a recording.
AS_OF = re.compile(r"<(\w+)\b[^>]*\sdata-as-of\b[^>]*>.*?</\1\s*>", re.DOTALL)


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
            text = path.read_text(encoding="utf-8")
            self.anchors[path] = ids_of(text) if path.suffix.lower() == ".html" else anchors_of(text)
        return self.anchors[path]

    def check_file(self, path):
        """Error messages (line, text) for the links of one file."""
        if path.is_relative_to(self.root / SITE):
            return self.check_site_file(path)
        errors = []
        text = path.read_text(encoding="utf-8")
        for number, target in links_of(text):
            problem = self.check_target(path, target)
            if problem:
                errors.append((number, "broken link %s: %s" % (target, problem)))
        return errors

    def check_site_file(self, path):
        """Error messages (line, text) for one file of the site."""
        if path.is_symlink():
            return [(1, "a symbolic link in the site (the upload follows it)")]
        suffix = path.suffix.lower()
        if suffix not in (".html", ".svg", ".css"):
            return []
        text = path.read_text(encoding="utf-8")
        errors = []
        if suffix == ".html":
            if not CSP.search(HTML_COMMENT.sub("", text)):
                errors.append((1, "a page of the site without the Content-Security-Policy `default-src 'none'`"))
            errors += csp_errors(text) + release_errors(text)
            targets = html_targets(text)
        elif suffix == ".svg":
            # Links, and the style sheet's `url()`s: in a <style> or in an
            # attribute such as fill="url(#gradient)".
            targets = html_targets(text) + [(number, "url", target) for number, target in css_targets(text)]
        else:
            targets = [(number, "url", target) for number, target in css_targets(text)]
        for number, tag, target in targets:
            problem = self.check_site_target(path, tag, target)
            if problem:
                errors.append((number, "%s: %s" % (target, problem)))
        return errors

    def check_site_target(self, source, tag, target):
        if SCHEME.match(target) or target.startswith("//"):
            if tag == "a":
                return None
            return "loaded from outside the site; the site loads nothing from anywhere else"
        if target.startswith("/"):
            return "starts at the server's root, which is not the site's (it is served under /tsubame/): use a relative link"
        site = self.root / SITE
        path_part, _, fragment = target.partition("#")
        path_part = urllib.parse.unquote(path_part.split("?", 1)[0])
        resolved = pathlib.Path(os.path.normpath(source.parent / path_part)) if path_part else source
        try:
            resolved.relative_to(site)
        except ValueError:
            return "points outside the site, which is published alone"
        if resolved.is_dir():
            resolved = resolved / "index.html"
        if not resolved.is_file():
            return "no such file in the site"
        if fragment and resolved.suffix.lower() == ".html":
            if urllib.parse.unquote(fragment) not in self.anchors_in(resolved):
                return "no id #%s in %s" % (fragment, resolved.relative_to(self.root).as_posix())
        return None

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
        if fragment and resolved.is_file() and resolved.suffix.lower() in (".md", ".html"):
            if urllib.parse.unquote(fragment) not in self.anchors_in(resolved):
                return "no heading or anchor #%s in %s" % (
                    fragment, resolved.relative_to(self.root).as_posix())
        return None


def html_targets(text):
    """(line number, tag, target) for every `href` and `src` in an HTML
    page, outside comments."""
    plain = HTML_COMMENT.sub(lambda m: blank(m.group(0)), text)
    found = []
    for tag in TAG.finditer(plain):
        for attribute in ATTRIBUTE.finditer(tag.group(2)):
            if attribute.group(1).lower() in ("href", "src"):
                target = next(g for g in attribute.groups()[1:] if g is not None)
                found.append((plain.count("\n", 0, tag.start()) + 1, tag.group(1).lower(), target))
    return found


def csp_errors(text):
    """(line, message) for every source in a page's Content-Security-Policy
    other than 'self' and 'none': no other site, no inline script or
    style, no `data:`."""
    plain = HTML_COMMENT.sub(lambda m: blank(m.group(0)), text)
    errors = []
    for m in CSP_CONTENT.finditer(plain):
        policy = m.group(1) if m.group(1) is not None else m.group(2)
        for directive in policy.split(";"):
            words = directive.split()
            for source in words[1:]:
                if source not in CSP_SOURCES:
                    errors.append((plain.count("\n", 0, m.start()) + 1,
                                   "the Content-Security-Policy allows %s for %s: the site's policy names only 'self' and 'none'"
                                   % (source, words[0])))
    return errors


def release_errors(text):
    """(line, message) for download links of a page that disagree, so that
    a release changed in one place but not in another is caught
    (docs/site.md, "On each release"):

    * a file's name holds the version of the release it is linked from;
    * every link to one kind of file (its name without the version)
      names the same release;
    * a versioned file name the text shows is one the page links;
    * every link to a release's page names the same release, the newest
      one the page links files from, and so does every `v1.2.3` in the
      text, but for those in an element with `data-as-of`, which are no
      newer;
    * a page that links no release's file links no release's page and
      shows no other `v1.2.3` and no versioned file name: it stays true
      whichever release is the latest, and when there is none.

    Different kinds of file may come from different releases: the Mac
    file stays on the previous release until a later Mac part is
    published."""
    plain = HTML_COMMENT.sub(lambda m: blank(m.group(0)), text)
    errors = []

    def line(offset):
        return plain.count("\n", 0, offset) + 1

    files = {}      # file name -> release
    kinds = {}      # kind of file -> {release: first line}
    pages = []      # (line, release)
    for tag in TAG.finditer(plain):
        for attribute in ATTRIBUTE.finditer(tag.group(2)):
            if attribute.group(1).lower() != "href":
                continue
            target = next(g for g in attribute.groups()[1:] if g is not None)
            m = RELEASE_FILE.match(target)
            if m:
                release, name = m.groups()
                versioned = VERSIONED_FILE.fullmatch(name)
                if versioned and release != "v" + versioned.group(2):
                    errors.append((line(tag.start()), "%s: a file of %s linked from release %s"
                                   % (target, "v" + versioned.group(2), release)))
                kind = "%s-*-%s" % (versioned.group(1), versioned.group(3)) if versioned else name
                kinds.setdefault(kind, {}).setdefault(release, line(tag.start()))
                files[name] = release
            m = RELEASE_PAGE.match(target)
            if m:
                pages.append((line(tag.start()), m.group(1)))
    for kind, releases in sorted(kinds.items()):
        if len(releases) > 1:
            errors.append((max(releases.values()), "%s linked from %d releases (%s): one release for each file"
                           % (kind, len(releases), ", ".join(sorted(releases)))))

    def newer(release):
        return tuple(int(n) for n in re.findall(r"\d+", release))

    words = TAG.sub(lambda m: blank(m.group(0)), plain)
    for m in VERSIONED_FILE.finditer(words):
        if m.group(0) not in files:
            errors.append((line(m.start()), "%s named, but the page links no such file" % m.group(0)))
    dated = [m.span() for m in AS_OF.finditer(plain)]
    shown, then = list(pages), []
    for m in VERSION_TEXT.finditer(words):
        inside = any(start <= m.start() < end for start, end in dated)
        (then if inside else shown).append((line(m.start()), m.group(0)))
    if not files:
        errors += [(n, "%s named, but the page links no file of a release" % release) for n, release in shown]
        return sorted(errors)
    newest = max(files.values(), key=newer)
    for n, release in shown:
        if release != newest:
            errors.append((n, "%s named, but the newest release the page links files from is %s"
                           % (release, newest)))
    for n, release in then:
        if newer(release) > newer(newest):
            errors.append((n, "%s named as measured or recorded, but the newest release the page links files from is %s"
                           % (release, newest)))
    return sorted(errors)


def css_targets(text):
    """(line number, target) for every `url()` and `@import` in a style
    sheet, outside comments."""
    plain = re.sub(r"/\*.*?\*/", lambda m: blank(m.group(0)), text, flags=re.DOTALL)
    return [(plain.count("\n", 0, m.start()) + 1, next(g for g in m.groups() if g is not None))
            for m in CSS_TARGET.finditer(plain)]


def ids_of(text):
    """Every `id` (and `name`) in an HTML page: the fragments a link may
    name."""
    return set(HTML_ANCHOR.findall(HTML_COMMENT.sub("", text)))


def markdown_files(root):
    out = subprocess.run(
        ["git", "-C", str(root), "ls-files", "-z", "--cached", "--others",
         "--exclude-standard", "--", "*.md", "*.MD"],
        check=True, capture_output=True).stdout.decode("utf-8")
    return sorted({root / p for p in out.split("\0") if p and (root / p).is_file()})


def site_files(root):
    """Every file under site/ that git knows or would add (a symbolic
    link too, so that it is reported)."""
    out = subprocess.run(
        ["git", "-C", str(root), "ls-files", "-z", "--cached", "--others",
         "--exclude-standard", "--", SITE],
        check=True, capture_output=True).stdout.decode("utf-8")
    return sorted({root / p for p in out.split("\0")
                   if p and ((root / p).is_symlink() or (root / p).is_file())})


def run(root, files):
    checker = Checker(root)
    count = 0
    annotate = os.environ.get("GITHUB_ACTIONS") == "true"
    for path in files:
        # Resolved but for the last part: a symbolic link stays one.
        path = pathlib.Path(os.path.abspath(path))
        path = path.parent.resolve() / path.name
        for number, message in checker.check_file(path):
            rel = path.relative_to(checker.root).as_posix()
            if annotate:
                print("::error file=%s,line=%d,title=Link check::%s" % (rel, number, message))
            print("%s:%d: %s" % (rel, number, message))
            count += 1
    return count


def self_test():
    cases = [
        ("Goals", "goals"),
        ("Two lanes", "two-lanes"),
        ("Windows' controls, drawn in Windows 11's look", "windows-controls-drawn-in-windows-11s-look"),
        ("`unsafe`", "unsafe"),
        ("Choosing the look (UTF-16)", "choosing-the-look-utf-16"),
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

        # The site: published alone, under a path, loading nothing from
        # elsewhere.
        site = root / SITE
        (site / "en").mkdir(parents=True)
        csp = """<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'self'">"""
        (site / "style.css").write_text(
            "/* url(https://example.com/commented.woff2) */\n"
            "a { background: url('mark.svg'); }\n", encoding="utf-8")
        (site / "mark.svg").write_text("<svg/>", encoding="utf-8")
        (site / "bad.svg").write_text('<svg><image href="https://example.com/x.png"/></svg>', encoding="utf-8")
        assert [n for n, _ in Checker(root).check_file(site / "bad.svg")] == [1]
        (site / "gradient.svg").write_text(
            '<svg><style>.b{fill:url(#g)}</style><linearGradient id="g"/>\n<path fill="url(#g)"/></svg>',
            encoding="utf-8")
        assert Checker(root).check_file(site / "gradient.svg") == [], Checker(root).check_file(site / "gradient.svg")
        (site / "far.svg").write_text(
            "<svg><style>@import 'https://example.com/x.css';</style>\n"
            '<path fill="url(https://example.com/p.svg#g)"/></svg>', encoding="utf-8")
        assert [n for n, _ in Checker(root).check_file(site / "far.svg")] == [1, 2], Checker(root).check_file(site / "far.svg")
        (site / "en" / "index.html").write_text(csp + '<h1 id="top">x</h1>', encoding="utf-8")
        page = "\n".join([
            csp,
            '<link rel="stylesheet" href="style.css"><link rel="icon" href="mark.svg">',
            '<a href="./">home</a> <a href="en/">en</a> <a href="en/#top">top</a>',
            '<a href="#part">part</a> <h2 id="part">Part</h2> <a href="#">top</a>',
            '<a href="https://github.com/x/y">repository</a> <a href="mailto:a@example.com">mail</a>',
            "<!-- <img src='https://example.com/commented.png'> -->",
            '<img src=mark.svg alt="">',
        ])
        (site / "index.html").write_text(page, encoding="utf-8")
        checker = Checker(root)
        for name in ("index.html", "style.css", "en/index.html"):
            assert checker.check_file(site / name) == [], (name, checker.check_file(site / name))
        bad_page = "\n".join([
            csp,
            '<link rel="stylesheet" href="https://cdn.example.com/x.css">',
            '<script src="//cdn.example.com/x.js"></script>',
            '<img src="/tsubame/mark.svg" alt="">',
            '<a href="missing.html">x</a>',
            '<a href="#nowhere">x</a>',
            '<a href="en/#nowhere">x</a>',
            '<a href="../good.md">x</a>',
            "<img alt='' src='https://example.com/x.png'>",
            '<a href="docs/">x</a>',
        ])
        (site / "bad.html").write_text(bad_page, encoding="utf-8")
        lines = [n for n, _ in Checker(root).check_file(site / "bad.html")]
        assert lines == [2, 3, 4, 5, 6, 7, 8, 9, 10], Checker(root).check_file(site / "bad.html")
        (site / "nocsp.html").write_text('<a href="./">x</a>', encoding="utf-8")
        assert [n for n, _ in Checker(root).check_file(site / "nocsp.html")] == [1]
        # The policy names nothing but 'self' and 'none'.
        for policy in ("default-src 'none'; script-src 'self' 'unsafe-inline'",
                       "default-src 'none'; img-src 'self' https://example.com"):
            (site / "loose.html").write_text(
                '\n<meta http-equiv="Content-Security-Policy" content="%s">' % policy, encoding="utf-8")
            errors = Checker(root).check_file(site / "loose.html")
            assert [n for n, _ in errors] == [2], (policy, errors)
        # Links that name no release, and a release named without a link to
        # one of its files.
        release = "https://github.com/o/r/releases/"
        (site / "release.html").write_text("\n".join([
            csp,
            '<a href="%slatest">download</a> <p>x64.msi, macos-arm64.pkg, 0.9.0</p>' % release,
        ]), encoding="utf-8")
        errors = Checker(root).check_file(site / "release.html")
        assert errors == [], errors
        (site / "release.html").write_text("\n".join([
            csp,
            '<a href="%stag/v1.2.0">page</a>' % release,
            "<p>最新版は v1.2.0 です</p>",
            "<span>app-1.2.0-x64.msi</span>",
        ]), encoding="utf-8")
        errors = Checker(root).check_file(site / "release.html")
        assert [n for n, _ in errors] == [2, 3, 4], errors
        # Download links that agree, the Mac file still on the release
        # before, and each way they can disagree.
        (site / "release.html").write_text("\n".join([
            csp,
            '<a href="%sdownload/v1.10.0/app-1.10.0-x64.msi">w</a> <span>app-1.10.0-x64.msi</span>' % release,
            '<a href="%sdownload/v1.9.0/app-1.9.0-macos-arm64.pkg">m</a> app-1.9.0-macos-arm64.pkg' % release,
            '<a href="%sdownload/v1.10.0/app-uninstall.pkg">u</a> <a href="%slatest">latest</a>' % (release, release),
            '<a href="%stag/v1.10.0">page</a> <p>最新版は v1.10.0 です</p>' % release,
            '<a href="%sdownload/v1.10.0/app-1.10.0-x64.msi">again</a>' % release,
        ]), encoding="utf-8")
        errors = Checker(root).check_file(site / "release.html")
        assert errors == [], errors
        (site / "release.html").write_text("\n".join([
            csp,
            '<a href="%sdownload/v1.2.0/app-1.2.0-x64.msi">w</a>' % release,
            '<a href="%sdownload/v1.2.0/app-1.1.0-macos-arm64.pkg">a file of another release</a>' % release,
            '<a href="%sdownload/v1.1.0/app-1.1.0-x64.msi">one kind from two releases</a>' % release,
            "<span>app-1.3.0-x64.msi</span>, a file not linked",
            '<a href="%stag/v1.1.0">not the newest</a>' % release,
            "<p>最新版は v1.1.0 です</p>",
            "<p>最新版はv1.1.0で、名前はapp-1.3.0-x64.msiです</p>",
            "<p><span data-as-of>v1.0.0</span>で測定、<b data-as-of><i>v1.3.0</i></b>で記録、v1.0.0</p>",
        ]), encoding="utf-8")
        errors = Checker(root).check_file(site / "release.html")
        assert [n for n, _ in errors] == [3, 4, 5, 6, 7, 8, 8, 9, 9], errors
        # A page without a release may say what was measured with one.
        (site / "release.html").write_text(csp + "\n<p><span data-as-of>v1.0.0</span>で測定</p>", encoding="utf-8")
        assert Checker(root).check_file(site / "release.html") == [], Checker(root).check_file(site / "release.html")
        (site / "bad.css").write_text(
            "@import 'https://example.com/x.css';\nb { src: url(https://fonts.example.com/x.woff2); }\n"
            "i { background: url(\"none.png\"); }\n", encoding="utf-8")
        lines = [n for n, _ in Checker(root).check_file(site / "bad.css")]
        assert lines == [1, 2, 3], Checker(root).check_file(site / "bad.css")
        try:
            (site / "link.html").symlink_to(root / "good.md")
        except OSError:
            pass
        else:
            assert Checker(root).check_file(site / "link.html"), "a symbolic link in the site was not caught"
        # From a Markdown file, an id on a page of the site.
        (root / "to-site.md").write_text("[a](site/index.html#part)\n[b](site/index.html#gone)\n", encoding="utf-8")
        assert [n for n, _ in Checker(root).check_file(root / "to-site.md")] == [2]
    print("self-test passed")


def main(argv):
    args = argv[1:]
    if args and args[0] == "--self-test":
        self_test()
        args = args[1:]
    if args:
        files = [pathlib.Path(a) for a in args]
    else:
        files = markdown_files(ROOT)
        if not files:
            print("no Markdown files found", file=sys.stderr)
            return 1
        site = site_files(ROOT)
        if not site:
            # Moved or renamed: pages.yml would publish nothing.
            print("no files under %s/" % SITE, file=sys.stderr)
            return 1
        files += site
    broken = run(ROOT, files)
    if broken:
        print("%d problem(s) in %d file(s) checked" % (broken, len(files)))
        return 1
    print("links checked in %d files (Markdown, and the site's pages and style sheets): all resolve" % len(files))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
