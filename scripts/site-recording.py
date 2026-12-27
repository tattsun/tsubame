#!/usr/bin/env python3
"""The recordings on the official site: tsubame at work, typed into for
real (docs/site.md, "The recordings").

    python3 -I -B scripts/site-recording.py record DIR --dict data/tsubame.dic \\
        --model data/models/zenz-v3.2-small.gguf [--programs target/release]
    python3 -I -B scripts/site-recording.py write DIR
    python3 -I -B scripts/site-recording.py --check

`record` starts an engine host with default settings and nothing learned
for each recording, types the text below into it through the state machine
of the Windows frontend (`crates/tsubame-frontend/examples/record.rs`) at
the pace of a person, and leaves in DIR (a new or an empty one) what was on
screen, with the times. It fails if the text did not come out as it is
written below: nothing wrong or invented gets on the site.

`write` puts the recordings of DIR into site/index.html, between the
comments `<!-- recorded: NAME -->` and `<!-- /recorded -->`. `--check`, which
CI runs, reads the page alone: what stands still in the window, what is read
aloud and the version the notes name are what the recording ends with.

Standard library only. Unix only: the host's runtime directory is a socket's.
"""

import argparse
import html
import json
import pathlib
import random
import re
import subprocess
import sys
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent
PAGE = ROOT / "site" / "index.html"

# The document in the window. What is typed is written in kana, with
# `{Key}`, `{goto:text}` (docs of record.rs) and `{wait:milliseconds}`.
# The replay starts when TITLE and WRITTEN stand there.
TITLE = "強度試験の結果"
WRITTEN = (
    "樹脂に加える添加剤の量を変えて、試料の強度を比較した。"
    "添加量を増やすと平均値は上がったが、試料ごとのばらつきも大きくなった。"
    "断面を観察すると、強度の低い試料には小さな気泡が残っていた。"
)
TYPED = "原料の乾燥が足りず、水分が気泡になったと考えられる。次は原料の乾燥を見直し、新たな試料で結果を確かめる。"
WINDOW_KEYS = (
    "きょうどしけんのけっか{wait:300}{Enter}{Enter}"
    "じゅしにくわえるてんかざいのりょうをかえて、しりょうのきょうどをひかくした。{Enter}"
    "てんかりょうをふやすとへいきんちはあがったが、しりょうごとのばらつきもおおきくなった。{Enter}"
    "だんめんをかんさつすると、きょうどのひくいしりょうにはちいさなきほうがのこっていた。{wait:300}{Enter}{wait:500}"
    "げんりょうのかんそうがたりず、すいぶんがきほうになったとかんがえられる。"
    "{wait:150}{Space}{wait:0}{goto:乾}{wait:100}{Space}{wait:60}{Up}{wait:1350}{Enter}"
    "つぎはげんりょうのかんそうをみなおし、あらたなしりょうでけっかをたしかめる。{wait:900}"
)
# One sentence from the dictionary alone and with the model.
SENTENCE_KEYS = "しんせいどへのいこうはじゅうみんのいこうをふまえておこなう。{Space}"
SENTENCES = {
    "draft": ("新制度への以降は住民の移行を踏まえて行う。", SENTENCE_KEYS + "{goto:移行を}", False),
    "corrected": ("新制度への移行は住民の意向を踏まえて行う。", SENTENCE_KEYS + "{goto:意}{Down}{Up}", True),
}
# Names that are in the dictionary only since the names were added
# (docs/names.md): a person, a place, an organisation, a work.
NAMES = {
    "person": ("うらべのかねよし", "卜部兼好"),
    "place": ("なきじんぐすく", "今帰仁城"),
    "organisation": ("おんみょうりょう", "陰陽寮"),
    "work": ("いざよいにっき", "十六夜日記"),
}
LIST_KEYS = "{Space}{Space}{Up}"
SEED = 31

# Styles of a phrase (SpanStyle), as the page's classes.
STYLES = {"Input": "i", "Converted": "c", "Unsure": "u", "Focused": "f"}

ROMAJI = {"や": "ya", "ゆ": "yu", "よ": "yo", "わ": "wa", "を": "wo", "ー": "-", "、": ",", "。": "."}
for row, consonant in (
    ("あいうえお", ""), ("かきくけこ", "k"), ("さしすせそ", "s"), ("たちつてと", "t"),
    ("なにぬねの", "n"), ("はひふへほ", "h"), ("まみむめも", "m"), ("らりるれろ", "r"),
    ("がぎぐげご", "g"), ("ざじずぜぞ", "z"), ("だぢづでど", "d"), ("ばびぶべぼ", "b"),
    ("ぱぴぷぺぽ", "p"),
):
    ROMAJI.update((kana, consonant + vowel) for kana, vowel in zip(row, "aiueo"))


def keystrokes(text):
    """The keys for a text in kana, as `n` for ん where that is enough."""
    out = []
    tokens = re.findall(r"\{[^}]*\}|.", text)
    for i, token in enumerate(tokens):
        after = tokens[i + 1] if i + 1 < len(tokens) else ""
        if token.startswith("{"):
            out.append(token[1:-1])
        elif token in "ゃゅょ":
            continue
        elif after and after in "ゃゅょ":
            out += [ROMAJI[token][0], "y", dict(zip("ゃゅょ", "auo"))[after]]
        elif token == "っ":
            out.append(ROMAJI[after][0])
        elif token == "ん":
            single = after in ROMAJI and ROMAJI[after][0] not in "aiueony,."
            out += ["n"] if single else ["n", "n"]
        else:
            out += ROMAJI[token]
    return out


def script(text, median=100):
    """`delay<TAB>key` for each key, at the pace of a person who types
    fast: the same for the same SEED."""
    chance = random.Random(SEED)
    lines, wait, before = [], 0, ""
    for i, key in enumerate(keystrokes(text)):
        delay = median * chance.lognormvariate(0, 0.22)
        if i and before in "kstnhmrgzdbpyw" and key in "aiueo":
            delay *= 0.82  # the second key of a kana
        elif i and before == key:
            delay *= 1.1
        elif chance.random() < 0.16:
            delay += chance.uniform(60, 170)  # a thought between words
        if before in ",.":
            delay += chance.uniform(180, 320)
        if key == ".":
            delay += 60
        if len(key) > 1:
            delay = chance.uniform(300, 420)  # a key away from the letters
        before = key
        if key.startswith("wait:"):
            wait += int(key[5:])
            continue
        lines.append("%d\t%s\n" % (round(delay + wait), key))
        wait = 0
    return "".join(lines)


def shown(picture):
    """All text on screen, the composition's included."""
    return picture["doc"] + "".join(text for text, _, _ in picture.get("spans", []))


def record(name, text, expected, args, model=True):
    """One recording: a host with nothing learned, the keys, the pictures."""
    programs = pathlib.Path(args.programs)
    with tempfile.TemporaryDirectory(prefix="tsubame-site-") as scratch:
        for part in ("run", "user"):
            (pathlib.Path(scratch) / part).mkdir(mode=0o700)
        where = ["--instance", "site", "--runtime-dir", scratch + "/run"]
        host = [programs / "tsubame-host", "serve", "--dict", args.dict, "--user-data-dir", scratch + "/user", *where]
        if model:
            host += ["--infer", programs / "tsubame-infer", "--model", args.model]
        ready = r"neural lane +ready" if model else r": ready"
        with open(args.directory / (name + ".log"), "wb") as log:
            process = subprocess.Popen(host, stdout=log, stderr=log)
            try:
                deadline = time.monotonic() + 30
                while True:
                    status = subprocess.run([programs / "tsubame-host", "status", *where], capture_output=True, text=True)
                    if re.search(ready, status.stdout):
                        break
                    if process.poll() is not None or time.monotonic() > deadline:
                        sys.exit("%s: the host did not get ready: see %s" % (name, log.name))
                    time.sleep(0.1)
                out = subprocess.run(
                    [programs / "examples" / "record", "site", scratch + "/run"],
                    input=script(text), stdout=subprocess.PIPE, text=True, check=True).stdout
            finally:
                process.terminate()
                process.wait()
    last = json.loads(out.splitlines()[-1])
    if shown(last) != expected:
        sys.exit("%s: it came out as\n  %s\nand not as\n  %s" % (name, shown(last), expected))
    (args.directory / (name + ".jsonl")).write_text(out, encoding="utf-8")
    print("%s: %s" % (name, expected.replace("\n", " ")))


def command_record(args):
    args.directory.mkdir(parents=True, exist_ok=True)
    if any(args.directory.iterdir()):
        sys.exit("%s is not empty" % args.directory)
    version = subprocess.run([pathlib.Path(args.programs) / "tsubame-host", "--version"], capture_output=True, text=True, check=True)
    (args.directory / "version").write_text(version.stdout.split()[-1] + "\n", encoding="utf-8")
    record("window", WINDOW_KEYS, TITLE + "\n" + WRITTEN + TYPED, args)
    for name, (expected, keys, model) in SENTENCES.items():
        record(name, keys, expected, args, model)
    for name, (reading, expected) in NAMES.items():
        record(name, reading + LIST_KEYS, expected, args)


# From the pictures to the page.

def spans(picture):
    """`c次|iは|C乾燥`: the style's letter, a capital where the model
    changed the phrase, and the text."""
    return "|".join((STYLES[style].upper() if model else STYLES[style]) + text
                    for text, style, model in picture.get("spans", []))


def candidate_list(picture):
    """The candidate window: the entries, their labels, the selected one,
    the model's, whether there is a page before and after, the position."""
    c = picture.get("cands")
    return c and {
        "items": [text for text, _ in c["items"]],
        "labels": [label for _, label in c["items"]] if any(label for _, label in c["items"]) else None,
        "selected": c["selected"], "model": c["star"],
        "before": c["position"] > 9, "after": c["more"] or c["total"] > 9,
        "position": "%d/%d%s" % (c["position"], c["total"], "+" if c["more"] else ""),
    }


def suggestion_list(picture):
    return {"items": picture["sugg"]} if picture.get("sugg") else None


def replay(pictures, version):
    """What play.js plays: `text`, the text typed; `lists`; and `frames`,
    `[milliseconds, characters of the text committed, phrases, list]`,
    one for each change of what is on screen."""
    written = TITLE + "\n" + WRITTEN
    done = max(i for i, p in enumerate(pictures) if p["doc"] == written and not p.get("spans"))
    first = next(i for i in range(done, len(pictures)) if pictures[i]["why"] == "key" and pictures[i].get("spans"))
    start = pictures[first]["t"]
    lists, frames, current, drawn = [], [], None, False
    for p in pictures[first:]:
        if p["why"] == "end":
            continue
        committed, candidates = len(p["doc"]) - len(written), candidate_list(p)
        if p["why"] == "key":
            drawn = False
        if candidates:
            current = candidates
        elif p["why"] == "list":
            current, drawn = suggestion_list(p), True
        elif p["why"] == "host":
            current = suggestion_list(p) if drawn else current
        elif not p.get("spans") or (frames and committed != frames[-1][1]) or (current and "position" in current):
            current = None  # the composition or the candidate window is gone
        if current and current not in lists:
            lists.append(current)
        frame = [round(p["t"] - start), committed, spans(p), lists.index(current) if current else -1]
        if not frames or frames[-1][1:] != frame[1:]:
            frames.append(frame)
    return {"version": version, "text": pictures[-1]["doc"][len(written):], "lists": lists, "frames": frames}


def list_html(entry):
    if not entry:
        return ""
    candidates = "position" in entry
    out = '<span class="list%s">' % (" starred" if candidates and entry["model"] is not None else "")
    for i, text in enumerate(entry["items"]):
        out += '<span class="row%s">' % (" sel" if candidates and entry["selected"] == i else "")
        if candidates:
            out += '<span class="no">%d</span>' % (i + 1)
        out += '<span class="t">%s</span>' % html.escape(text)
        if candidates and entry["labels"] and entry["labels"][i]:
            out += '<span class="lb">%s</span>' % html.escape(entry["labels"][i])
        if candidates and entry["model"] == i:
            out += '<svg class="star"><use href="#star"/></svg>'
        out += "</span>"
    if candidates:
        out += '<span class="foot">'
        for way in ("before", "after"):
            out += '<svg class="pg%s"><use href="#%s"/></svg>' % ("" if entry[way] else " off", way)
        out += '<span class="pos">%s</span></span>' % entry["position"]
    return out + "</span>"


def composition_html(phrases, entry):
    parts = [(p[0], p[1:]) for p in phrases.split("|")] if phrases else []
    focus = next((i for i, (style, _) in enumerate(parts) if style in "fF"), 0)
    return "".join('<span class="%s%s">%s%s</span>' % (
        style.lower(), " m" if style.isupper() else "", html.escape(text), list_html(entry) if i == focus else "")
        for i, (style, text) in enumerate(parts))


def last_html(recording):
    """The replay's last picture: what stands there without the script."""
    _, committed, phrases, entry = recording["frames"][-1]
    return '<span class="done">%s</span>%s<span class="caret"></span>' % (
        html.escape(recording["text"][:committed]),
        composition_html(phrases, recording["lists"][entry] if entry >= 0 else None))


def spoken(recording):
    committed, phrases = recording["frames"][-1][1:3]
    return recording["text"][:committed] + "".join(p[1:] for p in phrases.split("|") if p)


def data_text(recording):
    """JSON, a line for each list and each frame: a diff shows what moved."""
    def dump(value):
        return json.dumps(value, ensure_ascii=False, separators=(",", ":"))
    return '\n{"version":%s,"text":%s,\n"lists":[\n%s\n],\n"frames":[\n%s\n]}\n' % (
        dump(recording["version"]), dump(recording["text"]),
        ",\n".join(map(dump, recording["lists"])), ",\n".join(map(dump, recording["frames"])))


def from_replay(recording):
    """The parts of the page that repeat what the replay holds."""
    return {
        "title": html.escape(TITLE), "written": html.escape(WRITTEN), "window": last_html(recording),
        "version": "v" + recording["version"], "spoken": html.escape(WRITTEN + spoken(recording)),
    }


def part(name):
    return re.compile(r"(<!-- recorded: %s -->)(.*?)(<!-- /recorded -->)" % re.escape(name), re.DOTALL)


# A candidate window, to its position in the list; and the recording itself.
LIST = re.compile(r'<span class="list.*?</span></span></span>', re.DOTALL)
DATA = re.compile(r'(<script type="application/json" id="recording">)(.*?)(</script>)', re.DOTALL)


def command_write(args):
    def load(name):
        return [json.loads(line) for line in (args.directory / (name + ".jsonl")).read_text(encoding="utf-8").splitlines()]
    recording = replay(load("window"), (args.directory / "version").read_text(encoding="utf-8").strip())
    parts = from_replay(recording)
    for name in (*SENTENCES, *NAMES):
        last = load(name)[-1]
        parts[name] = composition_html(spans(last), candidate_list(last))
    page = PAGE.read_text(encoding="utf-8")
    for name, content in parts.items():
        page, count = part(name).subn(lambda m: m.group(1) + content + m.group(3), page)
        if not count:
            sys.exit("%s has no part `recorded: %s`" % (PAGE, name))
    page, count = DATA.subn(lambda m: m.group(1) + data_text(recording) + m.group(3), page)
    if count != 1:
        sys.exit("%s has %d recordings" % (PAGE, count))
    PAGE.write_text(page, encoding="utf-8")
    print("%d pictures, %d lists, %.1f s" % (len(recording["frames"]), len(recording["lists"]), recording["frames"][-1][0] / 1000))


def command_check():
    page = PAGE.read_text(encoding="utf-8")
    data = DATA.search(page)
    recording = json.loads(data.group(2))
    problems = []
    if data.group(2) != data_text(recording):
        problems.append("the recording is not as `write` writes it")
    if spoken(recording) != TYPED:
        problems.append("the recording ends with %s, and scripts/site-recording.py types %s" % (spoken(recording), TYPED))
    for name, content in from_replay(recording).items():
        found = part(name).findall(page)
        if not found or any(middle != content for _, middle, _ in found):
            problems.append("`recorded: %s` is not what the recording gives" % name)
    for name, expected in {**{n: s[0] for n, s in SENTENCES.items()}, **{n: s[1] for n, s in NAMES.items()}}.items():
        found = part(name).findall(page)
        phrases = LIST.sub("", found[0][1]) if len(found) == 1 else ""
        if html.unescape(re.sub(r"<[^>]*>", "", phrases)) != expected:
            problems.append("`recorded: %s` does not show %s" % (name, expected))
    for problem in problems:
        print("site/index.html: %s: run `scripts/site-recording.py write`" % problem)
    if problems:
        return 1
    print("the site's window shows what was recorded with v%s" % recording["version"])
    return 0


def main():
    if sys.argv[1:] == ["--check"]:
        return command_check()
    parser = argparse.ArgumentParser(description="The recordings on the official site (docs/site.md).")
    commands = parser.add_subparsers(dest="command", required=True)
    one = commands.add_parser("record", help="type the texts, and leave the recordings in DIR")
    one.add_argument("directory", type=pathlib.Path)
    one.add_argument("--dict", required=True)
    one.add_argument("--model", required=True)
    one.add_argument("--programs", default=ROOT / "target" / "release", help="the directory of tsubame-host and tsubame-infer")
    two = commands.add_parser("write", help="put the recordings of DIR into site/index.html")
    two.add_argument("directory", type=pathlib.Path)
    args = parser.parse_args()
    command_record(args) if args.command == "record" else command_write(args)
    return 0


if __name__ == "__main__":
    sys.exit(main())
