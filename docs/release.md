# Releases

[`release.yml`](../.github/workflows/release.yml) builds a release and
finishes it in CI, after one approval by the owner on GitHub. For Windows
it makes the installer with the language model, its software bill of
materials, build provenance, `SHA256SUMS`, and the update manifest the
Windows updater reads, signed by the CI key
([updater.md](updater.md#the-ci-key)), then publishes them. For macOS it
makes the bundle and its installer and uninstaller packages, unsigned,
which the owner still signs and notarizes on their own Mac
([macOS](#macos)). Windows and macOS are released independently: no
Windows job waits for a macOS job. The design, and what is still to come:
[release-ci.md](release-ci.md). The first release, v0.1.0, was published
on 2026-12-14, for Windows only.

The owner signed the update manifest of every release up to v0.5.0, the
bridge release, by hand. `packaging/update/bridge.txt` pins that release
([release-ci.md](release-ci.md#the-order-of-releases)), so from the next
release on the CI key signs the manifest and the run publishes. The
owner still signs by hand in the cases listed under
[Owner-signed releases](#owner-signed-releases); the workflow sees them by
itself and makes a draft instead of publishing.

## Starting a release

Only by hand (`workflow_dispatch`), by Home or the owner, once the
version's pull request has merged. That pull request changes the version
in `Cargo.toml` and adds the release notes,
`packaging/release-notes/<version>.md`.

```
gh workflow run release.yml --ref main -f version=0.5.0 -f commit=<the merge commit> -f publish=true
```

| Input | Default | Meaning |
|---|---|---|
| `version` | (required) | The version to release: must be the one in `Cargo.toml` |
| `commit` | (required) | The commit meant: must be the run's own, so a run started after something else merged stops at once |
| `part` | `both` | `windows`, `macos` or `both` |
| `publish` | `false` | `false`: a trial or a rehearsal, which publishes nothing |
| `owner-signs` | `false` | Leave the manifest for the owner to sign by hand ([Owner-signed releases](#owner-signed-releases)) |
| `release-files-changed` | `false` | `true` exactly when a release file changed since the release published last (below): it puts a marker in the run's name, which the approval shows |

The run is named after the version, the part and whether it publishes, so
the approval says what it approves. Only one run per version runs at a
time (`concurrency: release-<version>`): a second one waits, and nothing
is cancelled. A tag no longer starts a release, because the approved job
makes the tag.

**Modes.** The first job, `on-main`
([`scripts/release-mode.sh`](../scripts/release-mode.sh)), decides what the
run may do:

| Ref the run is started on | `publish` | Mode |
|---|---|---|
| `main` | `false` | **trial**: built, tested, attested and signed with the real credentials after the approval; nothing published, no tag. Its manifest is a trial's, which every updater refuses |
| `main` | `true` | **release** of a new version: the approved job makes the tag `v<version>` |
| `v<version>` | `true` | **release** that finishes a version whose tag exists: `part=macos` later, or `part=windows` when publishing failed after the tag was made |
| `v<version>` | `false` | **trial** |
| any other branch | `false` | **rehearsal**: stand-in keys made in the run, no environment, no attestation, nothing published; the proof of a pull request |
| any other branch with `true`, or another tag | | stops |

`on-main` stops the run before anything is built when:

- the `commit` input is not the run's commit, or the version is not the
  one in `Cargo.toml`;
- in a trial or a release, `main` does not contain the commit (`git
  merge-base --is-ancestor`), so only what a review merged is signed or
  published;
- the tag `v<version>` is on another commit; or, in a release started on
  `main`, the tag exists at all (finish that version on the tag);
- a release has no notes file;
- `release-files-changed` is not what changed (below).

**Release files.** Some files decide what the approved jobs run and whom
the updaters trust: `.github/workflows/`, `scripts/release-*`,
`scripts/check-workflows.py`, `scripts/sign-*`, `packaging/update/`,
`crates/tsubame-update/src/keys.rs`, `packaging/github-known-hosts`, and
the macOS scripts `macos-sign` runs with the entitlements it signs with
(`packaging/macos/`: `sign-programs.sh`, `check-release.sh`, `ids.sh`,
`build-pkg.sh`, `agent-plist.sh`, `compare-pkg.py`,
`check-entitlements.py`, `*.entitlements`). `check-workflows.py` fails CI
when an approved job reaches a script that is not on the list.
`main` requires CI to pass, not a review, so the approval is the only
gate on them ([release-ci.md](release-ci.md#what-guards-a-release)).
`on-main` lists those that changed since the release published last (all
of them before the first). When any did, the run must be started with
`-f release-files-changed=true`, and without it when none did; it stops
otherwise, with the list. So the marker that input puts in the run's name
(**RELEASE FILES CHANGED**), which the approval screen shows, is there
exactly when it should be. The run's summary lists the files with a link
to their changes, and `windows-sign`'s name carries the marker too.

**Trials leave nothing a release could use.** A trial's or a rehearsal's
manifest says `"product": "tsubame-trial"`, which every updater refuses,
from the first version on ([updater.md](updater.md#the-ci-key),
"Trials"). So a trial still proves that the CI key signs and that the
updater accepts its chain, but its manifest cannot be put in the real
release of that version. The owner's signing scripts refuse it as well,
and it is not attested.

`scripts/check-workflows.py` fails CI if any other job can start without
`on-main` (every job needs it, itself or through the jobs it needs), or if
the ancestry check is taken out of its script. It cannot stop someone who
may push to `main`. Who may create, move or delete a `v*` tag is for the
rulesets to decide ([Protecting the release tags](#protecting-the-release-tags)).

**Whether the CI key signs.** In a release, the CI key signs the manifest
only when all three of these hold:

- a statement in `packaging/update/ci-key.json`, signed by the owner's
  key, names the CI key;
- the bridge release is pinned in `packaging/update/bridge.txt`;
- `keys.rs` names the same keys as at the release published last (a
  change of keys is for the owner to sign).

Otherwise, or with `owner-signs=true`, the release is
[owner-signed](#owner-signed-releases). A trial signs with the CI key
whenever the statement names one, as a proof. The run's summary says
which way the manifest is signed, and why.

## The jobs

**Windows.** None of these jobs needs a macOS job.

1. **`windows-test`** runs `windows.yml` whole, on the same commit, without
   caches: the build, the import check, the fresh-machine installation,
   typing through it, the installer's own tests and uninstalling. Its tests
   run in three jobs at once, each on the package its build job uploaded,
   which is the package this release ships. The job that calls it allows
   windows.yml's jobs at most `contents: read` and `actions: read`. A
   called workflow's own permissions can only lower that, so the jobs keep
   windows.yml's `contents: read`, except `read-dump`: it is started by
   hand, skipped in a release, and asks for `actions: read`. GitHub does
   not start a run in which a called job asks for more than its caller
   allows, even a job that would be skipped. That is why the first tag
   run of v0.3.0 did not start. Pull requests never run `release.yml`, so
   `scripts/check-workflows.py` fails CI on such a call.
2. **`windows-package`** holds no secret and no token that can write. From
   that package it:
   - builds the installer's custom actions DLL again from the same commit,
     and checks its imports;
   - fetches the model from the address in `models.lock` (an immutable
     revision). The package's own `fetch-model.ps1` checks its size and
     SHA-256, and `build-installer.ps1` checks them again;
   - builds `tsubame-<version>-x64.msi` with the model
     ([installer.md](installer.md));
   - checks that the updater requires Authenticode signatures exactly when
     the workflow signs ([Signing](#signing));
   - makes the SBOM, `tsubame-<version>-x64.cdx.json` (CycloneDX 1.5).
     It has the Rust dependencies of every crate whose code is in the
     installer, from
     [cargo-cyclonedx](https://github.com/CycloneDX/cyclonedx-rust-cargo)
     0.5.10, built from its crates.io source after checking that source
     against a pinned SHA-256. From the files that pin them, it also has
     llama.cpp, the model, Mozc's dictionary data, Japan Post's edition,
     and the tools that built it
     ([`scripts/release-sbom.py`](../scripts/release-sbom.py));
   - with Authenticode on, uploads the MSI alone, the artifact SignPath is
     given ([Signing](#signing)).

   The custom actions DLL, and the installer built around it, are not
   installed again before they are released.
3. **`windows-attest-built`** (trials and releases) checks the files'
   SHA-256 against what `windows-package` reported. Then it records
   GitHub's build provenance of the MSI and the SBOM bound to it. It holds
   the token that signs attestations, and builds nothing.
4. **`windows-sign`** is in the `release` environment, so it waits for
   **the owner's approval** ([The approval](#the-approval)). It builds
   nothing and runs nothing that was built. In order, it:
   - checks the files' SHA-256 and their provenance: made by this run,
     by this repository's release workflow at this commit, on this ref, on
     GitHub's own runners
     ([`release-provenance.sh`](../scripts/release-provenance.sh));
   - with Authenticode on, sends the signing request to SignPath and waits
     for SignPath's approval; the MSI SignPath signed takes the unsigned
     one's place from here on ([Signing](#signing));
   - writes the manifest `tsubame-update-2.json` for the MSI
     ([`release-manifest.py`](../scripts/release-manifest.py)), a trial's
     in a trial;
   - signs it with the CI key
     ([`release-sign-windows.sh`](../scripts/release-sign-windows.sh)). The
     key goes from the secret into an `ssh-agent` started in that step and
     never onto the disk. Its fingerprint must be the one the statement
     names, and the signature is verified;
   - adds `tsubame-update.json`, the manifest that updaters older than the
     bridge release read. From the bridge release on, it is the bridge
     release's copy, frozen, checked against `bridge.txt` and the owner's
     keys. Before that, it is the same bytes as the new manifest, for the
     owner to sign;
   - adds the statement and `SHA256SUMS`;
   - in a release started on `main`, makes the tag `v<version>` on the
     commit with the tag key
     ([`release-tag.sh`](../scripts/release-tag.sh)). This goes over SSH,
     with GitHub's host keys pinned in `packaging/github-known-hosts`.

   Each secret reaches only the step that uses it. In a rehearsal,
   **`windows-sign-standin`** takes its place: the same script, with an
   owner's key, a CI key and a statement made in the job and thrown away
   ([`release-stand-in-keys.sh`](../scripts/release-stand-in-keys.sh)).
5. **`windows-verify`** holds nothing
   ([`release-verify-windows.sh`](../scripts/release-verify-windows.sh)).
   The release's own updater, from the tested package, reads the signed
   files offline, as the updater of the release published last would
   (`tsubame-update verify-release`, [updater.md](updater.md)). A trial's
   or a rehearsal's manifest must be refused by the updater as a
   release's, and a trial's is verified with `verify-release --trial`. In
   a rehearsal no updater trusts the keys, so `ssh-keygen` checks the
   stand-in signatures instead. A manifest the owner still has to sign is
   only read. With Authenticode on, in a trial or a release, it checks
   every signature in and on the MSI and installs and removes the signed
   MSI ([`release-verify-authenticode.ps1`](../scripts/release-verify-authenticode.ps1)).
6. **`windows-attest-signed`** (releases only) records the provenance of
   the manifest. The owner's signing scripts check it before the owner
   signs one by hand. With Authenticode on, also that of the signed MSI,
   and the SBOM bound to it.
7. **`windows-publish`** (releases only) publishes the GitHub release, with
   the notes file and every Windows file, marked *latest*. For an
   owner-signed release it makes a draft instead
   ([`release-publish-windows.sh`](../scripts/release-publish-windows.sh)).
   It never publishes over a release that exists.

**macOS.** These jobs run only when the repository variable `APPLE_TEAM_ID`
is set ([macOS](#macos)).

1. **`macos-team`** looks at the variable. When it is unset, the release
   has no macOS files: the macOS jobs below are skipped, the run's summary
   and its annotations say so, and the Windows release goes on. When it is
   set to anything but a Team ID, it stops the macOS part.
2. **`macos-test`** runs `macos.yml` whole, on the same commit: the macOS
   tests, the frontend's typing test on macOS 15 and 26, and the
   installer packages installed and removed
   ([macos-installer.md](macos-installer.md#what-ci-checks)). Its call
   allows `contents: read`, `id-token: write` and `attestations: write`.
   Its `attest` job, which records the nightly testers' package's
   provenance and is skipped in a release, asks for the last two. Its
   other jobs keep `macos.yml`'s `contents: read`.
3. **`macos-package`**, on a macOS 26 runner:
   - fetches llama.cpp, the model and the dictionary data, each checked
     against its SHA-256 by its script, and builds the dictionary;
   - builds the bundle for the owner's team (the repository variable
     `APPLE_TEAM_ID`), with its licences and `BUILD-INFO.txt`;
   - runs the import check on it, and the part of `check-release.sh` that
     needs no signature (every program built for the team);
   - makes these files, all unsigned
     ([`build-release.sh`](../packaging/macos/build-release.sh)):
     `tsubame-<version>-macos-arm64-unsigned.tar.gz` (the bundle),
     `tsubame-<version>-macos-arm64-unsigned.pkg` (the installer package)
     and `tsubame-uninstall-unsigned.pkg` (the uninstaller package);
   - makes the SBOM, `tsubame-<version>-macos-arm64.cdx.json`, as for
     Windows. It covers the crates `build-bundle.sh` builds into the
     bundle, with the runner's Xcode as the tool that built it;
   - writes `SHA256SUMS` of those files.
4. **`macos-attest-built`** (trials and releases) records the build
   provenance of the tar file and both packages, and the SBOM bound to the
   installer package.
5. **`macos-sign`** (trials and releases), after the owner's approval of
   the `release` environment, on a macOS 26 runner, building nothing and
   running nothing that was built:
   - checks each file against `macos-package`'s SHA-256 and GitHub's
     provenance in this run
     ([`release-check-macos.sh`](../scripts/release-check-macos.sh));
   - makes a keychain of its own from the `.p12` (one with both
     identities, or one for each) and finds one valid identity of each
     kind for the team
     ([`release-keychain-macos.sh`](../scripts/release-keychain-macos.sh));
     the log shows their SHA-1 hashes and the Team ID;
   - signs, notarizes and staples
     ([`release-sign-macos.sh`](../scripts/release-sign-macos.sh), steps 3
     to 5 of [the fallback](#the-fallback-signing-on-the-owners-mac), the
     notary service reached with the API key);
   - deletes the keychain, whatever happened.

   In a rehearsal, `macos-sign-standin` runs the same scripts with
   self-signed stand-ins for the identities, made in the job, one `.p12`
   for each (as the owner's are), and does not notarize.
6. **`macos-try`** (trials and releases), holding nothing, on macOS 15 and
   26 at once
   ([`ci-try-release.sh`](../packaging/macos/ci-try-release.sh)): the
   signed package with a download's quarantine mark, stapled and accepted
   by Gatekeeper; installed with `installer`; the bundle signed by the
   team and accepted; its host answering; the typing test through it
   (`ci-typing.sh`); then the uninstaller, after which nothing is left.
7. **`macos-attest-signed`** (releases only) records the provenance of the
   two signed packages.
8. **`macos-attach`** (releases only) adds the files to the release
   `windows-publish` made, published or a draft, or, in a run of the macOS
   part alone, to the version's release: the signed packages, the
   unsigned files, the SBOM and `SHA256SUMS-macos`
   ([`release-attach-macos.sh`](../scripts/release-attach-macos.sh)). It
   removes the line of the notes that said the Mac files would follow. A
   failed Windows part gets nothing attached.

Every job's files are kept as workflow artifacts for 14 days (3 in a
rehearsal).

Attestations are not made in a rehearsal. They are signed through
Sigstore and recorded in its public transparency log, permanently, with
the repository, workflow and commit. That is the point for a release, and
noise for a pull request's proof.

**What check-workflows.py holds the workflow to**
([release-ci.md](release-ci.md#what-check-workflowspy-enforces)):

- it is started by hand only;
- only `windows-sign` and `macos-sign` are in the environment,
  only in trials and releases, and only they have secrets: each by name,
  in a step's `env:`;
- the signing, attest and publishing jobs run only what an allowlist
  names: `set`, `cd`, `printf`, `echo`, `sha256sum`, `cmp`, `tr` and the
  release scripts, with no command substitution; no build tool appears
  in those scripts or the repository's scripts they run, and those run
  other programs by name, the system's by path, never one through a
  variable or by another path (such as a program of the bundle); and
  every repository script they reach is a release file (below);
- the signing jobs use no action but checkout, download-artifact,
  upload-artifact and SignPath's, and may read the repository and
  attestations, nothing more;
- the token that signs attestations goes only to the attest jobs (and the
  call of `macos.yml`);
- only `windows-publish` and `macos-attach` may write to the repository,
  only in a release and after a signing job;
- no Windows job needs a macOS job;
- the stand-ins run in rehearsals only, with the same signing script;
- every job's key, and every expression (also over several lines), is
  one the check reads.

Each rule has a self-test with an example of the mistake. It is a lint
that keeps honest mistakes out, not a boundary: whoever can change
`main` can change it too, which is what the release files' marker is for.

**Caches.** A release restores none. `macos.yml` restores the same kinds
on its own runs as `windows.yml`, and is called with `without-caches` too;
`scripts/check-workflows.py` holds both to the rule below and refuses a
call of any other workflow from `release.yml`. `windows.yml` restores four
on its own runs: the llama.cpp source archive (checked against its SHA-256 again
after restoring), the llama.cpp build (not checked again: compiled
objects), the dictionary data (checked file by file again, except the
extracted KNB corpus, trusted by a marker of its archive; it is measured
against, never built in), and the model (used by tests only). A release
run could read those from `main`, where any step of any workflow run on
`main` can write a cache entry (a pull request cannot: GitHub scopes
caches to the ref and the default branch). So nothing that runs on `main`
may run code from a pull request: the MSIX experiment, which runs another
run's package elevated, takes only runs of this repository's own code
(the second security review found it would take a fork's pull request
whose branch was named `main`). Decided (2026-12-12): releases are built
without caches. `release.yml` runs `windows.yml` with `without-caches:
true`, and each of its cache steps is skipped then, so everything is
fetched, checked and built in the run itself; `scripts/check-workflows.py`
fails CI if a step of `windows.yml` that restores or saves a cache
(`actions/cache` and its sub-actions, the known caching actions, or a
`cache:` input) does not have exactly that condition, or if a job of
`release.yml` itself has such a step.

**Third-party actions** in the workflow, each pinned by commit:
`actions/checkout`, `actions/download-artifact`, `actions/upload-artifact`
and `actions/attest`. With Authenticode on, SignPath's own action will be
added ([Signing](#signing)).

## The approval

When a run reaches `windows-sign`, GitHub notifies the owner (the mobile
app, or email). On the phone: the notification → **Review deployments** →
tick `release` → **Approve and deploy**. The page shows the run's name
(version, part, whether it publishes, and **RELEASE FILES CHANGED** when
release files changed since the release published last) and its commit.
The run's summary, written by `on-main`, says the mode, the tag, and
whether the CI key or the owner signs the manifest, and why. Approve only
a run that Home announced, for the version and commit it named. With the
marker, first read the summary's list of release files and their
changes (its link): what the approved job runs is what is on `main`, and
`main` requires CI to pass, not a review.

The token Home and the agents use cannot approve a deployment. An AI agent
checked this on 2026-12-17 with a request that changes nothing: GitHub
refused it, asking for `deployments=write`
([release-ci.md](release-ci.md#what-guards-a-release)). Each signing job
asks for its own approval, so a part that reaches its gate later asks for
a second tap (the owner's decision of 2026-12-17): GitHub approves only
the jobs waiting at the time of a tap. The macOS part is usually the
later one (its tests take longer, and macOS runners are often busy).
`macos-sign`'s approval says "macOS: signed and notarized (after the
approval)". When `windows-publish` is done while the Mac part is still on
its way, its summary says that another approval will come.

## Protecting the release tags

A `v*` tag marks a released commit, and `gh attestation verify
--source-ref` (below) trusts what was built from it. So only the
repository's administrators may move or delete one. That was the owner's
decision of 2026-12-12 on N3 of the
[second security review](security-review-2026-12-12-round2.md). Since
releases finish in CI, `windows-sign` creates the tag with the tag key, a
deploy key, which may create a `v*` tag and never move or delete one.
These are *rulesets*, settings of the repository, not of a workflow:

- **`Release tags`** (set by the owner on 2026-12-12, before the first
  release): target `v*`; **Restrict updates**, **Restrict deletions**,
  **Block force pushes**; bypass: *Repository admin* only. Until the
  owner's one-time steps, it restricts creations too.
- **`Release tag creation`** (one of [the owner's one-time
  steps](#the-owners-one-time-steps-in-order)): target `v*`; **Restrict
  creations**; bypass: *Repository admin* and **Deploy keys**.

The agent that did the first ruleset's other work could not create it.
GitHub refused its token ("Resource not accessible by personal access
token"), and that was not worked around. An AI agent checked the first
ruleset with the commands below on 2026-12-15. The steps to make a
ruleset, in GitHub's web interface, as someone who administers the
repository:

1. The repository → **Settings** → in the sidebar, under "Code and
   automation", **Rules** → **Rulesets**.
2. **New ruleset** → **New tag ruleset**.
3. "Ruleset name": as above.
4. "Enforcement status": it starts as **Disabled**; choose **Active**.
5. "Bypass list": **Add bypass** → search for *Repository admin*, select
   it under "Suggestions" → **Add Selected**. Next to it, "Always allow"
   stays as it is. For `Release tag creation` only, also **Deploy keys**.
   Add nothing else: not the *Write* or *Maintain* role, no app.
6. "Target tags": **Add a target** → **Include by pattern** → `v*` →
   **Add Inclusion pattern**. No exclusions.
7. "Tag protections": tick the rules named above.
8. **Create**.

To check them afterwards, from a clone with the GitHub CLI:

```
gh api 'repos/{owner}/{repo}/rulesets' --jq '.[] | [.id, .name, .target, .enforcement] | @tsv'
gh api 'repos/{owner}/{repo}/rulesets/<id>' --jq '.conditions, .rules, .bypass_actors'
```

The first must show both `tag` rulesets, `active`. For each, the second
must show `refs/tags/v*` included and the rules above: `update`,
`deletion` and `non_fast_forward` for `Release tags`, `creation` for
`Release tag creation`. It must also show the bypass actors: one of type
`RepositoryRole`, plus `DeployKey` for the second. Do not push a `v*` tag
to try them.

## Each release

1. Home: the version's pull request (the version in `Cargo.toml`, and the
   notes in `packaging/release-notes/<version>.md`), reviewed and merged.
2. Home: `gh workflow run release.yml --ref main -f version=<version> -f
   commit=<its merge commit> -f publish=true` (with `-f
   release-files-changed=true` when release files changed since the last
   release; `on-main` says so if it is missing), and tells the owner the
   version and commit, and which release files changed.
3. The owner: the approval, on the phone ([The approval](#the-approval)),
   and a second one when `macos-sign` gets there later. Once Authenticode
   is on, also the signing request in SignPath.
4. The run publishes the Windows part. Check it from a Windows computer
   with an earlier version installed and updates on: *Check now*
   in the settings (*Updates*). The scheduled task then runs at once, as
   it does every day: it installs the new version, and the page says so.
   (`tsubame-update.exe check` in a terminal is no substitute: it does not
   know the sequence number the task remembered, so it cannot show a
   refusal of an older manifest, and it installs nothing.)
5. Home updates the official site from the published release: the
   versioned download links under both download buttons (the `.msi`, the
   `.pkg`, the release page), the version, date, file names and sizes
   beside them, and the file names in the first step of both installation
   sections (Windows and Mac), in `site/index.html`
   ([site.md](site.md#on-each-release): one replacement of the version,
   then the date and sizes; `scripts/check-links.py` fails if they
   disagree). This goes in a pull request like any other; `pages.yml`
   publishes it when it merges. If the macOS part comes later (step 6),
   the Mac lines stay on the previous release's package and change when
   its files are on the release.
6. If the macOS part did not make it, Home starts it again later on the
   tag: `gh workflow run release.yml --ref v<version> -f version=<version>
   -f commit=<the same commit> -f part=macos -f publish=true`. If CI
   cannot sign it at all, the owner signs it on their Mac
   ([the fallback](#the-fallback-signing-on-the-owners-mac)).

Good to know:

- A release with a mistake is not taken back by deleting it: updaters that
  installed it keep it, and they never install an older version. Publish
  a fixed version with a higher number.
- `MINIMUM_VERSION` at the top of the release workflow is the oldest
  version a release updates; older installations are told to install by
  hand. Raise it in a reviewed change when a release cannot update from
  older ones.
- Without the manifest's `.sig` the updater offers nothing ("not
  signed (yet)").
- Never publish a release as a **pre-release**: the updater asks GitHub
  for the latest release, and GitHub never counts a pre-release as the
  latest.

## Owner-signed releases

The owner signs the manifest by hand when:

- no bridge release is pinned yet: the bridge release itself, and anything
  before it;
- the release changes keys;
- no statement names a CI key, or the statement is revoked;
- or the run was started with `owner-signs=true`.

The run is the same, approval included. `windows-sign` leaves the manifest
unsigned and makes the tag. Before the bridge release, the manifest is
under both names, the same bytes. After it, `tsubame-update.json` is the
bridge release's, signed and frozen, and only `tsubame-update-2.json` is
left to sign. `windows-publish` makes a *draft* with the notes, and
the macOS part, signed in CI as in any release, adds its files to it
(`macos-attach`). Then the owner signs the manifest on their own machine,
never in CI.

**Once, before the first owner-signed release:**

- `git`, and `gh` signed in (`gh auth login`) with access to the
  repository. A `gh` recent enough that `gh attestation verify --help`
  lists `--source-digest`; the script stops if it does not.
- OpenSSH 8.1 or later (`ssh -V` says the version). Windows 11 has it
  (`C:\Windows\System32\OpenSSH\ssh-keygen.exe`); so has macOS.
- The password manager's SSH agent, on, with the signing key in it.
  - Windows: Windows' own `ssh-keygen` talks to the agent through the pipe
    `\\.\pipe\openssh-ssh-agent`. If Windows' "OpenSSH Authentication
    Agent" service runs, stop it and set it to disabled, so that the pipe
    is the password manager's.
  - macOS and Linux: `SSH_AUTH_SOCK` points at the password manager's
    agent.
- A clone of this repository, with its tags. The script reads the public
  keys and the release workflow from it at the tag's commit, and the key
  to sign with at the tag of the release published last (below).

**For each owner-signed release**, after the run has made the draft:

1. Fetch the tag the run made, check it out (`git fetch --tags`, then `git
   checkout v0.5.0`) and run, in the clone:
   - Windows (PowerShell):
     `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\sign-update-manifest.ps1 -Tag v0.5.0`
   - macOS or Linux: `scripts/sign-update-manifest.sh v0.5.0`

   The script takes the commit from **your clone's** tag, not from
   GitHub, and stops unless that commit is checked out. It reads the keys
   and the release workflow from that commit. Then it downloads the
   draft's manifest, installers and `SHA256SUMS`, and checks:
   - the release is a draft, and the manifest is for this version;
   - the manifest names the commit's keys, its `MINIMUM_VERSION`, and
     `authenticode` on exactly when its `SIGNING` is not `off` (the
     scripts know `off` and `signpath`, and stop at any other value); a
     `publisher` only with signing on (the script shows it: is it the
     name in the certificate?);
   - the manifest's `sequence` (when it was written) is between a day
     before the release's date on GitHub and now, and above the sequence
     of the manifest of the release published last. That date
     (`createdAt`) is the date of the tagged commit, not when the draft
     was made: for v0.2.0, 17:29:56 UTC on 2026-12-15, the merge commit's
     time, while the draft was made at 23:21. So the earliest sequence
     accepted is a day before the commit, which may be well before the
     draft;
   - each installer has the manifest's name, size and SHA-256, and is in
     `SHA256SUMS`;
   - before the bridge release, `tsubame-update-2.json` is the same bytes
     as `tsubame-update.json`. After it, the draft's `tsubame-update.json`
     and its `.sig` have the SHA-256 that `bridge.txt` at the commit pins;
   - GitHub's provenance of each installer **and of the manifest**:
     made by this repository's release workflow, as that workflow is at
     the commit, from the commit, in a run on the tag or on `main`, on
     GitHub's own runners (`gh attestation verify` with `--source-digest`
     and `--signer-digest` set to the commit, and
     `--deny-self-hosted-runners`). So a draft whose files someone else
     built, from another commit or with another workflow, is refused,
     even if the tag was moved and moved back.

   It signs with a key the installed updaters trust: the public key comes
   from `keys.rs` at the tag of the release published last (in your
   clone; `-KeyFrom <ref>`, `--key-from <ref>` names another commit),
   not from the new commit, whose keys a release that changes keys has
   replaced. A release that names another spare key must be signed with
   the spare (`-Spare`, `--spare`); the script stops otherwise. It shows
   the manifest with the commit it was made from, says which key and
   whose `keys.rs`, and asks the agent to sign it (`ssh-keygen -Y sign -n
   tsubame-update`). **The
   password manager asks for approval: approve only a signature you
   started just now.** Then the script verifies the signature and uploads
   it. Before the bridge release it goes up as `tsubame-update.json.sig`,
   and the same file as `tsubame-update-2.json.sig`. After it, it goes up
   as `tsubame-update-2.json.sig` alone. At the first problem the script
   stops, says why, and uploads nothing.
2. The macOS part signs in CI as in any release: `macos-attach` adds its
   files to the draft (a second tap if `macos-sign` reaches its approval
   later). Only if it cannot finish, sign on a Mac
   ([the fallback](#the-fallback-signing-on-the-owners-mac)).
3. Open the draft on GitHub. It has `tsubame-<version>-x64.msi`,
   `tsubame-<version>-x64.cdx.json`, `tsubame-update.json`,
   `tsubame-update-2.json`, both `.sig` files, the statement if there is
   one, `SHA256SUMS`, and the macOS files with `SHA256SUMS-macos` ([the
   table below](#macos)).
   Read the notes.
4. Publish it as an ordinary release, marked *latest*, then go on from
   step 4 of [Each release](#each-release).

The script never signs anything but the draft's manifest, and the private
key never leaves the password manager: `ssh-keygen` gets the public key
and the agent signs. A release that changes keys is signed with a key the
installed updaters trust now, which the script takes from the release
published last
([updater.md](updater.md#replacing-keys-from-the-updaters-first-version)).
That is the signing key when only the signing key changes and it is not
lost or stolen. It is the spare (`-Spare`, `--spare`) when the spare
changes too, or when the signing key is lost or stolen. A release
published unsigned can be signed afterwards only by making a new one,
because the script signs drafts only.

**Tried in CI.** `build + tests (windows-latest)` runs both scripts end
to end ([`ci-owner-signing.sh`](../scripts/ci-owner-signing.sh)), with
keys made there and thrown away. The `.ps1` runs in Windows PowerShell,
as above, and in PowerShell 7, through Windows' own agent; the `.sh`
runs through Git's. The drafts are made by `release-sign-windows.sh`, as
`windows-sign` leaves them for the owner, and GitHub is replaced by a
stand-in for `gh` ([`ci-gh-stand-in.py`](../scripts/ci-gh-stand-in.py)),
which answers the calls the scripts make as `gh` does, from a directory.
After the bridge release, each script refuses provenance of a run on
another branch, a `tsubame-update.json` that is not the one `bridge.txt`
pins, and a draft signed already. With provenance of a run on `main` it
signs `tsubame-update-2.json` alone, with the signing key, and leaves
the bridge's files as they were. Before the bridge it signs once, under
both names. It refuses a trial's manifest. What this does not try:
GitHub itself, and the password manager's agent.

## The owner's one-time steps, in order

On the owner's own machine, signed in to GitHub with `gh` as the
repository's administrator. Nothing below goes into the repository except
public keys, a statement and its signature.

1. **Sign-in.** Sign in to GitHub with a security key or a passkey, not a
   code from an app or a text message (Settings → Password and
   authentication). The approval is only as strong as the sign-in.
2. **Home's token.** Check that the token Home and the agents use has no
   *Deployments*, *Environments*, *Secrets*, *Variables* or
   *Administration* permission with write access (fine-grained token
   settings). Home checks the first again before each release.
3. **The environment.** The repository → Settings → Environments → New
   environment `release` (if a run has already made it, GitHub made it
   unprotected: edit it all the same, before any secret goes in):
   - **Required reviewers**: the owner;
   - **Prevent self-review**: off. Home starts the runs with the owner's
     account, so turning it on would lock the owner out of their own
     approval;
   - **Allow administrators to bypass configured protection rules**: off;
   - **Deployment branches and tags**: *Selected branches and tags*:
     branch `main`, tag `v*`.
4. **The tag rulesets**, in this order, so that creating a tag is never
   unrestricted in between
   ([Protecting the release tags](#protecting-the-release-tags)):
   - first, the new tag ruleset `Release tag creation`: **Active**; target
     `v*`; **Restrict creations** only; bypass: *Repository admin* and
     **Deploy keys**;
   - then, in `Release tags`, untick **Restrict creations**. Keep
     **Restrict updates**, **Restrict deletions** and **Block force
     pushes**, and keep *Repository admin* as its only bypass. The tag key
     can then create a `v*` tag, but never move or delete one.
5. **The tag key.**
   ```
   ssh-keygen -t ed25519 -N "" -C "tsubame release tags" -f tag-key
   gh repo deploy-key add tag-key.pub --allow-write --title "release tags"
   gh secret set --env release RELEASE_TAG_KEY < tag-key
   ```
   Then delete both files. Then check that it is the only deploy key that
   may write, since the creation bypass of `Release tag creation` covers
   every deploy key; and that no other ruleset lets deploy keys pass:
   ```
   gh api 'repos/{owner}/{repo}/keys' --jq '.[] | [.id, .title, .read_only] | @tsv'
   gh api 'repos/{owner}/{repo}/rulesets' --jq '.[] | [.id, .name] | @tsv'
   gh api 'repos/{owner}/{repo}/rulesets/<id>' --jq '.name, .bypass_actors'
   ```
   The first must show `release tags` with `false` and every other key
   with `true` (delete any other that may write, or add it again read
   only). For every ruleset but `Release tag creation`, the last must show
   no actor of type `DeployKey`: not for `Default Branch`, which guards
   `main`, nor for `Release tags`. Do the same check whenever a deploy key
   is added.
6. **The CI key for the update manifest.**
   ```
   ssh-keygen -t rsa -b 4096 -N "" -C "tsubame-update-ci" -f ci-key
   gh secret set --env release UPDATE_CI_KEY < ci-key
   ```
   Delete `ci-key` (the private half). Keep `ci-key.pub` for the next step.
7. **The statement**, with the main key in the password manager's agent, in
   a clone at `main`: `scripts\sign-ci-key.ps1 -Key ci-key.pub` (or
   `scripts/sign-ci-key.sh ci-key.pub`). Approve the signature in the
   password manager. Hand the two files it writes to Home, which commits
   them ([updater.md](updater.md#the-ci-key)). They are public.
8. **Apple**, for the macOS part, which `macos-sign` signs and notarizes
   ([macOS](#macos)). Without these, `macos-sign` stops after its
   approval and the Windows part goes on.
   - **The Developer ID identities**, exported from Keychain Access on the
     Mac that has them, each with its private key, as `.p12` files with a
     new, long password. Either layout works
     ([`release-keychain-macos.sh`](../scripts/release-keychain-macos.sh)
     takes both, and stops unless it finds one valid identity of each
     kind for the team):
     - **one `.p12` with both**: select the *Developer ID Application* and
       the *Developer ID Installer* identity → Export 2 items. It goes
       into `APPLE_DEVELOPER_ID_P12` and `APPLE_DEVELOPER_ID_PASSWORD`;
       the two installer secrets stay unset;
     - **two `.p12` files**, one identity each, each with its own
       password: the Application one goes into `APPLE_DEVELOPER_ID_P12`
       and `APPLE_DEVELOPER_ID_PASSWORD`, the Installer one into
       `APPLE_DEVELOPER_ID_INSTALLER_P12` and
       `APPLE_DEVELOPER_ID_INSTALLER_PASSWORD`. Set both installer
       secrets or neither: with one of them alone, the job stops.

     A `.p12` may also hold Apple's *Developer ID Certification
     Authority* (G2) certificate, which issued the identities, or only
     the identity's own certificate: an `openssl pkcs12` re-export keeps
     every certificate of its input, and with `-clcerts` only the
     identity's. Both work: the job looks for the intermediate in its
     keychain (where a `.p12` puts it), in the runner's System keychain
     and in the keychain search list, and fetches it from Apple (checked
     against a pinned SHA-256) only when it is in none of them.

     The commands below call the files `application.p12` and
     `installer.p12` (rename them, or put their names in). They upload
     from any computer with `gh` signed in as the owner. First, check
     that each `.p12` holds its private key, on a Mac or in Git Bash (here
     the Installer one; `application.p12` likewise):
     ```
     openssl pkcs12 -in installer.p12 -nocerts -nodes | grep -c 'BEGIN.*PRIVATE KEY'
     ```
     It asks for the password and must print `1`. The key goes through
     the pipe to `grep`, which only counts it: nothing is written to disk.
     A `.p12` from an older macOS is encrypted with algorithms that
     OpenSSL 3 (Git Bash's, Homebrew's) reads only with `-legacy`: add it
     after `pkcs12` when the error names one, such as `RC2-40-CBC`.
     macOS's own `/usr/bin/openssl` (LibreSSL) has no such option and
     reads them as they are. Then, for two files, on a Mac (each password
     command asks for the password):
     ```
     base64 -i application.p12 | gh secret set --env release APPLE_DEVELOPER_ID_P12
     gh secret set --env release APPLE_DEVELOPER_ID_PASSWORD
     base64 -i installer.p12 | gh secret set --env release APPLE_DEVELOPER_ID_INSTALLER_P12
     gh secret set --env release APPLE_DEVELOPER_ID_INSTALLER_PASSWORD
     ```
     in PowerShell on Windows (likewise):
     ```
     [Convert]::ToBase64String([IO.File]::ReadAllBytes((Resolve-Path application.p12).ProviderPath)) | gh secret set --env release APPLE_DEVELOPER_ID_P12
     gh secret set --env release APPLE_DEVELOPER_ID_PASSWORD
     [Convert]::ToBase64String([IO.File]::ReadAllBytes((Resolve-Path installer.p12).ProviderPath)) | gh secret set --env release APPLE_DEVELOPER_ID_INSTALLER_P12
     gh secret set --env release APPLE_DEVELOPER_ID_INSTALLER_PASSWORD
     ```
     or in Git Bash on Windows, where `gh` may not be able to ask, so
     `read -s` asks instead (the password is shown nowhere and kept in no
     file or history; `printf` is a built-in of bash, so no process list
     shows it either):
     ```
     base64 -w0 application.p12 | gh secret set --env release APPLE_DEVELOPER_ID_P12
     read -rsp 'Application .p12 password: ' p && printf '%s' "$p" | gh secret set --env release APPLE_DEVELOPER_ID_PASSWORD; unset p
     base64 -w0 installer.p12 | gh secret set --env release APPLE_DEVELOPER_ID_INSTALLER_P12
     read -rsp 'Installer .p12 password: ' p && printf '%s' "$p" | gh secret set --env release APPLE_DEVELOPER_ID_INSTALLER_PASSWORD; unset p
     ```
     For one `.p12` with both, only the first two lines, with that file.
     `gh secret list --env release` shows which are set (names and dates,
     never values); a switch back to one file deletes the two installer
     secrets (`gh secret delete --env release <name>`). Then delete the
     `.p12` files;
   - App Store Connect → Users and Access → Integrations → App Store
     Connect API → **Team Keys** → generate a key with **Developer**
     access, the least that notarizes (if Apple refuses it for
     notarization, App Manager). Only the Account Holder can first turn
     on API access. Download the `.p8` (Apple allows it once), then
     ```
     gh secret set --env release APPLE_NOTARY_KEY < AuthKey_<key id>.p8
     gh secret set --env release APPLE_NOTARY_KEY_ID
     gh secret set --env release APPLE_NOTARY_ISSUER
     ```
     and delete the `.p8`. A lost one is revoked and generated again;
   - the repository variable `APPLE_TEAM_ID`, if it is not set yet
     ([macOS](#macos)).
9. **Release immutability** stays off: Settings → General → Releases.
10. **Later, SignPath** ([Signing](#signing)). Apply to SignPath Foundation
    once its conditions are met. In the application, ask whether SignPath
    can sign the installer's custom actions DLL inside the MSI's Binary
    table, beside the programs in its files. If it cannot, signing needs
    two requests per release (the programs and the DLL before the MSI is
    built, then the MSI), so two approvals in SignPath and two taps.
    When SignPath approves:
    - create the project in SignPath with the repository's artifact
      configuration, `packaging/windows/signpath.xml` (pasted; a change
      to the file is pasted again);
    - add a release-signing policy with the owner as approver;
    - set origin verification to GitHub and GitHub-hosted runners only;
    - make a CI user's token: `gh secret set --env release
      SIGNPATH_API_TOKEN`;
    - set the repository variables `SIGNPATH_ORGANIZATION_ID`,
      `SIGNPATH_PROJECT_SLUG`, `SIGNPATH_POLICY_SLUG` and
      `PUBLISHER_NAME`.

    Then comes the pull request that switches signing on.

## Checking a release

```
sha256sum -c SHA256SUMS
gh attestation verify tsubame-<version>-x64.msi --repo tattsun/tsubame \
  --signer-workflow tattsun/tsubame/.github/workflows/release.yml \
  --source-ref refs/heads/main \
  --source-digest <commit> --signer-digest <commit> --deny-self-hosted-runners
```

The second shows which workflow run, on which commit, built the file. With
`--repo` alone it would accept any workflow of the repository:
`--signer-workflow` and `--source-ref` hold it to the release workflow run
on `main`. A release started on `main` (since TSU-121) is attested with
`refs/heads/main`; one that ran on its tag (every release before, and a
part finished later on the tag) with `refs/tags/v<version>`. A rehearsal,
on another branch, attests nothing. A tag can be moved, so
`--source-digest` and `--signer-digest` hold the check to the commit. That
is the 40 hexadecimal digits `git rev-parse v<version>^{commit}` prints
in a clone you trust: the certificate GitHub's attestation carries has
the commit exactly so, without a prefix. `--deny-self-hosted-runners`
holds it to GitHub's own runners. The manifest, `tsubame-update-2.json`
(`tsubame-update.json` before TSU-121), is attested the same way.
Once signing is on, Windows shows the publisher when the installer is
opened, and `Get-AuthenticodeSignature tsubame-<version>-x64.msi` checks it.

**macOS.** `shasum -a 256 -c SHA256SUMS-macos`. The unsigned files
(`*-unsigned.tar.gz`, `*-unsigned.pkg`, `tsubame-uninstall-unsigned.pkg`)
and the signed packages are attested like the installer above, with the
same command (the signed ones by `macos-attest-signed`; not those of the
[fallback](#the-fallback-signing-on-the-owners-mac), made on the owner's
Mac). The signed packages also carry the team's Developer ID and Apple's
notarization, which any Mac checks:

```
pkgutil --check-signature tsubame-<version>-macos-arm64.pkg
spctl --assess --type install --verbose=2 tsubame-<version>-macos-arm64.pkg
xcrun stapler validate tsubame-<version>-macos-arm64.pkg
```

The first names the Developer ID Installer certificate and the team, the
second must say `accepted` and `source=Notarized Developer ID`. And that
the signed package is the attested unsigned one but for the signatures,
in a clone at the tag:

```
pkgutil --expand-full tsubame-<version>-macos-arm64.pkg signed
python3 -I packaging/macos/compare-pkg.py tsubame-<version>-macos-arm64-unsigned.pkg \
  tsubame-<version>-macos-arm64.pkg "signed/tsubame.pkg/Payload/Library/Input Methods/tsubame.app"
```

## macOS

The macOS files of a release are built, signed, notarized, stapled and
tried by the release workflow. `macos-sign` signs them after its own
approval, like `windows-sign`
([The jobs](#the-jobs), [release-ci.md](release-ci.md#macos)). The Apple
credentials are in the `release` environment only: the Developer ID
identities as a `.p12` with both or one `.p12` for each, and an App Store
Connect API key for the notary
service ([The owner's one-time steps](#the-owners-one-time-steps-in-order),
step 8). When CI cannot finish the Mac part, the owner can still sign on
their own Mac with [`scripts/sign-macos.sh`](../scripts/sign-macos.sh), from
a run's unsigned files ([below](#the-fallback-signing-on-the-owners-mac)).

**The bundle is built for the owner's team.** The two ends of the Mach
service check each other's code signature, and a release requires the
team's ([macos-frontend.md](macos-frontend.md#signing)). The Team ID is
compiled into the programs, so the release job needs it when it builds
them: it comes from the repository variable `APPLE_TEAM_ID` and is never
written in the repository. It is not a credential, and it is not secret
once a release is out: every program signed with the Developer ID shows it
(`codesign -dv`). It becomes public a little earlier, in the release job's
log and in the unsigned files of its workflow artifact, which anyone can
download. Without the variable a release has no macOS files, the run's
summary says so (the version's notes should too), and the Windows release
goes on (the owner's decision, 2026-12-17: a Windows release is not held
up by the Apple account). A value that is not a Team ID stops the macOS
part.

**What CI tests of it.** `macos.yml` runs whole on the same commit, and
tests a development build of the same code, signed ad hoc, the installer
packages included. The release bundle differs from it by the Team ID
compiled in: its programs accept only each other's signatures by the
team, so unsigned, signed ad hoc or signed by a stand-in, they do not
work together. So:

- before signing: that it was built for the team (`tsubame-host signing`
  in `macos-package`, and `check-release.sh`, which must find nothing
  wrong but the missing signatures), and the import check;
- every night, with a stand-in Team ID (`0000000000`): that
  `build-release.sh` makes all three files from such a build, with the
  licences in the bundle; that `sign-bundle.sh` refuses to sign it ad hoc;
  and that the release's signing
  ([`release-sign-macos.sh`](../scripts/release-sign-macos.sh)) goes
  through with self-signed stand-ins for the team's identities, everything
  but notarizing, stapling and Gatekeeper, which take Apple's certificates
  only. The keychain is made from the stand-ins in both layouts (one
  `.p12` with both, and one for each, with Apple's intermediate
  certificate in each `.p12` and without, which must all give the same
  two identities; with it, the keychain script must find the
  intermediate in the job keychain and not import it again), and the
  signing uses one for each without it. A rehearsal does the same in
  `macos-sign-standin`, with one `.p12` for each;
- in a trial or a release, after the real signing: `macos-try` on macOS 15
  and 26, as a user gets it (the package with a download's quarantine
  mark accepted by Gatekeeper, installed with `installer`, the typing test
  through the signed bundle, removed with the uninstaller). This is where
  a release bundle first runs.

**Once, before the first macOS release** (the owner, in GitHub's web
interface): the repository → **Settings** → **Secrets and variables** →
**Actions** → **Variables** → **New repository variable**: name
`APPLE_TEAM_ID`, value the Team ID of the Apple Developer account that
signs (developer.apple.com → Account → Membership details → *Team ID*:
ten upper-case letters and digits). A variable, not a secret: it grants
nothing. Then the Apple secrets of step 8 of
[The owner's one-time steps](#the-owners-one-time-steps-in-order).

| File | Made by | For |
|---|---|---|
| `tsubame-<version>-macos-arm64.pkg` | `macos-sign` | **what people install**: signed, notarized, stapled |
| `tsubame-uninstall.pkg` | `macos-sign` | what people remove tsubame with: signed, notarized, stapled |
| `tsubame-<version>-macos-arm64-unsigned.tar.gz` | `macos-package` | the bundle `macos-sign` signs |
| `tsubame-<version>-macos-arm64-unsigned.pkg` | `macos-package` | what the signed package is compared with |
| `tsubame-uninstall-unsigned.pkg` | `macos-package` | the uninstaller `macos-sign` signs |
| `tsubame-<version>-macos-arm64.cdx.json` | `macos-package` | the SBOM, bound to the unsigned installer package |
| `SHA256SUMS-macos` | `macos-attach` | the SHA-256 of all six, beside Windows' `SHA256SUMS` |

The unsigned files stay in the release beside the signed ones: they are
what the build attestations are of, and what a signed package can be
compared with (`compare-pkg.py`, below). The workflow artifacts that hold
them are kept 14 days only. Their names say `unsigned`; macOS does not run
them as they are (the programs refuse each other until signed, and a
browser's download of an unsigned package is stopped by Gatekeeper).

**When the Mac part comes later.** `macos-attach` adds the files to the
release that `windows-publish` made, published or a draft. While the Mac
part is still to come, the notes end with a line that says so
(Mac 版のファイルは、準備ができしだい、このページに追加します。), and
`macos-attach` removes it. When the macOS jobs fail, or GitHub gives up
waiting for a runner, Home starts the macOS part alone on the tag
([Each release](#each-release), step 6); it asks for a tap of its own.

### The fallback: signing on the owner's Mac

For a Mac part that CI cannot finish (Apple refuses the API key, the
runners are unavailable for days): `sign-macos.sh` does what `macos-sign`,
`macos-attest-signed` and `macos-attach` do, but on the owner's Mac with
the owner's own identities and notarytool profile, and without the
attestation of the signed packages (they carry the Developer ID and
Apple's notarization, which any Mac checks).

**Once, before using it:**

- An Apple Developer Program membership, the team whose ID is in
  `APPLE_TEAM_ID` (above).
- Two certificates of that team in the login keychain, with their private
  keys: **Developer ID Application** (for the programs) and **Developer
  ID Installer** (for the packages). In Xcode: Settings → Accounts → the
  Apple ID → the team → Manage Certificates → + → each of the two. Only
  the team's Account Holder can create Developer ID certificates. `security
  find-identity -v` must list both, as `"Developer ID Application: <name>
  (<Team ID>)"` and `"Developer ID Installer: <name> (<Team ID>)"`.
- A notarytool profile in the keychain, so that the script names a profile
  and never sees a password. With an app-specific password
  (account.apple.com → Sign-In and Security → App-Specific Passwords):

  ```
  xcrun notarytool store-credentials tsubame-notary --apple-id <Apple ID> --team-id <Team ID>
  ```

  It asks for the password, checks it with Apple and stores it. An App
  Store Connect API key works too (`--key`, `--key-id`, `--issuer`).
- Xcode (for `codesign`, `productsign`, `notarytool` and `stapler`), and as
  for the manifest: `git`, `gh` signed in with `--source-digest` in `gh
  attestation verify`, `python3`, a clone with the tags.

**Each time**, with the id of a run of release.yml for the version whose
`macos-package` finished (its artifact `macos-built` is kept 14 days; a
run of the macOS part alone on the tag makes it again), in the clone,
with the tag checked out (`git checkout v0.5.0`):

```
export TSUBAME_TEAM_ID=<Team ID>
export TSUBAME_APP_IDENTITY="Developer ID Application: <name> (<Team ID>)"
export TSUBAME_INSTALLER_IDENTITY="Developer ID Installer: <name> (<Team ID>)"
export TSUBAME_NOTARY_PROFILE=tsubame-notary
scripts/sign-macos.sh v0.5.0 <run id>
```

The names are read from the environment and never written anywhere in the
clone. Either identity may be given by its SHA-1 hash instead (the first
column of `security find-identity -v`). Steps 3 to 5 are
[`scripts/release-sign-macos.sh`](../scripts/release-sign-macos.sh), the
script `macos-sign` runs in CI, and step 6 is `macos-attach`'s
[`release-attach-macos.sh`](../scripts/release-attach-macos.sh). No
program of the bundle runs on this Mac. The script stops at the first
problem, and uploads nothing before every check has passed:

1. **This Mac and this clone**: the tag's commit checked out, no changes
   to tracked files, the tools; both identities in the keychain, valid, of
   the right kind and of the team; the notarytool profile works.
2. **The release and the run**: the release of the tag exists (published
   or a draft), GitHub's tag is on the same commit, and it has no macOS
   file yet. The run is one of release.yml on that commit. Its unsigned
   files are each in its `SHA256SUMS` with their SHA-256, and GitHub's
   provenance says that this repository's release workflow made them, as
   that workflow is at the commit, from the commit, in a run on the tag or
   on `main`, on GitHub's own runners (the same check as for the
   manifest).
3. **The bundle**: version of the tag, built for the team (each
   program's file holds its requirement's words and the Team ID), signed
   with the Developer ID Application identity by `sign-programs.sh`
   (every program with its own entitlements from the commit, the hardened
   runtime, a secure timestamp; the host's code hash into `Info.plist`),
   then `check-release.sh`.
4. **The installer package** made again around the signed bundle by
   `build-pkg.sh`, and compared with the workflow's unsigned one by
   [`compare-pkg.py`](../packaging/macos/compare-pkg.py): the same scripts,
   pages, agent and Distribution (but for the installed size); the
   package holds exactly the signed bundle; and that bundle's files are
   the workflow's, except what signing writes (the programs, the seals,
   the host's code hash). CI tries this comparison on a build signed ad
   hoc, and with a changed page, which it must refuse.
5. **Both packages** signed with the Developer ID Installer identity
   (`productsign`, with a timestamp; the uninstaller is the workflow's own
   package, which holds no code), and `pkgutil --check-signature` must
   name the team. Each is sent to Apple's notary service (`notarytool
   submit --wait`); Apple's log of it is fetched either way, and anything
   but *Accepted* stops the script with the log. Then `stapler staple` and
   `stapler validate`, and Gatekeeper's verdict (`spctl --assess`) must be
   *accepted* as *Notarized Developer ID*, for both packages and for the
   bundle.
6. **Added to the release**: the signed packages, the unsigned files, the
   SBOM and `SHA256SUMS-macos`; the line of the notes that said the Mac
   files would follow is removed.

It keeps its folder (it says where) with the unsigned and the signed
files; delete it when done.

**Then try it on this Mac, as a user would** (`macos-try` did not):

1. In the browser, open the release and download
   `tsubame-<version>-macos-arm64.pkg`: the browser marks it as
   downloaded, as it will for everyone. Open it. Installer must open it
   without a warning about the developer; its pages are in Japanese. It
   asks for the administrator's password.
2. Log out and in, add tsubame in System Settings (the package's last
   page has the steps), and choose ひらがな (tsubame).
3. Type in TextEdit, Safari and Terminal, and go through
   [macos-testing.md](macos-testing.md#a-release-signed-with-the-developer-id).
4. Optionally, the same with `tsubame-uninstall.pkg`, then install again.

## Signing

Switched off: `SIGNING: "off"` at the top of the workflow. There is no
certificate and no credential anywhere. The route is SignPath Foundation
(the owner's decision of 2026-12-17). The workflow has its steps,
skipped while off: the MSI alone uploaded for SignPath, the signing
request in `windows-sign` (it waits for SignPath's approval), the signed
MSI in place of the unsigned one in the manifest and `SHA256SUMS`, its
signatures and those of every program and DLL in it checked on Windows
(`scripts/release-verify-authenticode.ps1`), and its provenance. SignPath's
artifact configuration is `packaging/windows/signpath.xml`. Every program
and DLL has the version information SignPath requires
([windows-frontend.md](windows-frontend.md#version-information)).
Switching on is one reviewed pull request: `SIGNING: "signpath"`,
`REQUIRE_AUTHENTICODE = true` in the updater, `actions: read` for
`windows-sign` and a longer timeout for it. The design, SignPath's
conditions (its own approval of every release), the whole list of what
switching on changes and the open point (the custom actions DLL inside the
MSI) are in
[release-ci.md](release-ci.md#authenticode-through-signpath-prepared-off).
The owner's steps are step 10 of
[the one-time steps](#the-owners-one-time-steps-in-order). Azure
Artifact Signing, the earlier route, is kept below as the fallback; its
steps are no longer in the workflow.

What is signed: every `.exe` and `.dll` of the package and the custom
actions DLL, before the installer is built (so that what Windows Installer
installs and runs is signed), then the installer. SHA-256 digests, RFC 3161
timestamps (a signature stays valid after the certificate expires).

Why it matters: Smart App Control in enforcement mode runs only code that
is signed with a certificate from Microsoft's Trusted Root Program (or
that Microsoft's service already knows); SmartScreen warns about unsigned
downloads; the Store requires signed MSI files
([parity.md](parity.md#platform-rules-for-third-party-input-methods)).

### Before switching on: the updater's Authenticode check

What switching signing on also switches on is the updater's Authenticode
check of every installer it downloads
([updater.md](updater.md#the-authenticode-check)), against the
publisher's name built into the updater (`PUBLISHER_NAME`), or, for the
updaters of unsigned versions, the `publisher` the signed manifest names.
Two points from the review of the updater (TSU-65) to settle in the
signing work (TSU-64) before that:

- **Does WinVerifyTrust count an RFC 3161 timestamp?** The check requires
  a timestamp and reads it as a counter signer (`csCounterSigners` in
  `crates/tsubame-update/src/win/trust.rs`). The workflow signs with RFC
  3161 timestamps (`timestamp-rfc3161`), which Windows 8 and later are
  expected to report there, but nothing has tested it: if they are not,
  every signed release is refused. Test `trust::signer` on a file with an
  RFC 3161 timestamp first (any signtool-signed tool on the runner has
  one; catalog-signed System32 files do not), or check the timestamp
  through `WTHelperGetProvSignerFromChain` or the unauthenticated
  attribute itself.
- **The publisher is compared by its name alone.** The check compares the
  certificate's simple display name (its CN) and does not check
  revocation, so a certificate with the same name from any authority the
  machine trusts passes. For signed releases' updaters, which have the
  name built in, this check is the defence against a stolen manifest key
  (the updaters of unsigned versions take the name from the manifest, so
  for them it is not), so decide whether to pin more: the issuing CA's name
  (Microsoft's "Microsoft ID Verified CS ..." family for Artifact
  Signing), the full subject (O, L, S and C besides CN), or an EKU or
  policy OID of the service. A thumbprint cannot be pinned: Artifact
  Signing's certificates live for days. Revocation stays unchecked by
  design (the updater contacts only GitHub).

### The fallback: Azure Artifact Signing (not wired in)

Microsoft's signing service (formerly Trusted Signing). This was the
route the owner chose on 2026-12-12, before SignPath (2026-12-17): the
organisation's name may appear in the certificate, with a *public trust* certificate
profile validated for the organisation (Microsoft accepts organisations in
Japan; individuals only in the United States or Canada). The validated
name is the publisher Windows shows, and the installer's publisher in
Settings > Apps must be the same: it reaches the build from the
repository variable `PUBLISHER_NAME` (the name is not written in the
repository, but the steps that use it print it at the top of their logs,
which are public: once the variable is set, the name is public, as it
will be in every signed file), and with signing on the workflow refuses
to finish if a signature is not by that name, or if the updater it
releases was not built with it.

**What the owner does, in order.** Names of the Azure portal as in
Microsoft's [quickstart](https://learn.microsoft.com/en-us/azure/artifact-signing/quickstart)
(read 2026-12-12). Nothing here is a secret; no password or key goes to
GitHub.

*In Azure (the organisation's Microsoft Entra tenant):*

1. A Microsoft Entra tenant and an Azure subscription in it. A Partner
   Center account that signs in with a personal Microsoft account has no
   tenant: **Partner Center** > gear icon > **Account settings** >
   **Tenants** > **Create Microsoft Entra ID** makes one, with a work
   account (`name@<directory>.onmicrosoft.com`) as its global
   administrator ([Microsoft's page](https://learn.microsoft.com/en-us/windows/apps/publish/partner-center/create-new-azure-ad-tenant)).
   Every step below is done signed in with that work account. In the
   **Azure portal**, **Subscriptions** > **Add**: a pay-as-you-go
   subscription in the organisation's name.
2. **Subscriptions** > the subscription > **Resource providers** >
   `Microsoft.CodeSigning` > **Register**.
3. **Artifact Signing Accounts** > **Create**: the subscription, a new
   resource group, an account name (3 to 24 letters and digits, globally
   unique), region **Japan East** (endpoint
   `https://jpe.codesigning.azure.net`), pricing **Basic**.
4. On the new account, **Access control (IAM)** > **Add role
   assignment**: *Artifact Signing Identity Verifier* for the person who
   fills in the validation.
5. On the account, **Identity validations** > **Organization** > **New
   identity** > **Public**. The organisation's legal name, its website, a
   primary email (a person's own mailbox on the organisation's domain; the
   links sent there expire in seven days), a secondary email on the same
   domain, a business identifier (in Japan, the corporate number), the
   **Seller ID** from Partner Center, the registered address, and the first
   and last name of the person who represents the organisation, exactly as
   on their identity document. Check **Certificate subject preview**, then
   **Create**.
6. When the status turns to **Action Required**, that person completes
   their own identity verification through the link (sent by email too;
   Microsoft Authenticator holds the verified ID). If Microsoft asks for
   documents (business registration, domain registration), upload them in
   the portal. Microsoft takes 1 to 30 business days; the status becomes
   **Completed**.
7. On the account, **Certificate profiles** > **Create** > **Public
   Trust**: a profile name (5 to 100 letters and digits), **Verified CN and
   O** = the validation above; street address and postal code left out.
   The subject preview shows the name Windows will show: that exact text
   is the publisher name for step 13.

*The identity the workflow signs in as (OIDC, no secret):*

8. **Microsoft Entra ID** > **App registrations** > **New registration**:
   a name such as "tsubame release signing", this tenant only, no
   redirect address. Note its *Application (client) ID* and the *Directory
   (tenant) ID*.
9. In that registration, **Certificates & secrets** > **Federated
   credentials** > **Add credential** > *GitHub Actions deploying Azure
   resources*: organisation `tattsun`, repository `tsubame`, entity type
   **Environment**, environment name `release`. Create no client secret.
10. On the certificate profile of step 7, **Access control (IAM)** > **Add
    role assignment**: *Artifact Signing Certificate Profile Signer* for
    that app registration.

*In GitHub (the repository's Settings):*

11. **Environments** > **New environment** `release`: **Required
    reviewers** (the owner), and **Deployment branches and tags** limited
    to tags `v*`. Only a run a reviewer approves gets the OIDC token that
    step 9 trusts.
12. **Secrets and variables** > **Actions** > **Variables** (variables,
    not secrets; none of them grants anything without step 9):
    `AZURE_CLIENT_ID` (step 8), `AZURE_TENANT_ID` (step 8),
    `AZURE_SUBSCRIPTION_ID`, `ARTIFACT_SIGNING_ENDPOINT`
    (`https://jpe.codesigning.azure.net`), `ARTIFACT_SIGNING_ACCOUNT` (step
    3), `ARTIFACT_SIGNING_PROFILE` (step 7).
13. Also a variable `PUBLISHER_NAME`: the name from step 7's subject
    preview, character for character.

*Then, in a pull request (reviewed like any other):*

14. In `release.yml`: `SIGNING: "azure"` (and that value taught to the
    owner's signing scripts and to `ci.yml`'s check of them), and the Azure
    steps in a job of the `release` environment. Since TSU-121 such a job
    may not build (`scripts/check-workflows.py`), so the programs are signed
    before `windows-package` builds the MSI around them, in a job that
    only downloads, signs and uploads; then the MSI in `windows-sign`.
    Each of those jobs asks for its own approval. In the same pull request, the
    updater ([updater.md](updater.md#authenticity)): `REQUIRE_AUTHENTICODE`
    in `crates/tsubame-update/src/lib.rs` set to `true`. The release
    workflow fails if `SIGNING` and `REQUIRE_AUTHENTICODE` disagree. With
    signing on, the release workflow builds the updater with
    `PUBLISHER_NAME` (`windows.yml`'s `publisher` input) and fails if the
    updater it releases does not contain it: signed releases' updaters
    check every installer against the name built in, which a manifest
    signed by the main key cannot change (one signed by the spare key
    can: a certificate under a new name). The manifest of a signed
    release says `"authenticode": true` and names `PUBLISHER_NAME` as its
    `publisher` (both covered by the owner's signature), so updaters of
    unsigned versions, which were built without a publisher's name,
    check the first signed installer's signature against that name;
    before downloading, an updater refuses a manifest that asks for
    Authenticode with no name to check.
    Settle the two points in
    [Before switching on](#before-switching-on-the-updaters-authenticode-check)
    first.
15. A trial on `main` is the first signed build: its log lists each file
    as signed by the publisher, or fails.

Supply chain: the signing action downloads its tools when it runs (a
PowerShell Gallery module, NuGet packages of Microsoft's signing client and
SDK build tools), not pinned by hash; with `cache-dependencies: false` they
are fetched fresh, from Microsoft. They run only in the release job, with
signing on. A stricter alternative is to call `signtool` with Microsoft's
signing client DLL from NuGet packages downloaded and checked against
pinned hashes by the workflow itself.

### With another certificate authority

Since 2023-06-01 the CA/Browser Forum requires code-signing keys to be
generated and kept in hardware (FIPS 140-2 level 2 or Common Criteria EAL
4+). So a certificate from another CA means one of:

- **The CA's own cloud signing service** (several offer one). The workflow
  calls its tool instead of the Azure steps, with a credential stored as a
  secret, or OIDC where the CA supports it.
- **A key in a cloud HSM or KMS** the owner runs (Azure Key Vault Premium or
  Managed HSM, Google Cloud KMS, AWS KMS), with the certificate issued for
  that key, and a signing tool that talks to it (`jsign`, or
  `AzureSignTool` for Key Vault), pinned like everything else.
- **A USB token** on a machine of the owner's: signing by hand, or a
  self-hosted runner, which this public repository should not have.
- **SignPath Foundation**, which signs open-source projects free of charge
  with a certificate of its own after reviewing the project; the publisher
  shown is then the foundation, not tsubame's owner.

In each case the signing steps are replaced; the rest of the workflow
stays.

## Decisions for the owner

Decided by the owner on 2026-12-12 (1 to 6) and 2026-12-17 (7 to 11).

1. **Who signs, under which name.** Azure Artifact Signing under the
   organisation's name. Replaced on 2026-12-17 by SignPath Foundation
   (11); Azure stays the fallback, above.
2. **A release build without caches.** Yes. Built (security review of
   2026-12-12): `windows.yml`'s `without-caches` input, set by this
   workflow only.
3. **Attestations on every tag.** Yes, as designed.
4. **The `release` environment with required reviewers.** Yes. Since
   TSU-121 it holds every release credential, and its approval is the
   owner's one tap ([The approval](#the-approval)).
5. **A ruleset for `v*` tags** (second security review, N3). Yes: only the
   repository's administrators create, move or delete them. Set by the
   owner on 2026-12-12:
   [Protecting the release tags](#protecting-the-release-tags).
6. **The publisher's name in the release steps' logs** (second security
   review, N5). Accepted: it stays a variable, printed once it is set; it
   is public in every signed file.
7. **Releases finish in CI with one approval** (TSU-121's design,
   [release-ci.md](release-ci.md)): the update manifest signed by a CI key
   that the owner's statement names; Windows and macOS released
   independently.
8. **A late macOS part asks for a second tap** (the design's option A).
9. **The owner signs in to GitHub with a security key or a passkey.**
10. **Release notes come from `packaging/release-notes/<version>.md`**, in
    the version's pull request.
11. **SignPath Foundation for Authenticode**, with its own approval of
    every release and version information in every signed program; the
    Azure steps leave the workflow and stay documented as the fallback.
