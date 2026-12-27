# The official site

`site/` is tsubame's official site, <https://tattsun.github.io/tsubame/>:
one page, in Japanese, for people who type Japanese on Windows or a Mac. A
window with tsubame at work comes first; each section below says what the user
gets, and shows what stands behind it, and all notes are together at the end.
Plain HTML and CSS with one small script, written by hand, but for the
recordings, which a script of this repository writes into the page. There is
no build step, no generator and no dependency.

| File | What it is |
| --- | --- |
| `site/index.html` | The page, with the [recordings](#the-recordings) |
| `site/style.css` | Its style sheet |
| `site/play.js` | Plays the recording in the window |
| `site/mascot.svg` | The mascot, a cheerful swallow: at the top, flying out of the window |
| `site/swallow-*.svg`, `site/nest-*.svg`, `site/feather.svg` | [The other swallows](#the-other-swallows), their nests and a feather, on the rules and in the free places of the sections |
| `site/mark.svg` | tsubame's mark, a swallow (tsubame means swallow): beside the name and as the page's icon. On a dark ground, such as the tabs of a dark browser, it draws itself on a pale badge |
| `site/apple-touch-icon.png` | The mark at 180 × 180 pixels on sky blue, for iPhone and iPad home screens, which do not take an SVG icon |

## What it says

Every statement must be true of the code: when a fact changes (supported
systems, privacy, the installation steps, licences), the same pull request
changes the site and the [README](../README.md). The page is short because
the README has the rest; a fact that leaves the page must be there.

| On the site | Where it holds |
| --- | --- |
| Fewer homophones to choose again: 402 → 165 of 2,167 sentences wrong by other kanji for the same reading | [evaluation.md](evaluation.md#where-conversions-go-wrong), KNB dev, the kind "different kanji, same reading": the dictionary alone, and with verification. These are the sentences to develop with, as the notes say: the settings were chosen with them. The held-out half is only ever read as totals |
| Converts without the conversion key, when the next word is begun or the user pauses | `LIVE` in `tsubame-ipc/src/settings.rs`: on by default on both systems ([live-conversion.md](live-conversion.md)). That it can be switched off, and where it does not work (sandboxed applications, those that run as administrator), is in the README |
| The model is a program of its own, and a key does not wait for it | [architecture.md](architecture.md#the-neural-lane-in-the-host), on both systems. It is the answer to the key that does not wait; what is shown does, for a moment (`patience` in [live-conversion.md](live-conversion.md#settings-and-presets)) |
| 0.044 ms for a key, 31.8 ms for the model | [benchmarks.md](benchmarks.md): one keystroke through the host with live conversion on, and the time to a verified result. Medians, each measured on its own; the notes lead to where the processors and the ways of measuring are |
| 237,915 names, as of 23 December 2026 | [names.md](names.md), also for what is hardly among them |
| Converts the same without a network | No program that converts has network code ([architecture.md](architecture.md#processes)) |
| Which programs see what is typed, and which uses the network | [architecture.md](architecture.md#processes), [updater.md](updater.md#one-program-the-only-one-on-the-network), [ipc-security.md](ipc-security.md). The settings program shows the registered words, what was learned and the input history |
| The dictionaries that can be imported, the three sets of keys | `tsubame-core/src/user/import.rs`, `tsubame-frontend/src/keymap/`; the settings of both systems offer them |
| Not installable with Smart App Control on | The README's steps for Windows |

The page says what the user gets. What tsubame cannot do, and results that are
not in its favour, are in the README, in both languages, and in these
documents: the page leads there from the notes and from the section 「導入」.
Two things are on the page all the same, because the user needs them there:
what one can stumble over when installing, and what concerns privacy. Leaving a
limit to the README must not make a sentence of the page untrue, or give a
wrong idea of tsubame: then the sentence changes.

**The notes.** No note stands among the texts: a page that is interrupted all
the time is hard to read. Heading, text and picture or table are enough to read
on. The conditions a figure was measured under (the version, the data, the
machine), the date of the names, the version that was recorded and the finer
points of privacy are in the list 「補足」 at the end of the page, each once,
with the licences and what the site promises. Nothing in the text points
there: no asterisk, no number, no "see the notes".

**Wording.** The reader is an equal:

- です and ます, also in the descriptions for screen readers and in the
  `description`; a heading ends without 「。」. Words in a table stay short.
- A heading says what the user gets, and the text under it shows what that
  rests on. No effect without something that supports it.
- The right term, also a technical one, rather than a paraphrase; the name of
  a thing as the system or the program has it.
- Plain statements, two or three sentences to a section, and no small type
  under them: a condition goes to the notes, in as few words, a proviso to the
  README.
- No jokes, metaphors, appeals to the reader or words of advertising, and no
  comparison with other input methods. They are named only for what can be
  brought from them: their dictionaries and their keys.
- Nothing may say that what the model changed is right: the blue line says
  where it acted.
- The names in the examples are places and historical ones, not of living
  people or of characters.

The page says that tsubame is free and a beta under the buttons at the top;
the release that is no beta any more removes the second. The `description` in
the page's head, which search results show, says what the user gets too.

## What the site promises

Privacy is the product's promise, so the site keeps it too:

- **Nothing is loaded from anywhere else**: no CDN, no web fonts, no
  analytics, no embeds, no cookies. Fonts are the visitor's own.
- **One small script, the site's own** (`site/play.js`). It reads the
  recording out of the page, asks for no file, keeps nothing and sends
  nothing. With scripts off everything can be read and downloaded, and the
  window shows the recording's last picture.
- **A Content-Security-Policy** in a `<meta>` on every page: `default-src
  'none'; script-src 'self'; style-src 'self'; img-src 'self'; base-uri
  'none'; form-action 'none'`. A browser refuses anything else: an inline
  script, a font from elsewhere, any request a script makes. That is why the
  recording is a block of data in the page (`<script
  type="application/json">`, which no browser runs) and not a file to fetch,
  and why the page cannot ask GitHub's API for the newest release: what it
  says about a release is written in it. `referrer` is `no-referrer`.
- The notes say so, and that GitHub Pages
  [records visitors' IP addresses](https://docs.github.com/en/pages/getting-started-with-github-pages/about-github-pages).

[`scripts/check-links.py`](../scripts/check-links.py) holds the site to this
on every pull request: every relative link names a file in `site/`; nothing
starts with `/`, because the site is served under `/tsubame/`; only a link
one follows (`<a href>`) may point elsewhere; the policy names no source but
`'self'` and `'none'`; no file is a symbolic link; and what the page says
about a release agrees with itself ([on each release](#on-each-release)). Run
both checks before pushing:

```sh
python3 -I -B scripts/check-links.py
python3 -I -B scripts/site-recording.py --check
```

## The look

- **Black on white**, also where the visitor's system is dark
  (`color-scheme: light`), and in what is written and shown one strong colour:
  the blue of the line under what the model changed (`#0078d4`). Behind the
  first screen, and only there, is a very pale sky blue (`--sky`). Text
  contrast is at least 6:1, that of the blue line 4.5:1.
- **Hairlines** divide the sections, the columns and the rows. There is none
  between the top and the window: the sky blue holds the two together, and a
  line would run behind the swallow. The window and the buttons have round
  corners.
- **Swallows** all over the page: the mascot at the top, and smaller ones in
  the sections. They are the playful part, and the only one: the text does not
  speak of them, they say nothing, and there is no scenery round them. None
  moves, and screen readers skip them (`alt=""`).
- **The mascot** flies out of the window at the top, over its edge. It is laid
  out in the row with the texts and the buttons, or on a phone floats beside
  the name, so it can lie on none of them; where it hangs over the window it
  is between the title and the button, and above the text and the candidate
  window at every moment of the replay.
- **The others have a reason to be where they are**: a rule between two
  sections is a wire to perch on; one looks up at the corrected sentence; a
  fast one is beside the speed, away from the lengths and the scale; the names
  have a nest with young; what stays in the computer has a swallow in its nest
  under the eaves, which are the rule above it; a flock is on its way where
  the section is about moving. Not every rule has a bird. A drawing lies on no
  text, button, table, candidate window or other drawing: it floats in the
  text, has a place of its own in the layout, or stands in room that is kept
  free. Look at widths from 320 to 1440 pixels, and with larger text, when a
  section changes.
- **Type**: the visitor's own sans serif (Yu Gothic, Hiragino), in few sizes.
  Sizes are in `rem`, so that a larger text in the browser's settings works.
- **The window's contents look as they do on Windows.** The lines under the
  composition are those of `crates/tsubame-tsf/src/attrs.rs`; the candidate
  window has the sizes of `crates/tsubame-tsf/src/layout.rs` and the colours
  and marks of `crates/tsubame-look`, drawn at 115 % (`--u` in `style.css` is
  one pixel at 96 DPI). When they change, the style sheet changes. The frame
  of the window is no system's.
- **The first screen** has the line that is being typed in it at 1280 × 800
  and at 390 × 844; look again when the top gets longer.
- **Accessibility**: headings in order, a description for screen readers of
  what each window shows (`class="vh"`; the pictures themselves are hidden
  from them), a visible focus ring, readable from 320 pixels wide and with
  text at 200 %. The replay takes 18 seconds, so its button stops it while it
  plays. Where the system asks for less motion it does not start by itself.

To look at it: `python3 -m http.server --directory site 8000`, then
<http://localhost:8000/>.

### The mark and the mascot

Both were generated with Recraft, an image-generation AI. Under Recraft's
terms of use (§7.2) the rights in them belong to tsubame's author. The files
as Recraft made them have these SHA-256 sums:

| Picture | SHA-256 of the original |
| --- | --- |
| Mark | `e7d763676766eefa8455f2fe6c6ebf305639c06be722a9795cda0151c8c34ecd` |
| Mascot | `661e2f85ef10137f1fe70ff41619238438778a00449cba16ba291bdb3aca2186` |

The files in `site/` are rebuilt from them with nothing but paths and one
gradient, without the metadata, with a `viewBox` at the drawing's bounds. The
birds' shapes and colours are the originals'. They refer to nothing outside
the file. The mark has a pale badge of its own for dark grounds. The mascot is
without the original's white background and its four sparkles, and its
coordinates are rounded to whole units, of which the bird is 1,897 wide, which
nearly halves the file and does not show at the size it has.

The Windows icon is drawn from `mark.svg` by `scripts/make-icon.py`
([windows-frontend.md](windows-frontend.md#the-icon)); CI fails when the two
disagree. To replace a picture, clean it in the same way, compare it with its
original at a large size, look at the mark at 16 pixels too, run
`scripts/make-icon.py`, and put the new sum here.

### The other swallows

They were written for this page as SVG, by hand and without an image
generator, and are under the repository's licences. They belong to the
mascot's family: its colours (outline `#141a49`, back `#4a5277`, belly
`#fefefd`, throat and forehead `#dc5b5b`, beak `#fbd091`; the mud of the nests
`#bb8557` and three shades beside it), round heads with its eyes, and an
outline of about 1.5 pixels at the size each has on the page. Each must be a
swallow at that size too: a forked tail, a red throat, a dark back, a white
belly. A new one is compared with the others, large and at its real size.

A perched one has the wire at 219 of its 300 units: `.wire` in `style.css`
sets it on the rule by that.

## The recordings

Everything the page shows tsubame doing, it did: the replay in the window,
the sentence with and without the model, the candidate windows with names.
[`scripts/site-recording.py`](../scripts/site-recording.py) has the texts. It
types each of them, a key at a time and at the pace of a person, into a new
engine host with default settings and nothing learned, through the state
machine of the Windows frontend
([`record.rs`](../crates/tsubame-frontend/examples/record.rs)), and writes
down what a window would show, and when. It runs on Linux. What Windows
itself adds, the drawing, is the page's.

**When to record again**: when tsubame would not do any more what the page
shows (a change of the model, the dictionary, the display policy or the
state machine that moves one of these texts), or when a text is to change.
A release alone is no reason. The notes name the version that was recorded,
and that stays true.

```sh
# The dictionary, the model, the host and the inference program:
# development.md. Then the recorder:
cargo build --release -p tsubame-frontend --example record

# Types all of it into tsubame, in about two minutes. Use the released
# version's source, and leave the computer alone meanwhile.
python3 -I -B scripts/site-recording.py record target/site-recording \
    --dict data/tsubame.dic --model data/models/zenz-v3.2-small.gguf

# Writes it into site/index.html.
python3 -I -B scripts/site-recording.py write target/site-recording
python3 -I -B scripts/site-recording.py --check
```

`record` fails when a text does not come out as the script has it, so a wrong
conversion does not get on the site unseen. Then look at the diff and at the
page. The model answers a little sooner or later every time, so a few
pictures differ between two recordings of the same version.

A new text is one's own, as somebody would write it at work, and right to the
last word when it is done. What was corrected must have been wrong. The
descriptions for screen readers beside each window are written by hand: change
them with it.

**The format.** The parts of the page between `<!-- recorded: … -->` and
`<!-- /recorded -->` are written by the script; nothing is changed there by
hand. The replay is the JSON at the end of the page, a line for each picture,
so that a diff shows what moved:

```text
[1560,0,"i原料の|C乾燥|iが",2]
 │    │  │                └ the list that is open, from `lists`, or -1
 │    │  └ the phrases of the composition: a letter for the line under it
 │    │    (i being typed, c converted, u not sure, f being chosen; a capital
 │    │    where the model changed it), and the text
 │    └ how many characters of `text` are committed
 └ milliseconds since the first key
```

CI runs `--check`: the still picture, the text for screen readers and the
version in the notes are those of the replay, and every example shows the
text that the script types.

## The downloads

The buttons at the top and in the section 「導入」 (`id="install"`): the one
at the top leads to that section, and the two there download the files
themselves, one for Windows and one for macOS, each with its steps. The page
does not guess the visitor's system: a phone's user chooses as well, and
nobody gets the wrong file. It must never link a file that is not published.

## On each release

After a release is published ([release.md](release.md)), name it on the page.
Everything to change is in the section 「導入」 of `site/index.html`. Read the
release:

```
gh release view --repo tattsun/tsubame --json tagName,publishedAt,assets \
  --jq '.tagName, .publishedAt, (.assets[] | select(.name | endswith("-x64.msi") or endswith("-macos-arm64.pkg")) | .name, .size)'
```

Replace the version in that section (here 0.5.5 by 0.5.6), then the date and,
if they moved, the sizes:

```
sed -i '/id="install"/,/<\/section>/s/0\.5\.5/0.5.6/g' site/index.html
```

The date is the day of publication in Japan's time. Sizes are those of
GitHub's release page (a megabyte of 1,048,576 bytes), to the nearest 10 MB;
the README has them too.

The versions in the notes at the end of the page say what was measured or
recorded, and stay. They are in elements with `data-as-of`, which tells the
check so.

If the macOS part of a release comes later than the Windows part, wait for
it, or leave the macOS lines on the release before
(`sed -i '/id="install"/,/<\/section>/{/macos-arm64/!s/…/…/g}'`).

Then run both checks and read the diff. `check-links.py` fails if a file is
linked from another version's release, if one kind of file comes from two
releases, if the text shows a file name the page does not link, if the
release page or a version in the text is not the newest release the page
links files from, or if a version with `data-as-of` is newer than that. It
asks GitHub nothing: that the files are there is for the person who makes the
change to see.

## Publishing

[`pages.yml`](../.github/workflows/pages.yml) publishes `site/` as it is on a
push to `main` that changes `site/` or the workflow, and by hand
(`gh workflow run pages.yml --ref main`). It runs nothing from the
repository, publishes from `main` only, and its token can write to nothing of
the repository but Pages. It does not run on pull requests, and no other
workflow waits for it: if it fails, the site stays as it was. Run it again by
hand once the cause is gone.

## Switching GitHub Pages on

Once per repository, by someone who administers it (a workflow's token
cannot):

1. **Settings** → **Pages** → "Build and deployment" → **Source**: **GitHub
   Actions**. Leave "Custom domain" empty.
2. **Settings** → **Environments** → `github-pages` → "Deployment branches and
   tags": only `main`.
3. Publish once: `gh workflow run pages.yml --ref main`.

To check it:

```
gh api 'repos/{owner}/{repo}/pages' --jq '.build_type, .html_url'
gh api 'repos/{owner}/{repo}/environments/github-pages/deployment-branch-policies' --jq '.branch_policies[].name'
```

The first prints `workflow` and the site's address, the second `main`.
