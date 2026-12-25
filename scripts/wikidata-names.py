#!/usr/bin/env python3
"""Makes the table of names from Wikidata that `tsubame dict build` adds to
the dictionary (scripts/fetch-data.sh downloads the finished one).

    python3 -I scripts/wikidata-names.py fetch --answers DIR
    python3 -I scripts/wikidata-names.py pack --answers DIR --date YYYY-MM-DD --out DIR

`fetch` asks Wikidata's public query service for every item with a name in
kana (P1814) and a Japanese label, and what kind of thing each is. A finished
answer is kept, so a run that was stopped goes on where it was. Two requests
at a time; 429, 503 and Retry-After are honoured.

`pack` makes OUT/wikidata-names-DATE.tar.bz2 from the answers, with the table
(names.tsv) and a README.txt that says what it is. The same answers and date
give the same bytes. DATE is the day of the answers: Wikidata changes every
day, and a later `fetch` gives another table.

The table is neutral: no rule of tsubame's is applied and nothing of its
dictionary's word classes or costs is in it. Those are worked out when the
dictionary is built (crates/tsubame-core/src/dict/names.rs), so that a table
goes with any version of Mozc's dictionary.

docs/names.md says how a new table is published. Standard library only.
"""
import argparse
import bz2
import csv
import datetime
import glob
import io
import os
import sys
import tarfile
import time
import unicodedata
import urllib.error
import urllib.parse
import urllib.request
from collections import Counter
from concurrent.futures import ThreadPoolExecutor

ENDPOINT = "https://query.wikidata.org/sparql"
AGENT = "wikidata-names/1.0 (makes a table of names and their readings)"
# Items a request asks for, about. The service gives up on larger ones.
GROUP = 8000
# The kinds, each with the class that an item's P31 has to be, or be a
# subclass of. An item that is several things is the first that fits; one
# that is none of them is `other`.
KINDS = {
    "family": "Q101352", "given": "Q202444", "human": "Q5", "character": "Q95074",
    "station": "Q55488", "place": "Q2221906", "org": "Q43229", "work": "Q386724",
}

FIRST_QUERY = """SELECT ?c (COUNT(*) AS ?n) WHERE { ?i wdt:P1814 ?k BIND(SUBSTR(?k,1,1) AS ?c) }
GROUP BY ?c ORDER BY DESC(?n) ?c"""
ITEMS_QUERY = """SELECT ?i ?k ?l ?s (GROUP_CONCAT(DISTINCT STRAFTER(STR(?t),'entity/');separator=' ') AS ?ts)
WHERE { ?i wdt:P1814 ?k . FILTER(SUBSTR(?k,1,1) IN (%s))
  ?i rdfs:label ?l . FILTER(LANG(?l)='ja') ?i wikibase:sitelinks ?s .
  OPTIONAL { ?i wdt:P31 ?t } } GROUP BY ?i ?k ?l ?s ORDER BY ?i ?k"""
CLASSES_QUERY = "SELECT ?t ?p WHERE { VALUES ?t { %s } ?t wdt:P279 ?p }"

README = """Names from Wikidata with their readings, {date}
{rule}

names.tsv has the items of Wikidata (https://www.wikidata.org/) that have a
name in kana (property P1814) and a Japanese label: {lines:,} lines, made from
{rows:,} rows that Wikidata's public query service gave on {date}.

Format: UTF-8, one line each, four columns separated by tabs, no header.

  1. reading    the name in kana, in hiragana (Unicode NFKC; without spaces,
                "\u30fb" and "=")
  2. name       the Japanese label (Unicode NFC), otherwise as it is
  3. kind       what the item is an instance of (P31), or of a subclass of
                (P279), the first of these that fits:
{kinds}
                  other      none of them
  4. sitelinks  how many sites (Wikipedias and others) have a page about it

Items with the same reading, name and kind are one line, with the largest
number of sitelinks. The lines are sorted by reading and name; lines that
share both are in the order of their items.

Nothing was left out or corrected: anybody can edit Wikidata, and some
readings are wrong or are of only a part of the name.


How it was made
---------------

By scripts/wikidata-names.py in https://github.com/tattsun/tsubame, from the
answers of https://query.wikidata.org/sparql to these queries. Wikidata
changes every day, so asking again gives another table.

The items, some first characters of the reading at a time:

{items_query}

What the values of P31 are subclasses of, repeated until no new class
appears:

{classes_query}


Licence
-------

CC0 1.0 (https://creativecommons.org/publicdomain/zero/1.0/): Wikidata's
structured data is under CC0 (https://www.wikidata.org/wiki/Wikidata:Licensing),
and no rights are claimed in this selection of it. Provided as it is, without
any warranty.
"""


def ask(query, tries=8):
    body = urllib.parse.urlencode({"query": query}).encode()
    for attempt in range(tries):
        delay = min(120, 5 * 2 ** attempt)
        try:
            request = urllib.request.Request(ENDPOINT, data=body, headers={
                "User-Agent": AGENT, "Accept": "text/csv",
                "Content-Type": "application/x-www-form-urlencoded"})
            with urllib.request.urlopen(request, timeout=90) as answer:
                text = answer.read().decode("utf-8")
            # A query that times out half way ends in a Java stack trace.
            if "TimeoutException" in text[-20000:] or "\tat java" in text[-20000:]:
                raise ValueError("timed out on the server")
            return text
        except urllib.error.HTTPError as e:
            after = e.headers.get("Retry-After", "")
            if after.isdigit():
                delay = max(delay, int(after))
            why = f"HTTP {e.code}"
        except (urllib.error.URLError, ValueError, TimeoutError, ConnectionError) as e:
            why = str(e)
        print(f"  {why}: again in {delay} s", file=sys.stderr, flush=True)
        time.sleep(delay)
    sys.exit("error: the query service did not answer")


def rows(text):
    return list(csv.reader(io.StringIO(text, newline="")))[1:]


def read(path):
    with open(path, encoding="utf-8", newline="") as f:
        return f.read()


def write(path, text):
    with open(path + ".part", "w", encoding="utf-8", newline="") as f:
        f.write(text)
    os.replace(path + ".part", path)


def literal(s):
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


def fetch_items(answers):
    """items_NN.csv: item, kana, label, sitelinks, P31 values."""
    first = os.path.join(answers, "first.csv")
    if not os.path.exists(first):
        write(first, ask(FIRST_QUERY))
    counts = [(c, int(n)) for c, n in rows(read(first)) if c.strip()]
    groups, size = [[]], 0
    for c, n in counts:
        if groups[-1] and size + n > GROUP:
            groups.append([])
            size = 0
        groups[-1].append(c)
        size += n
    print(f"{sum(n for _, n in counts)} names in kana, {len(groups)} requests", flush=True)

    def one(k):
        path = os.path.join(answers, f"items_{k:02d}.csv")
        if os.path.exists(path):
            return
        text = ask(ITEMS_QUERY % ",".join(map(literal, groups[k])))
        write(path, text)
        print(f"items_{k:02d}: {len(rows(text))} rows", flush=True)
        time.sleep(1)

    with ThreadPoolExecutor(2) as pool:
        list(pool.map(one, range(len(groups))))


def fetch_classes(answers):
    """classes.tsv: each P31 value, how many rows have it, its kinds."""
    path = os.path.join(answers, "classes.tsv")
    if os.path.exists(path):
        return
    seen = Counter()
    for name in glob.glob(os.path.join(answers, "items_*.csv")):
        for row in rows(read(name)):
            seen.update(t for t in row[4].split() if t.startswith("Q"))
    values = [t for t, _ in seen.most_common()]
    # Up the tree of subclasses one level a round: a transitive query for all
    # of them at once times out on the server.
    above, todo = {}, set(values)
    with ThreadPoolExecutor(2) as pool:
        while todo:
            batch = sorted(todo)
            above.update((t, set()) for t in batch)
            jobs = [batch[i:i + 500] for i in range(0, len(batch), 500)]
            queries = (CLASSES_QUERY % " ".join("wd:" + t for t in job) for job in jobs)
            for text in pool.map(ask, queries):
                for t, p in rows(text):
                    p = p.rsplit("/", 1)[-1]
                    if p.startswith("Q"):
                        above[t.rsplit("/", 1)[-1]].add(p)
            todo = {p for t in batch for p in above[t]} - set(above)
            print(f"  {len(above)} classes, {len(todo)} to go", flush=True)

    def kinds(t):
        found, stack = {t}, [t]
        while stack:
            new = above.get(stack.pop(), set()) - found
            found |= new
            stack.extend(new)
        return " ".join(kind for kind, root in KINDS.items() if root in found)

    lines = ["#class\titems\troots"] + [f"{t}\t{seen[t]}\t{kinds(t)}" for t in values]
    write(path, "\n".join(lines) + "\n")


def reading_of(kana):
    kana = unicodedata.normalize("NFKC", kana)
    kana = "".join(chr(ord(c) - 0x60) if "\u30a1" <= c <= "\u30f6" else c for c in kana)
    return "".join(c for c in kana if not c.isspace() and c not in "\u30fb=")


def table(answers):
    """The lines of names.tsv, and how many rows they were made from."""
    kinds_of = {}
    for line in read(os.path.join(answers, "classes.tsv")).splitlines():
        if not line.startswith("#"):
            t, _rows, kinds = line.split("\t")
            kinds_of[t] = set(kinds.split())
    names, count = [], 0
    for path in sorted(glob.glob(os.path.join(answers, "items_*.csv"))):
        for _item, kana, label, sitelinks, types in rows(read(path)):
            count += 1
            reading, name = reading_of(kana), unicodedata.normalize("NFC", label)
            if not reading or any(c in "\t\r\n" for c in reading + name):
                continue
            have = set().union(*(kinds_of.get(t, ()) for t in types.split()))
            kind = next((kind for kind in KINDS if kind in have), "other")
            names.append((reading, name, kind, int(sitelinks)))
    names.sort(key=lambda row: row[:2])  # stable: the items' order stays
    most = {}
    for *key, sitelinks in names:
        most[tuple(key)] = max(sitelinks, most.get(tuple(key), 0))
    return ["\t".join((*key, str(sitelinks))) for key, sitelinks in most.items()], count


def pack(answers, date, out):
    lines, count = table(answers)
    title = f"Names from Wikidata with their readings, {date}"
    readme = README.format(
        date=date, rule="=" * len(title), lines=len(lines), rows=count,
        kinds="\n".join(f"                  {kind:<10} {root}" for kind, root in KINDS.items()),
        items_query=ITEMS_QUERY % '"\u3042", ...', classes_query=CLASSES_QUERY % "wd:Q5 ...")
    name = f"wikidata-names-{date}"
    midnight = datetime.datetime.fromisoformat(date).replace(tzinfo=datetime.timezone.utc)
    tar = io.BytesIO()
    with tarfile.open(fileobj=tar, mode="w", format=tarfile.USTAR_FORMAT) as archive:
        for file, text in (("README.txt", readme), ("names.tsv", "\n".join(lines) + "\n")):
            info = tarfile.TarInfo(f"{name}/{file}")
            data = text.encode("utf-8")
            info.size, info.mtime, info.mode = len(data), int(midnight.timestamp()), 0o644
            archive.addfile(info, io.BytesIO(data))
    path = os.path.join(out, f"{name}.tar.bz2")
    with open(path + ".part", "wb") as f:
        f.write(bz2.compress(tar.getvalue(), 9))
    os.replace(path + ".part", path)
    print(f"{path}: {len(lines)} lines from {count} rows")


def main():
    parser = argparse.ArgumentParser(description="See the top of this file.")
    parser.add_argument("what", choices=["fetch", "pack"])
    parser.add_argument("--answers", required=True, help="directory of the query service's answers")
    parser.add_argument("--date", help="pack: the day of the answers, YYYY-MM-DD")
    parser.add_argument("--out", help="pack: directory for the archive")
    a = parser.parse_args()
    if a.what == "fetch":
        os.makedirs(a.answers, exist_ok=True)
        fetch_items(a.answers)
        fetch_classes(a.answers)
        return
    if not a.date or not a.out:
        parser.error("pack needs --date and --out")
    if datetime.date.fromisoformat(a.date).isoformat() != a.date:
        parser.error("--date must be YYYY-MM-DD")
    os.makedirs(a.out, exist_ok=True)
    pack(a.answers, a.date, a.out)


if __name__ == "__main__":
    main()
