"""Not for main. Counts what compare-typing.sh kept: compare-count.py <evidence folder>..."""
import collections
import csv
import datetime
import os
import re
import statistics
import sys

POSTED = 9  # nihongo, Space, Return


def at(text):
    return datetime.datetime.strptime(text, "%Y-%m-%d %H:%M:%S.%f")


groups = collections.defaultdict(list)
delays = collections.defaultdict(list)
took = collections.defaultdict(list)
other = collections.Counter()
wrong = 0
for folder in sys.argv[1:]:
    keys, seen = [], set()
    for line in open(os.path.join(folder, "log.txt"), encoding="utf-8", errors="replace"):
        m = re.match(r"(\S+ \S+) .*tsubame\[(\d+):.*tsubame: (.*)", line)
        if not m:
            continue
        c = re.match(r"counted (\w+) (\d+) after (-?\d+) ms took (\d+) us", m[3])
        if c:
            mark = (m[2], c[2])
            if mark not in seen:
                seen.add(mark)
                keys.append((at(m[1]) - datetime.timedelta(microseconds=int(c[4])), c[1], int(c[3]), int(c[4])))
        else:
            other[re.sub(r"\d+", "N", m[3])[:110]] += 1
    handed = []
    for line in open(os.path.join(folder, "handed.txt"), encoding="utf-8"):
        m = re.match(r"(\S+ \S+) (\d+)$", line)
        if m:
            handed.append(at(m[1]))
        else:
            print(os.path.basename(folder), line.strip())
    keys.sort()
    handed.sort()
    for row in csv.DictReader(open(os.path.join(folder, "results.tsv"), encoding="utf-8"), delimiter="\t", quoting=csv.QUOTE_NONE):
        begin, end = at(row["from"]), at(row["to"])
        came = [k for k in keys if begin <= k[0] <= end]
        gave = [h for h in handed if begin <= h <= end]
        given = len(gave)
        # How long after macOS handed a key to the application it came;
        # where one was lost, which one is not known.
        late = [round((k[0] - h).total_seconds() * 1000) for k, h in zip(came, gave)] if len(came) == given else []
        wrong += sum(k[1] != row["build"] for k in came)
        group = (row["kind"], row["load"], row["build"])
        page = re.match(r"typing: \d+\|.*?\|(\d+)\|", row["title"] or "")
        groups[group].append((row["result"], given, len(came), int(page[1]) if page else None))
        delays[group] += late
        took[group] += [k[3] for k in came]
        if row["result"] != "whole" or len(came) < POSTED:
            print(f'{os.path.basename(folder)} round {row["n"]} {" ".join(group)}: {row["result"]}; handed over {given}, came {len(came)} of {POSTED}; '
                  f'stopped {row["stopped"]}; handed at {[round((h - begin).total_seconds() * 1000) for h in gave]}, came at {[round((k[0] - begin).total_seconds() * 1000) for k in came]}; {row["title"]}')


def share(values, part):
    values = sorted(values)
    return values[min(len(values) - 1, int(len(values) * part))] if values else 0


print("keys logged by the wrong build:", wrong)
print(f'{"kind":6}{"load":12}{"build":6}{"rounds":>7}{"not whole":>10}{"keys lost":>10}{"rounds with a loss":>19}'
      f'{"handed<9":>9}{"key late, ms: 50% 95% 99% max":>32}{"handled, us: 50% 95% 99% max":>32}')
for group in sorted(groups):
    rows = groups[group]
    lost = [max(0, POSTED - r[2]) for r in rows]
    late, spent = delays[group], took[group]
    print(f"{group[0]:6}{group[1]:12}{group[2]:6}{len(rows):7}{sum(r[0] != 'whole' for r in rows):10}{sum(lost):10}{sum(x > 0 for x in lost):19}"
          f"{sum(r[1] < POSTED for r in rows):9}"
          f"{share(late, .5):14}{share(late, .95):6}{share(late, .99):6}{max(late, default=0):6}"
          f"{share(spent, .5):14}{share(spent, .95):6}{share(spent, .99):6}{max(spent, default=0):6}")
print("other lines of the input method:")
for line, count in other.most_common(14):
    print(f"{count:6} {line}")
