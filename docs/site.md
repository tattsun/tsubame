# The official site

`site/` is tsubame's official site, <https://tattsun.github.io/tsubame/>:
one page, in Japanese, for people who type Japanese on Windows or a Mac.
Plain HTML and CSS with one small script, written by hand: there is no build
step, no generator and no dependency.

| File | What it is |
| --- | --- |
| `site/index.html` | The page |
| `site/style.css` | Its style sheet, light and dark |
| `site/download.js` | Makes the two download buttons download the installer for the visitor's system ([the download buttons](#the-download-buttons)) |
| `site/mark.svg` | tsubame's mark, a swallow (tsubame means swallow): in the header and as the page's icon. In dark mode it draws itself on a pale badge |
| `site/mascot.svg` | The mascot, a cheerful swallow: in the first view and above the last button |
| `site/apple-touch-icon.png` | The mark at 180 × 180 pixels on sky blue, for iPhone and iPad home screens, which do not take an SVG icon |

Its facts are the [README](../README.md)'s, and every claim must be true of
the code: when a fact in the README changes (supported systems, privacy, the
installation steps, licences), the same pull request changes the site. Three
claims go further than the README:

| On the site | Where it holds |
| --- | --- |
| The AI does not change back a conversion the user corrected or a word the user registered | `Lattice::taught` in `tsubame-neural/src/verify.rs` ([learning.md](learning.md)). A lesson fades only after many thousands of conversions without use, and then the dictionary forgets it as well |
| No account and no monthly fee; it works without a network connection | Nothing signs in anywhere, and only the updater uses the network ([updater.md](updater.md)) |
| A blue line under what the AI changed, and a ✦ beside its candidate | On Windows only, and the page says so. The line says where the AI acted, not that it was right: nothing on the page may say that it was |

**Wording**: plain, natural Japanese, as a person writes it, in everyday
words. No metaphors, dramatic contrasts, strings of short punchy sentences or
exaggeration; no model names, figures from measurements or terms of
programming in the body. 「AI」 is said plainly. The page says that tsubame is
a beta: a badge beside the name, 「（ベータ版）」 on both buttons and the first
question. The release that is no beta any more removes all of them.

From top to bottom: what tsubame is, with the download button and a drawing
of typing; what is good about it; the marks of the AI's changes; installing
on Windows, with the SmartScreen warning and Smart App Control; installing on
a Mac; questions; the download button again; and the footer, with the
licences, the credit that the AI model's licence asks for, and the privacy
line.

## What the site promises

Privacy is the product's promise, so the site keeps it too:

- **Nothing is loaded from anywhere else**: no CDN, no web fonts, no
  analytics, no embeds, no cookies. Fonts are the visitor's own.
- **One small script, the site's own** (`site/download.js`). It reads only
  what the browser says about its system, keeps nothing and sends nothing.
  With scripts off the page works as it is: the typing drawing is CSS, and
  the questions open with `<details>`.
- **A Content-Security-Policy** in a `<meta>` on every page: `default-src
  'none'; script-src 'self'; style-src 'self'; img-src 'self'; base-uri
  'none'; form-action 'none'`. A browser refuses anything else: an inline
  script, a font from elsewhere, any request a script makes. So the page
  cannot ask GitHub's API for the newest release, and must not be made to:
  what it says about a release is written in it. `referrer` is
  `no-referrer`.
- The footer says so, and that GitHub Pages
  [records visitors' IP addresses](https://docs.github.com/en/pages/getting-started-with-github-pages/about-github-pages).

[`scripts/check-links.py`](../scripts/check-links.py) holds the site to this
on every pull request: every relative link names a file in `site/`; nothing
starts with `/`, because the site is served under `/tsubame/`; only a link
one follows (`<a href>`) may point elsewhere; the policy names no source but
`'self'` and `'none'`; no file is a symbolic link; and what the page says
about a release agrees with itself ([on each release](#on-each-release)). Run
it before pushing: `python3 -I -B scripts/check-links.py`.

## The look

- **Colours**, from a swallow: a navy back (`#1e2a5a`, also the text and the
  outlines), a coral throat (`#f2554a`), a yellow beak (`#ffcb2f`, the
  download button), a sky (`#e3f2fd`), on white; in dark mode a night sky
  (`#121a3a`). Text contrast is at least 5.2:1 in both; the white step
  numbers on coral have 3.4:1, enough for their size.
- **Shapes and type**: thick navy outlines with a solid shadow, rounded
  corners, rounded Gothic for the headings where the system has one.
- **Drawings**, inline SVG or CSS in the page. The typing drawing moves only
  where the visitor's system allows motion (`prefers-reduced-motion`), and is
  a still picture elsewhere. The drawing of the AI's marks has the colours of
  the text service's line and of the candidate window (`tsubame-look`), and
  must keep to them.
- **Accessibility**: a skip link, landmarks, headings in order, every picture
  described or hidden from screen readers, a visible focus ring,
  `forced-colors` handled, readable from 320 pixels wide.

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
gradient, and in the mark the pale badge that dark mode shows: without the
metadata and the mascot's white background, with a `viewBox` at the drawing's
bounds. The birds' shapes and colours are the originals'.
They refer to nothing outside the file.

The Windows icon is drawn from `mark.svg` by `scripts/make-icon.py`
([windows-frontend.md](windows-frontend.md#the-icon)); CI fails when the two
disagree. To replace a picture, clean it in the same way, compare it with its
original at a large size, look at the mark at 16 pixels too, run
`scripts/make-icon.py`, and put the new sum here.

## The download buttons

The page names no release until there is one to download, and the newest one
after that. It must never link a file that is not published.

**While it names none**, both buttons open
`https://github.com/tattsun/tsubame/releases/latest`, as the link in the
header always does. GitHub leads from there to the newest release or, while
there is none, to the list of releases (a [data release](release.md#data-releases)
is a pre-release and does not count). The text under the button says how the
installers' names end. All of this is true before a release, after it, and
after the next one.

**When it names one**, each button has a list of links under it, and
`download.js` makes the button download the file for the visitor's system:

| The visitor's system | The button downloads | Under it |
| --- | --- | --- |
| Windows | the `.msi` | its name and size, then links to the Mac package and to the release page |
| A Mac | the `.pkg` | which Macs it is for, its name and size, then links to the Windows installer and to the release page |
| Anything else, not known, or scripts off | nothing: it opens the release page | the version, and links to both installers and to the release page |

The script holds no address, file name or version. A button takes the address
of its system's line in the list (`li[data-system]`) and its words from its
own `data-windows` or `data-mac`; without such a line it stays as it is.

It takes the system from `navigator.userAgentData.platform` where the browser
has it, otherwise from the user agent: phones, tablets and consoles first,
then `Windows NT`, then `Macintosh`. An iPad calls itself a Mac, but a Mac has
no touch screen, so a `Macintosh` with more than one touch point is an iPad.
The browser does not say whether a Mac has Apple silicon or which macOS it
runs, so the page says which Macs the package is for. A Windows on Arm
computer looks like any other and gets the x64 installer.

## On each release

After a release is published ([release.md](release.md)), name it on the page.
Everything to change is in the two download blocks (`<div class="get">`) of
`site/index.html`. Read the release:

```
gh release view --repo tattsun/tsubame --json tagName,publishedAt,assets \
  --jq '.tagName, .publishedAt, (.assets[] | select(.name | endswith("-x64.msi") or endswith("-macos-arm64.pkg")) | .name, .size)'
```

**If the page names no release yet**, give both buttons the release page's
address, `https://github.com/tattsun/tsubame/releases/tag/v<version>`; replace
the note of the first block; and put the list into both blocks, in the first
one in place of the list that is there:

```html
<p class="get-note">最新版は v<version>（<year> 年 <month> 月 <day> 日）です。<span class="get-any">ボタンを押すと GitHub（ソフトの置き場所）のページが開きます。下のリンクから直接ダウンロードすることもできます。</span></p>

<ul class="get-links">
  <li data-system="windows"><a href="https://github.com/tattsun/tsubame/releases/download/v<version>/tsubame-<version>-x64.msi">Windows 用をダウンロード</a> <span class="get-file"><span class="file">tsubame-<version>-x64.msi</span>（約&nbsp;<size>&nbsp;MB）</span></li>
  <li data-system="mac"><a href="https://github.com/tattsun/tsubame/releases/download/v<version>/tsubame-<version>-macos-arm64.pkg">Mac 用をダウンロード</a> <span class="get-needs">Apple シリコン（M1 以降）・macOS 15 以降</span> <span class="get-file"><span class="file">tsubame-<version>-macos-arm64.pkg</span>（約&nbsp;<size>&nbsp;MB）</span></li>
  <li><a href="https://github.com/tattsun/tsubame/releases/tag/v<version>">GitHub のページ</a>（すべてのファイル）</li>
</ul>
```

**If it names the release before**, replace the version (here 0.5.3 by
0.5.4), then the date and, if they moved, the sizes:

```
sed -i 's/0\.5\.3/0.5.4/g' site/index.html
```

The date is the day of publication in Japan's time. Sizes are those of
GitHub's release page (a megabyte of 1,048,576 bytes), to the nearest 10 MB;
the README has them too.

If the macOS part of a release comes later than the Windows part, the Mac
line stays on the release before until the package is there
(`sed -i '/macos-arm64/!s/…/…/g'`), or is left out if there is none.

Then run `python3 -I -B scripts/check-links.py` and read the diff. The check
fails if a file is linked from another version's release, if one kind of file
comes from two releases, if the text shows a file name the page does not
link, if the release page or 「v…」 in the text is not the newest release the
page links files from, or if the page names a release without linking its
files. It asks GitHub nothing: that the files are there is for the person who
makes the change to see.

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
