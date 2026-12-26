# Releases

How to make, finish and check a release. What the workflow does, why, and
what must be set up in the repository first:
[release-ci.md](release-ci.md).

[`release.yml`](../.github/workflows/release.yml) builds, tests, signs and
publishes a release after a maintainer approves it on GitHub, once for
Windows and macOS. The Windows part is then published as soon as it is done,
whatever becomes of the macOS part, which adds its files to the same release.

Before a repository's first release, finish the settings in
[release-ci.md](release-ci.md#repository-settings) and make the
[data release](#data-releases) that `scripts/fetch-data.sh` names, without
which no dictionary can be built. Until a release is published, every release
file counts as changed.

## Each release

1. **The version's pull request** changes the version in `Cargo.toml`, and
   with it both lock files (`cargo update --workspace`, and the same with
   `--manifest-path fuzz/Cargo.toml`), and adds the release notes,
   `packaging/release-notes/<version>.md` (in Japanese, for users). Nothing
   is published without the notes.
2. **Look at `main`'s runs of the merge commit.** `Checks`, `CI` and
   `Windows frontend` must have passed. A release tests the packages; it
   does not run the workspace's tests on Linux and Windows again, and it
   does not stop when they failed.

   ```
   gh run list --commit <the merge commit> --json workflowName,event,status,conclusion
   ```
3. **Start the run** on `main`, with that commit:

   ```
   gh workflow run release.yml --ref main -f version=1.2.3 -f commit=<the merge commit> -f publish=true
   ```

   Add `-f release-files-changed=true` when a
   [release file](release-ci.md#release-files) changed since the release
   published last. The first job stops the run, with the list, when the
   input says otherwise than what changed. **Before the first release every
   release file counts as changed, so every run needs it until then.**
4. **Approve it** ([The approval](#the-approval)), once, when both parts are
   ready: about 35 minutes after the start.
5. **Try the update** on a Windows computer that has an earlier version,
   with automatic updates switched on: `今すぐ確認する` on the settings'
   page `更新`. The updater's task then runs at once, as it does every day,
   installs the new version, and the page says so.
   `tsubame-update.exe check` in a terminal is no substitute: it does not
   know which manifest the task saw last, and it installs nothing. On a Mac,
   let the updater find the new version, or install the package from the
   release's page.
6. **Update the site** from the published release
   ([site.md](site.md#on-each-release)), in a pull request.
7. **If the macOS part did not make it**, run it again
   ([below](#running-the-macos-part-again)).

Good to know:

- A mistake is not taken back by deleting the release: an updater never
  installs an older version. Publish a fixed version with a higher number.
- Never publish a version as a **pre-release**: the updaters ask GitHub for
  the latest release, and a pre-release never is. A
  [data release](#data-releases) must be one, for the same reason.
- `MINIMUM_VERSION` at the top of the workflow is the oldest version that may
  update to a release; an older updater that reads its manifest says to
  install by hand. Raise it when a release cannot update from older ones.

## Starting a run

The workflow is started by hand only. A tag starts nothing: the approved
job makes the tag.

| Input | Default | Meaning |
|---|---|---|
| `version` | (required) | The version, as in `Cargo.toml` |
| `commit` | (required) | The commit meant. It must be the run's own, so a run started after something else merged stops at once |
| `part` | `both` | `windows`, `macos` or `both` |
| `publish` | `false` | `false`: a trial or a rehearsal, which publishes nothing |
| `owner-signs` | `false` | Leave the manifest to be signed by hand ([Owner-signed releases](#owner-signed-releases)) |
| `release-files-changed` | `false` | `true` exactly when a release file changed since the release published last, or none is published yet |

What a run may do depends on where it is started
([release-ci.md](release-ci.md#modes) has every case):

```
# A trial: everything, signed with the real credentials after the approval; nothing published.
gh workflow run release.yml --ref main -f version=1.2.3 -f commit=<commit>

# A rehearsal on a branch: stand-in keys, no approval, nothing published.
gh workflow run release.yml --ref <branch> -f version=1.2.3 -f commit=<its last commit>

# The macOS part alone, for a version whose Windows part is out.
gh workflow run release.yml --ref v1.2.3 -f version=1.2.3 -f commit=<the tag's commit> -f part=macos -f publish=true
```

`part=windows` with `publish=true` on the tag finishes a version whose
publishing failed after its tag was made. A pull request that changes the
workflow or its scripts is tried with a rehearsal: pull requests never run
`release.yml` themselves. The files made for the release are kept as
workflow artifacts for 14 days (what a rehearsal signed, 3 days).

## The approval

When both parts are ready to be signed, GitHub asks for the approval of the
`release` environment. On the run's page: **Review deployments** → `release` →
**Approve and deploy**. Look first:

- **The run's name** has the version, the part and whether it publishes;
  the page shows its commit. They must be the ones meant.
- **The run's summary** says the mode, the tag, and whether the CI key
  signs the manifest, and if not, why.
- **RELEASE FILES CHANGED** in the name means that files that decide what
  the approved jobs do with the credentials, or what the updaters trust,
  are not those of the last release. The summary lists them, with a link to
  their changes when there is an earlier release, to read before approving.

One approval is for all the signing jobs: `windows-sign`, `macos-sign` and
`macos-manifest` are asked for together. Until then the job `ask-together`
runs, which waits for the later part, usually macOS
([release-ci.md](release-ci.md#one-approval)). If the macOS part fails or
gets no runner, the approval is asked for once that is certain, for Windows
alone.

It is asked for more than once only when

- one part is more than an hour later than the other, or GitHub did not say
  how far the run is. The run's page then has the warning *More than one
  approval*, and each part asks when it is ready;
- jobs are run again: what is signed again asks again.

If `ask-together` itself failed, nobody was asked: run the failed jobs again.

## macOS

The macOS files are built, signed with the team's Developer ID, notarized
by Apple, and tried on macOS 15 and 26, all in the workflow
([release-ci.md](release-ci.md#macos)):

| File | For |
|---|---|
| `tsubame-<version>-macos-arm64.pkg` | **what people install**: signed, notarized, stapled |
| `tsubame-uninstall.pkg` | what people remove tsubame with: signed, notarized, stapled |
| `tsubame-update-macos.json`, `.sig` | the manifest the macOS updater reads ([updater.md](updater.md#the-macos-manifest)); not in a release signed by hand |
| `tsubame-<version>-macos-arm64-unsigned.tar.gz`, `…-unsigned.pkg`, `tsubame-uninstall-unsigned.pkg` | the files before signing, which the build's provenance is of, to compare the signed ones with. Not for use: the programs refuse each other until they are signed |
| `tsubame-<version>-macos-arm64.cdx.json` | the bill of materials |
| `SHA256SUMS-macos` | the SHA-256 of all of them |

While the macOS part is still to come, the release's notes end with a line
that says so; the job that adds the files removes it. Without the
repository variable `APPLE_TEAM_ID` a release has no macOS files, and the
run's summary says so; the version's notes should too.

### Running the macOS part again

A macOS job that gets no runner is cancelled by GitHub after about 15
minutes. Within the run's 14 days, once the run has ended:

| What happened | What to run again |
|---|---|
| A job of `macos-test` or `macos-package` got no runner | the failed jobs (`gh run rerun <run id> --failed`) |
| `macos-sign-runner` got no runner, so nobody was asked to approve | the failed jobs; the approval comes when there is a runner |
| `macos-sign` got no runner after the approval | the job `macos-sign-runner` alone (**Re-run job** in its menu, or `gh run rerun --job <its job id>`). The jobs that need it run again, and the approval is asked for once a runner was found. Re-running the failed jobs would not look for one first |
| `macos-manifest` failed after `macos-sign` succeeded | the failed jobs: it takes the package that is signed already. If the cause was in the repository, a new run |

The signing jobs ask for the approval each time they run. None of these runs
a Windows job again that succeeded, so what was published stays as it is.
Later than 14 days, start the macOS part alone on the tag
([Starting a run](#starting-a-run)).

### The fallback: signing on your own Mac

For a macOS part that CI cannot finish at all.
[`scripts/sign-macos.sh`](../scripts/sign-macos.sh) signs, notarizes and
staples a run's unsigned files with the same script as `macos-sign`, and
adds them to the release. The signed packages then have no GitHub
provenance (they carry the Developer ID and the notarization), and the
release has no macOS manifest, so the macOS updaters offer nothing from it.

It needs:

- Xcode, `git`, `python3`, and `gh` signed in, whose `gh attestation
  verify --help` lists `--source-digest`; a clone with the tags;
- in the keychain, the team's **Developer ID Application** and **Developer
  ID Installer** identities with their private keys (`security
  find-identity -v` lists both), and a notarytool profile, made once with
  `xcrun notarytool store-credentials <profile> --apple-id <Apple ID>
  --team-id <Team ID>`;
- the id of a run of `release.yml` for the version whose `macos-package`
  finished, at most 14 days old;
- best, macOS 15, on which the workflow made the package: the script makes
  it again and compares the two, and another macOS's tools may write it
  differently.

With the version's tag checked out:

```
export TSUBAME_TEAM_ID=<Team ID>
export TSUBAME_APP_IDENTITY="Developer ID Application: <name> (<Team ID>)"
export TSUBAME_INSTALLER_IDENTITY="Developer ID Installer: <name> (<Team ID>)"
export TSUBAME_NOTARY_PROFILE=<profile>
scripts/sign-macos.sh v1.2.3 <run id>
```

An identity may also be given by its SHA-1 hash. The top of the script
lists its checks; it stops at the first problem and uploads nothing before
all of them passed. Then try the package as a user would, since
`macos-try` did not: download it with a browser, install it, log out and
in, and type through it
([macos-testing.md](macos-testing.md#a-release-signed-with-the-developer-id)).

## Owner-signed releases

The CI key signs the update manifest of an ordinary release. A maintainer
signs it by hand, with the main key, when:

- the release changes the keys in `keys.rs`: the CI key may not;
- no statement names a CI key, or the statement revokes it;
- the run was started with `owner-signs=true`.

The workflow sees the first two by itself. The run is the same, approval
included, but it leaves the manifest unsigned and makes a **draft**. The
release gets no macOS manifest: the macOS updaters offer nothing from it.

It needs `git`; `gh`, signed in, whose `gh attestation verify --help` lists
`--source-digest`; OpenSSH 8.1 or later; an SSH agent that `ssh-keygen` can
reach and that can sign with the key; and your own clone, with the tags.

1. `git fetch --tags`, check the release's tag out, and run
   - on Windows: `powershell -NoProfile -ExecutionPolicy Bypass -File
     scripts\sign-update-manifest.ps1 -Tag v1.2.3`
   - on macOS or Linux: `scripts/sign-update-manifest.sh v1.2.3`

   The script trusts your clone's tag, not GitHub's. It checks the draft's
   manifest and installers against that commit, `SHA256SUMS`, the manifest
   of the release published last and GitHub's provenance; shows the
   manifest; signs it through the agent; verifies the signature and uploads
   it. At the first problem it stops and uploads nothing. The top of the
   `.ps1` lists every check.
2. Let the macOS part add its files, which it signs as in any release.
3. Read the draft, and publish it as an ordinary release, marked *latest*.
   The updaters offer nothing from a release whose manifest has no `.sig`,
   and a published release cannot be signed afterwards.

**Which key.** The script takes the public key from `keys.rs` at the
release published last (at the release's own commit when there is none),
because those are the keys that the installed updaters trust; `-KeyFrom
<ref>` (`--key-from <ref>`) names another commit. It signs with the main
key. With `-Spare` (`--spare`) it signs with the spare key: for a release
that names another spare key, or when the main key is lost or stolen
([updater.md](updater.md#replacing-keys)).

[`ci-owner-signing.sh`](../scripts/ci-owner-signing.sh) runs both scripts
in CI, with keys made there and a stand-in for `gh`. A good draft is
signed. Refused are a draft built on another branch, one whose manifest or
installer was changed afterwards, one no newer than the published release,
one signed already, and a trial's. GitHub itself takes no part in that
test.

## Replacing or revoking the CI key

What the CI key may do, and what the statement that names it is:
[updater.md](updater.md#the-ci-key).

1. Make the new key and put it into the `release` environment, then delete
   the private half. Only to stop the old one, delete the secret
   (`gh secret delete --env release UPDATE_CI_KEY`).

   ```
   ssh-keygen -t rsa -b 4096 -N "" -C "tsubame-update-ci" -f ci-key
   gh secret set --env release UPDATE_CI_KEY < ci-key
   ```
2. Sign a statement that names it, in a clone at `main`, with an SSH agent
   that can sign with the main key: `scripts/sign-ci-key.sh ci-key.pub`, or on
   Windows `scripts\sign-ci-key.ps1 -Key ci-key.pub`. `--revoke`
   (`-Revoke`) names no key; `--spare` (`-Spare`) signs with the spare.
3. Commit the two files it writes, `packaging/update/ci-key.json` and
   `.sig`, together with the new `CI_KEY_SERIAL_FLOOR` in `keys.rs`.
4. If somebody else may have the old key, also put the statement on the
   latest release at once, so that updaters refuse the old key from their
   next check on:

   ```
   cp packaging/update/ci-key.json tsubame-update-key.json
   cp packaging/update/ci-key.json.sig tsubame-update-key.json.sig
   gh release upload v1.2.3 tsubame-update-key.json tsubame-update-key.json.sig --clobber
   ```

   They then refuse all that the old key signed, that release's own
   manifest included, until the next release. The release's `SHA256SUMS`
   still has the old statement's hash.

A change of the keys in `keys.rs` needs a statement that one of the new
keys signed, in the same pull request: `windows-sign` stops at any other.
Where one of the two keys stays, sign it with that one (`--spare` when the
main key is replaced): the Macs that have an older version know it, and tell
their users at once to install the new version by hand
([updater.md](updater.md#the-macos-manifest)).

## Signing

The Windows files have no Authenticode signature: `SIGNING` is `"off"` at
the top of the workflow. So Windows warns before it runs a downloaded
installer, and Smart App Control, where it is on, blocks it. Updates do not
rest on it: the updater checks the manifest's signature.
The steps to sign through SignPath are in the workflow, skipped
([release-ci.md](release-ci.md#authenticode-through-signpath-prepared-off)).

Before it is switched on, three things must be settled:

- whether SignPath can sign the installer's custom actions DLL inside the
  MSI. If it cannot, that DLL is signed before the MSI is built, in a
  signing request of its own;
- that the updater's check
  ([updater.md](updater.md#the-authenticode-check)) accepts the timestamps of
  SignPath's signatures: it refuses a signature without one;
- whether the publisher's name is enough for that check. The certificate is
  SignPath Foundation's, whose name all projects it signs for share.

Switching it on is one pull request, tried with a trial on `main`, which
makes the first signed installer:

- `SIGNING: "signpath"` in `release.yml` and `REQUIRE_AUTHENTICODE = true`
  in `crates/tsubame-update/src/lib.rs` (the workflow fails when they
  disagree);
- a step that fails when the updater it built does not contain
  `PUBLISHER_NAME`, which the workflow does not check;
- for `windows-sign`, `actions: read` in its `permissions:` (SignPath's
  action reads the run with it; `check-workflows.py` changes with it) and a
  `timeout-minutes` longer than the wait for SignPath's approval;
- in SignPath, a project with the artifact configuration
  `packaging/windows/signpath.xml`, a release policy with an approver, and
  origin verification for this repository on GitHub's own runners;
- the secret and the variables of
  [the settings](release-ci.md#repository-settings).

## Checking a release

```
sha256sum --ignore-missing -c SHA256SUMS
gh attestation verify tsubame-<version>-x64.msi --repo tattsun/tsubame \
  --signer-workflow tattsun/tsubame/.github/workflows/release.yml \
  --source-ref refs/heads/main \
  --source-digest <commit> --signer-digest <commit> --deny-self-hosted-runners
```

The second shows that the release workflow, as it is at that commit, built
the file from that commit on GitHub's own runners. With `--repo` alone any
workflow of the repository would do. `<commit>` is the 40 digits that `git
rev-parse v<version>^{commit}` prints in a clone you trust. A part that was
finished on the tag has `--source-ref refs/tags/v<version>`. The manifest
`tsubame-update-2.json` and, for macOS, the unsigned files and the signed
packages are checked in the same way. The macOS manifest has a signature and
no provenance. `SHA256SUMS-macos` lists the macOS files.

Windows checks none of this by itself for someone who downloads the
installer by hand. macOS does check its package, and these show what it
sees:

```
pkgutil --check-signature tsubame-<version>-macos-arm64.pkg
spctl --assess --type install --verbose=2 tsubame-<version>-macos-arm64.pkg
xcrun stapler validate tsubame-<version>-macos-arm64.pkg
```

The first names the Developer ID Installer certificate and the team, the
second must say `accepted` and `source=Notarized Developer ID`. That the
signed package is the unsigned one but for the signatures, in a clone at
the tag:

```
pkgutil --expand-full tsubame-<version>-macos-arm64.pkg signed
python3 -I packaging/macos/compare-pkg.py tsubame-<version>-macos-arm64-unsigned.pkg \
  tsubame-<version>-macos-arm64.pkg "signed/tsubame.pkg/Payload/Library/Input Methods/tsubame.app"
```

## Data releases

Some data that `scripts/fetch-data.sh` downloads has no lasting address of
its own: Wikidata's answers change every day. The table made from them
([names.md](names.md)) is the file of a release that holds only data. Three
things keep it from being taken for a version of tsubame:

- **It is a pre-release, never the latest.** The updaters, the READMEs, the
  site and the release scripts ask for the latest release. A data release
  marked so would leave every updater without a manifest; the release
  workflow stops until it is a pre-release again.
- **Its tag starts with `data-`**, not with `v`: `data-names-<date>`. The
  rulesets for `v*` tags do not cover it, and no workflow starts on it.
- **Nothing in it is ever replaced**, because builds of old commits
  download it. New data is a new release with a new date, and an old one is
  not deleted.

It is made by hand, before the pull request that pins it in
`scripts/fetch-data.sh` is opened:

```
sha256sum wikidata-names-2026-12-23.tar.bz2   # as in scripts/fetch-data.sh
gh release create data-names-2026-12-23 wikidata-names-2026-12-23.tar.bz2 \
  --prerelease --latest=false --target main \
  --title "Data: names from Wikidata, 2026-12-23" \
  --notes "Not a version of tsubame. Data for building its dictionary (docs/names.md), from Wikidata, CC0 1.0."
gh release view --json tagName --jq .tagName   # still v<version>, or "release not found" before the first
scripts/fetch-data.sh "$(mktemp -d)"           # the script finds what it expects
```
