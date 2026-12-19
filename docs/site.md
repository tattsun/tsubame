# The official site

`site/` is tsubame's official site, <https://tattsun.github.io/tsubame/>:
one page, in Japanese only (tsubame is an input method for Japanese; the
owner's decision, 2026-12-15), for people who might use tsubame: anyone
who types Japanese on Windows or a Mac, not engineers, who go to GitHub anyway (the
owner, 2026-12-15). Plain HTML and CSS, with one small script, written by
hand: there is no build step, no generator and no dependency.

| File | What it is |
| --- | --- |
| `site/index.html` | The page |
| `site/style.css` | Its style sheet, light and dark |
| `site/download.js` | Points the two download buttons at the installer for the visitor's system ([the download buttons](#the-download-buttons)) |
| `site/mark.svg` | tsubame's mark, a swallow (tsubame means swallow): in the header and as the page's icon. In dark mode it draws itself on a pale badge. [Where it comes from](#the-mark-and-the-mascot). |
| `site/mascot.svg` | The mascot, a cheerful swallow: in the first view and above the last download button. [Where it comes from](#the-mark-and-the-mascot). |
| `site/apple-touch-icon.png` | The mark at 180 × 180 pixels on the sky blue, for iPhone and iPad home screens and bookmarks, which do not take an SVG icon |

Its facts come from the [README](../README.md), and the same rule holds:
every claim must be true of the code. When a fact in the README changes
(supported systems, privacy, the installation steps, licences), change the
site in the same pull request. It makes it plain that tsubame is a beta
(the owner, 2026-12-15): a 「ベータ版」 badge beside the name in the header
(under it on phones, where there is no room beside it), 「（ベータ版）」 on
both download buttons, and the first question, 「ベータ版とは？」: still
being tested, there may be bugs, reports are welcome on GitHub, keep the
IME used now. The badge is in the page's own navy and white, not a warning
colour. It does not list what is not done. Three facts are on the site but not in the
README, each read from the code (2026-12-15):

| On the site | Where it holds |
| --- | --- |
| The AI part runs in a state with no network, made with Windows' or macOS's own means; when that cannot be set up, the AI is not used and conversion uses the dictionary alone | On Windows, the inference process runs in an AppContainer without capabilities, where Windows does not start its sockets library, and checks that it is so; the host does not start it otherwise (`tsubame-ipc/src/worker`, [windows-testing.md](windows-testing.md)). On macOS it applies the pure-computation sandbox to itself, which allows no socket, and does not run if that fails ([macos-frontend.md](macos-frontend.md#the-inference-process)) |
| The AI does not change back a conversion the user corrected or a word the user registered | `Lattice::taught` in `tsubame-neural/src/verify.rs`: a registered word, or a spelling the user taught, is not overruled, and a spelling corrected away from is not brought back ([learning.md](learning.md#with-the-neural-lane)). A lesson fades only after many thousands of conversions without use, and then the dictionary forgets it as well |
| No account and no monthly fee; it works without a network connection | Nothing signs in anywhere; the only network use is Windows' update check (README); the macOS programs have no network code (`check-macho-imports.py`) |

**Wording** (the owner, 2026-12-15): plain, natural Japanese, as a person
would write it. No metaphors in quotation marks (such as 「仕切り」), no
dramatic contrasts (「〜ではなく〜」), no strings of short punchy sentences,
no em dashes, no exaggeration. Concrete words over images:
「ネットにつながらない状態で動かしています」 says what happens. Headings
are plain phrases, without a comma added for rhythm. The page's headline,
「打ったそばから、かしこく漢字に。」, is the owner's choice and stays as it
is.

It says what tsubame does for the person typing, in everyday words: no
model or benchmark names, no figures from measurements, no Rust, TSF,
SBOM or links into `docs/` in the body. "AI" is said plainly. The footer
keeps what has to stay: one link for developers (「開発者の方へ（GitHub）」),
the licence line with the credit the AI model's licence asks for, and the
privacy line. The page, top to bottom:

1. **First view**: what tsubame is in one headline and three sentences,
   the download button ([below](#the-download-buttons)) with the latest
   version and the links to both installers under it, and the typing
   illustration (below).
2. **「tsubame のいいところ」**: seven benefits, each a short heading, a
   few sentences and a drawn icon: converting while typing; the AI
   correcting, without undoing the user's corrections or registered words;
   dictionaries brought along (Microsoft IME, Google 日本語入力, Mozc; on
   the Mac, macOS's user dictionary too); the usual keys (Microsoft IME's
   on Windows, ことえり style on the Mac, and on both a choice of the
   three); free and open source, with no account or monthly fee, working
   offline; updating itself (Windows); and, across the full width, typed
   text never leaving the computer, with the AI part kept off the network
   (and the Mac version using no network at all).
3. **「AI が手を入れたところがわかる」** (TSU-86): the blue line under a
   phrase the AI changed while typing, and the ✦ beside the AI's
   candidate in the list, in four short paragraphs and an illustration
   (below). The heading is the owner's (2026-12-16). The line marks where
   the AI acted, not that it was right (on KNB dev, sentences with a line
   settled right less often than those without:
   [live-conversion.md](live-conversion.md#changed-phrases)), so nothing
   in the section says the AI made the text correct, and it says the AI
   can be wrong. It went up with v0.3.0, the first release that has it.
   Under the heading, 「この機能は Windows 版のみです。」: the macOS input
   method draws neither mark ([parity.md](parity.md#what-the-macos-beta-lacks-next-to-the-windows-beta)).
4. **「Windows へのインストール」** (「かんたん 3 ステップ」 until the Mac
   section came): download and open; the SmartScreen warning, drawn, with
   「詳細情報」 and 「実行」 marked 1 and 2; choosing tsubame with Windows
   key + Space. Then the Smart App Control note in plain words.
5. **「Mac へのインストール」**: which Macs; download and open the package
   (signed and notarized, so it opens as it is; the administrator's
   password); log out and in, with a sketch of the Apple menu and
   ログアウト marked; add tsubame in System Settings and choose it, with
   the 英数 and かな keys, and where the settings are (設定を開く… in the
   input menu). The steps are those of the release notes
   (`packaging/release-notes/0.5.1.md`).
6. **「よくある質問」**: what a beta is? free? safe? the Windows warning?
   going back to the previous IME? removing it (both systems)? updating on
   the Mac? what it runs on? not in Windows' keyboard list? not in the
   Mac's input sources? where to ask?
6. **The download button again**, and the footer.

## What the site promises

Privacy is the product's promise, so the site keeps it too:

- **Nothing is loaded from anywhere else**: no CDN, no web fonts, no
  analytics, no trackers, no embeds, no cookies. Fonts are the visitor's
  own: on Windows BIZ UDPGothic and BIZ UDGothic (part of Windows since
  Windows 10 version 1809), Hiragino (Maru Gothic for the headings) on
  macOS and iOS, Noto CJK elsewhere.
- **One small script, the site's own** (`site/download.js`, since
  2026-12-19, the owner's request): it points the download buttons at the
  installer for the visitor's system ([the download
  buttons](#the-download-buttons)). It reads only what the browser says
  about its system, keeps nothing (no cookie, no storage) and sends
  nothing. Nothing else on the page needs a script: the typing
  illustration is CSS animation, and the questions open with `<details>`.
  With scripts off the page works as it is.
- Every page carries a Content-Security-Policy in a `<meta>`:
  `default-src 'none'; script-src 'self'; style-src 'self'; img-src
  'self'; base-uri 'none'; form-action 'none'`. A browser then refuses
  anything else (an inline script, a script or font from elsewhere, any
  request a script makes with `fetch()` or the like), so a mistake shows at
  once instead of quietly loading a font from a CDN. It also sets
  `referrer` to `no-referrer`.
- The footer says so in one line, with what the script is for, and says
  that GitHub Pages records visitors' IP addresses: GitHub's
  [About GitHub Pages](https://docs.github.com/en/pages/getting-started-with-github-pages/about-github-pages)
  says a visitor's IP address "is logged and stored for security purposes".

[`scripts/check-links.py`](../scripts/check-links.py) holds the site to
this in CI (the Linux job of `ci.yml`, on every pull request): every
relative link in a page, SVG or style sheet names a file in `site/` (and a
`#fragment` an `id` of that page); nothing starts with `/`, because the site
is served under `/tsubame/`, not at the server's root; only a link one
follows (`<a href>`) may point elsewhere, never a style sheet, icon, image,
script or font; every page has the policy above; no file is a symbolic
link (the upload follows them). The policy may name no source but
`'self'` and `'none'`, so an inline script, `data:` or another site fails
the check. And the download links have to agree with each other
([on each release](#on-each-release)). Run it before pushing:
`python3 -I -B scripts/check-links.py`.

## The look

Pop and friendly, for everyone (the owner, 2026-12-15). The mark and the
mascot are SVG pictures the owner chose (below); every other picture is
inline SVG or CSS in the page, drawn for tsubame.

- **Colours**, from a cheerful swallow: a navy back (`#1e2a5a`, also the
  text and the outlines), a coral throat (`#f2554a`), a yellow beak and
  sun (`#ffcb2f`, the download button), a sky to fly in (`#e3f2fd`), on
  white. Each benefit has its own pale tint (lemon, sky, mint, lilac,
  peach, pink); the one about privacy is navy. In dark mode the page is a
  night sky (`#121a3a`), the tints are deep, and the icons keep a white
  badge.
  Text contrast is at least 5.2:1 in both (WCAG AA; most pairs above 7:1);
  the white step numbers on coral are 3.4:1, enough for their size (20
  pixels, bold).
- **Type**: rounded Gothic for the headings where the system has one
  (Hiragino Maru Gothic), otherwise BIZ UDPGothic; Gothic for the text,
  proportional (`palt`) in headings, lines broken between phrases where
  the browser can (`word-break: auto-phrase`).
- **Shapes**: thick navy outlines with a solid offset shadow, rounded
  corners, the sky-blue sections curved at their edges.
- **The swallows**: the mark beside the name in the header; the mascot
  flying above the typing illustration (overlapping only its title bar)
  and above the last download button. In dark mode the mark sits on a pale
  rounded badge (its own `<style>`, so the browser's tab icon gets it too)
  and the mascot gets a thin light edge, like a sticker (`drop-shadow`),
  because their navy would vanish on the night sky; their colours are
  never changed.
- **The typing illustration**: a little memo window in which
  「きょうはいいてんき」 is typed one character at a time, dotted-underlined
  as an input method shows it, pauses, and becomes 「今日はいい天気」 (the
  first candidate of tsubame's Mozc dictionary for this reading). It plays
  only when the visitor's system allows motion
  (`prefers-reduced-motion: no-preference`); otherwise, and in browsers
  without animation, it is a still picture: the reading, an arrow, the
  result. Screen readers get one sentence for it (`role="img"` with an
  `aria-label`) and a visible caption says it is an illustration.
- **The AI's marks**: the illustration copies what tsubame shows, as the
  CI probe photographed it in the Windows job (`marks-*.png`;
  [windows-frontend.md](windows-frontend.md#what-has-been-verified)).
  Above, the memo window with 「とてもきれいな字ですね」 as it is typed:
  each phrase underlined on its own, dotted where it is kana, as Edge and
  Notepad draw it, and 字 solid in the text service's blue (`#0078D4`,
  the same on both pages). Below, the candidate window in its own colours
  (`#F9F9F9`, `#F0F0F0` and the accent `#005FB8`; in dark mode `#2C2C2C`,
  `#383838` and `#60CDFF`, from `tsubame-look`): 字ですね with the star,
  drawn as the window draws it (an SVG of the same curve), and selected,
  so that the list and the text above agree. The text follows the
  selection: in the probe's photo the Space that opens the list has
  moved it to 地ですね, and the text says 地 there, without the line; moved
  back to 字ですね, the text says 字 and the line comes back, which is what
  the illustration shows. With forced colours the line and the star take
  the text's colour, on the selected row its selected text's colour, as
  tsubame's do in high contrast. Screen readers get one sentence for it,
  as for the typing illustration.
- **The download button** ends in a swallow's forked tail; under it, the
  file it downloads and the latest version, then small links to both
  installers and to the release on GitHub
  ([the download buttons](#the-download-buttons)).
- **The SmartScreen step** draws the blue warning as Windows shows it, with
  「詳細情報」 and 「実行」 ringed in yellow and numbered; keys are drawn as
  keys (`<kbd>`); the installation steps are numbered because they are a
  sequence, and the benefits are not.
- **Accessibility**: a skip link, landmarks, headings in order, every
  picture either described or hidden from screen readers (`aria-hidden`,
  or an empty `alt` on the swallows) when the text beside it says the same, a visible focus ring on
  everything that takes focus, `forced-colors` handled, readable from 320
  pixels wide.

### The mark and the mascot

Both were generated with Recraft, an image-generation AI, and chosen by
the owner (2026-12-15) from the candidates called "h2" (the mark) and "b1"
(the mascot). They were made on a paid Recraft plan (through Recraft's
API, with units the owner bought), so under §7.2 of Recraft's terms the
owner owns them; on the free plan Recraft would own them (§7.1). The SVG
files as downloaded had these SHA-256 sums:

| Picture | SHA-256 of the download |
| --- | --- |
| Mark ("h2") | `e7d763676766eefa8455f2fe6c6ebf305639c06be722a9795cda0151c8c34ecd` |
| Mascot ("b1") | `661e2f85ef10137f1fe70ff41619238438778a00449cba16ba291bdb3aca2186` |

Before they were committed, each was rebuilt from a whitelist (paths and
one linear gradient; anything else would have stopped it), which:

- removed the `<metadata>` block, a C2PA manifest (provenance: "Created by
  Recraft AI", Recraft's signing certificates, no personal details), and
  the `xmlns:c2pa` attribute;
- removed the fixed `width`, `height`, `preserveAspectRatio="none"`, the
  `style`, the identity `transform`s and the gradient's `class`es;
- removed the mascot's first path, a white rectangle over the whole canvas
  (its background), so that the sky shows around it;
- trimmed the `viewBox` to the drawing's exact bounds, with a margin of
  1 % of its size.

The coordinates are kept as generated: drawn at 1,024 pixels on white,
each cleaned file matches its download pixel for pixel (largest difference
0 for the mark, 2 of 255 for the mascot, from the removed background's
off-white). Nothing in either file refers to anything outside it: no
`href`, no URL but the SVG namespace, no script; the mark's only `url()`
is its own gradient (`#g1`). `scripts/check-links.py` checks a site SVG's
`url()`s as well as its links.

`mark.svg` then got a square `viewBox` from 0 0 (the drawing moved by a
`translate`, its numbers unchanged) and the dark-mode badge. It reads as a
swallow at 24 and 32 pixels, and at 16 as a small navy bird with a red
throat. `apple-touch-icon.png` was rendered from the cleaned mark in a
browser (a canvas, 180 pixels, the bird 78 % of the width on `#e3f2fd`);
the file has no metadata chunks.

The Windows icon is drawn from `mark.svg` by `scripts/make-icon.py`
([windows-frontend.md](windows-frontend.md#the-icon)); CI fails when the
two disagree.

To replace either: keep the original's SHA-256 here, clean it the same
way, compare it with the original at a large size, and look at the mark
at 16 pixels. For the mark, run `scripts/make-icon.py` too, and look at its
preview at 16 pixels.

### Screenshots, later

There are none: the pictures are drawings. If real screenshots are wanted
later, put them in `site/images/`, give each `img` its `width`, `height`
and an `alt` that says what it shows, inside a `<figure>` with a
`<figcaption>`, and add their rule to `style.css` (there is none yet). Keep
the drawn typing illustration unless the screenshot shows the same thing
better.

### Looking at it locally

```
python3 -m http.server --directory site 8000
```

then <http://localhost:8000/>. Opening `site/index.html` as a file works too,
except for the links to `./`.

## The download buttons

Both 「無料でダウンロード」 buttons, the first and the last, download the
installer for the visitor's system at once (the owner, 2026-12-19). The
page as written is for a visitor whose system is not known, and works so
with scripts off; `download.js` changes it when it can tell:

| The visitor's system | The button downloads | Under it |
| --- | --- | --- |
| Windows | the `.msi` (「Windows 11 用（ベータ版）」) | its file name and size; then links to the Mac package, with which Macs it is for, and to the release page |
| A Mac | the `.pkg` (「Mac 用（ベータ版）」) | 「Apple シリコン（M1 以降）・macOS 15 以降」 first, then its file name and size; then links to the Windows installer and to the release page |
| Anything else (a phone, a tablet, Linux, ChromeOS), not known, or scripts off | nothing: it opens the release page on GitHub (「Windows 11・Mac 用（ベータ版）」) | the latest version and that the button opens GitHub's page; links to both installers, with their names and sizes, and to the release page |

Every button keeps the links under it, so a wrong guess costs one more
tap: the other system's installer, and the release page (「GitHub のページ」,
for the other files: the checksums, the SBOMs, the Mac uninstaller that
the FAQ sends people to). All of them are versioned addresses on
`github.com` (`releases/download/v<version>/<file>` and
`releases/tag/v<version>`), the release the page names as the latest;
GitHub answers a file's address by sending the file as a download, so the
visitor stays on the page.

How it tells: `navigator.userAgentData.platform` where the browser has it
(Chromium browsers: `Windows` or `macOS`; any other value is "not known");
otherwise the user agent: a phone, tablet or console first (`iPhone`,
`iPad`, `iPod`, `Android`, `Mobile`, `Xbox`), then `Windows NT`, then
`Macintosh`. An iPad asks for pages with a Mac's user agent, but a Mac has
no touch screen: `Macintosh` with more than one touch point
(`navigator.maxTouchPoints`, 5 on an iPad) is taken for an iPad.

It does not guess what the browser does not say. Whether a Mac has Apple
silicon or an Intel processor, and which macOS it runs, is not in the
user agent (Safari says "Intel Mac OS X 10_15_7" on every Mac), so the
Mac button's first line says which Macs the package is for. Chromium could
tell the processor from its high-entropy hints, which the page does not
ask for. A Windows on Arm computer looks like any other Windows one too
and gets the x64 installer, as it did from the release page before; the
site does not say that ARM64 is not supported (TSU-74, [parity.md](parity.md)).

The script holds no address, file name or version. A button takes the
`href` of its system's line in the list under it (`li[data-system]`) and
its words from its own `data-windows` or `data-mac`; that line then moves
under the button without its link, and the sentence for the not-known
case (`.get-any`) is hidden. So everything a release changes stays in
`index.html`.

Checked in Chromium through Playwright on 2026-12-19 (by an AI agent,
against the page served locally, the downloads intercepted): Edge on
Windows; Firefox on Windows and Safari on a Mac with their own user
agents and no `userAgentData`, as those browsers have; Chrome on a Mac;
an iPhone; an iPad asking for the desktop page; Android; Firefox on
Linux; scripts off; and the page opened as a file. In each, a click on
the first button asked for the right address, no download left the page,
and the browser reported no policy violation. Playwright's touch
emulation reports one touch point, so the iPad case sets
`maxTouchPoints` to 5 itself.

## On each release

What a release changes is written in `site/index.html` only, never in
`download.js`: the version, in the links of both download blocks (the
`.msi`, the `.pkg` and the release page, `releases/tag/v<version>`), in
「最新版は v<version>」 and in the file names under both buttons and in step 1
of both installation sections; the date in 「最新版は」; and the sizes
beside the file names under both buttons. The page has no build step that
could write them from one value, and the script cannot either, because
the links must work without it. So they are written out, and
`scripts/check-links.py` keeps them together: a file must be linked from
its own release, each file (`.msi`, `.pkg`) from one release across the
page, a file name the text shows must be one the page links, and the
release page link and 「最新版は v…」 must name the newest release the page
links files from. A change made in one place but not another fails CI.

After publishing a release ([release.md](release.md#each-release)), read
the release:

```
gh release view --repo tattsun/tsubame --json tagName,publishedAt,assets \
  --jq '.tagName, .publishedAt, (.assets[] | select(.name | endswith(".msi") or endswith("-macos-arm64.pkg")) | .name, .size)'
```

The old version is written nowhere else on the page, so one replacement
changes all of its places (here from 0.5.1 to 0.5.2); then check, and
read the diff:

```
sed -i 's/0\.5\.1/0.5.2/g' site/index.html
python3 -I -B scripts/check-links.py
git diff site/index.html
```

Then change the date and, if they moved, the sizes by hand. The sizes are
written as GitHub's release page shows them (a megabyte of 1,048,576
bytes), to the nearest 10 MB: v0.1.0's installer is 94,101,504 bytes,
written as 約 90 MB, as in the README. v0.5.1's are 94,625,792 bytes
(90.2 MB on the release page) and 96,652,137 bytes for the Mac package
(92.2 MB), both 約 90 MB, written `約&nbsp;90&nbsp;MB` in the page so that
it is not broken across lines. Change the README's figure too if it
moves. The date is the day the release was published, in Japan's time.

If the macOS part of a release comes later than the Windows part
([release.md](release.md#each-release)), the Mac lines stay on the
previous release's package until its files are on the release, so that
the Mac button never points at a file that is not there yet. Each line
that names the package has `macos-arm64` in it, so the replacement can
leave them out, and the check allows the package to come from an older
release than the rest:

```
sed -i '/macos-arm64/!s/0\.5\.1/0.5.2/g' site/index.html
```

and the Mac lines change with a second pull request once the package is
there.

The release that is no longer a beta also removes the badge beside the
name (`.beta`), 「（ベータ版）」 from both buttons (their text and their
`data-windows` and `data-mac`) and the question 「ベータ版とは？」, with the
README's 「ベータ版です」.

## Publishing

[`pages.yml`](../.github/workflows/pages.yml) publishes `site/` on a push
to `main` that changes `site/` or the workflow, and by hand
(`gh workflow run pages.yml --ref main`). One job:

1. checks the commit out, keeping no credentials;
2. `actions/configure-pages` reads the site's settings;
3. `actions/upload-pages-artifact` packs `site/` as it is (a tar file,
   without dot files) and uploads it;
4. `actions/deploy-pages` deploys it to the `github-pages` environment.

Nothing from the repository is run: no script, no build. The token may do
nothing at the top level; the job alone gets `contents: read` (the
checkout), `pages: write` and `id-token: write` (the OIDC token
`deploy-pages` presents to GitHub Pages). It publishes only from `main`:
the job is skipped when started from another branch, and the environment
takes deployments from `main` only. Deployments do not overlap (a
concurrency group, not cancelled half-way).

The actions, each pinned by the commit its tag pointed to when checked
(2026-12-15, `gh api repos/<action>/git/ref/tags/<tag>`):

| Action | Tag | Commit |
| --- | --- | --- |
| `actions/checkout` | v7.0.1 | `3d3c42e5aac5ba805825da76410c181273ba90b1` (as in the other workflows) |
| `actions/configure-pages` | v6.0.0 | `45bfe0192ca1faeb007ade9deae92b16b8254a0d` |
| `actions/upload-pages-artifact` | v5.0.0 | `fc324d3547104276b827a68afc52ff2a11cc49c9` (it calls `actions/upload-artifact` v7.0.0, itself pinned by commit) |
| `actions/deploy-pages` | v5.0.1 | `368f82528645a54fb793d4d04e342629a3f51346` |

The workflow keeps the rules of
[`scripts/check-workflows.py`](../scripts/check-workflows.py) as they are
(pinned actions, no kept credentials, a top-level `permissions:`), which
did not need to learn anything for it: it has no `run:` step at all.

It does not run on pull requests, no other workflow waits for it, and no
check of a pull request depends on it. If it fails (GitHub Pages switched
off, an outage), the commit on `main` shows a failed `Pages` run and the
site stays as it was; nothing else is blocked. Run it again by hand once
the cause is gone.

## Switching GitHub Pages on

Done by the owner before the site's first deployment (2026-12-15). The
steps, for the record and for a repository where it is not done yet; they
need someone who administers the repository (a workflow's token cannot):

1. The repository → **Settings** → in the sidebar, under "Code and
   automation", **Pages**.
2. "Build and deployment" → **Source**: **GitHub Actions**.
3. "Custom domain": leave it empty. "Enforce HTTPS" is on for
   `github.io` addresses.
4. **Settings** → **Environments** → `github-pages` → "Deployment branches
   and tags": only `main` (seen so on 2026-12-15).
5. Publish once: **Actions** → **Pages** → **Run workflow** on `main`, or
   `gh workflow run pages.yml --ref main`.

To check it from a clone:

```
gh api 'repos/{owner}/{repo}/pages' --jq '.build_type, .html_url'
gh api 'repos/{owner}/{repo}/environments/github-pages/deployment-branch-policies' --jq '.branch_policies[].name'
```

The first prints `workflow` and the site's address, the second `main`.

If a custom domain is set later, nothing in `site/` changes (its links are
relative); the address in the README and in [docs/README.md](README.md)
does.
