# Releases

[`release.yml`](../.github/workflows/release.yml) builds a release: the
Windows installer with the language model, the macOS bundle and its
installer and uninstaller packages, unsigned ([macOS](#macos)),
`SHA256SUMS`, software bills of materials, build provenance, and the
manifest the Windows updater reads. The owner signs that manifest by hand,
signs and notarizes the macOS packages on their own Mac, and publishes the
release ([Publishing a release](#publishing-a-release)). The first,
v0.1.0, was published on 2026-12-14, for Windows only.

## How it runs

Started only by a tag `v<version>` (which must match the version in
`Cargo.toml`) or by hand:

```
gh workflow run release.yml --ref main                     # files only
gh workflow run release.yml --ref <tag> -f attest=true     # with attestations
```

Either way the commit must be on `main` (`main` itself or an earlier
commit of it), so that only what a review merged is released:

0. **`on-main`** fetches `main` and stops the run, before anything is
   built, if `main` does not contain the commit: a tag on such a commit,
   or a run started by hand from a branch ahead of `main`, releases
   nothing.
   `scripts/check-workflows.py` fails CI if any other job of the release
   can start without it (every job needs it, itself or through the jobs it
   needs) or if its check is taken out. It cannot stop someone
   who may push to `main` or move a tag; who may create, move or delete a
   `v*` tag is a ruleset's to say
   ([Protecting the release tags](#protecting-the-release-tags)).
1. **`windows.yml`, whole**, on the same commit: build, the import check,
   the fresh-machine installation, typing through it, the installer's own
   tests, uninstalling. Its tests run in three jobs at once, each on the
   package its build job uploaded: the files this release signs. What is
   released is what passed, except the installer's custom actions DLL:
   the release job builds it again from
   the same commit and source (and checks its imports), and the installer
   built around it is not installed again before it is released.
   The job that calls it allows windows.yml's jobs at most `contents: read`
   and `actions: read`. A called workflow's own permissions can only lower
   that, so the jobs keep windows.yml's `contents: read`, except
   `read-dump`: it is started by hand, skipped in a release, and asks for
   `actions: read`. GitHub does not start a run in which a called job
   asks for more than its caller allows, even a job that would be
   skipped; that is why the first tag run of v0.3.0 did not start. Pull
   requests never run `release.yml`, so `scripts/check-workflows.py` fails
   CI on such a call.
   **`macos-team`** looks at the repository variable `APPLE_TEAM_ID`
   ([macOS](#macos)). Unset, the release has no macOS files: the macOS jobs
   below are skipped, the run's summary and its annotations say so, and
   the Windows release goes on. Set to anything but a Team ID, it stops
   the release.
   **`macos.yml`, whole**, on the same commit, beside `windows.yml`, when
   the variable is set: the macOS tests, the frontend's typing test on
   macOS 15 and 26, and the installer packages installed and removed
   ([macos-installer.md](macos-installer.md#what-ci-checks)).
   Its call allows `contents: read`, `id-token: write` and `attestations:
   write`, because its `attest` job, which records the nightly testers'
   package's provenance and is skipped in a release, asks for the last
   two; its other jobs keep `macos.yml`'s `contents: read`.
2. **The release job** takes the package that job built and tested:
   - builds the installer's custom actions;
   - fetches the model from the address in `models.lock` (an immutable
     revision), checked by size and SHA-256 by the package's own
     `fetch-model.ps1`, and again by `build-installer.ps1`;
   - *signing, switched off*: the programs and DLLs, before the installer
     is built;
   - builds `tsubame-<version>-x64.msi` with the model
     ([installer.md](installer.md));
   - *signing, switched off*: the installer, then every signature checked;
   - the SBOM, `tsubame-<version>-x64.cdx.json` (CycloneDX 1.5): the Rust
     dependencies of every crate whose code is in the installer, from
     [cargo-cyclonedx](https://github.com/CycloneDX/cyclonedx-rust-cargo)
     0.5.10 built from its crates.io source after checking that against a
     pinned SHA-256; and, from the files that pin them, llama.cpp, the
     model, Mozc's dictionary data, Japan Post's edition, and the tools
     that built it ([`scripts/release-sbom.py`](../scripts/release-sbom.py));
   - `tsubame-update.json`, the update manifest
     ([updater.md](updater.md#the-manifest)), unsigned: the version, and
     the installer's address, size and SHA-256
     ([`scripts/release-manifest.py`](../scripts/release-manifest.py)),
     read back by the release's own updater; also as
     `tsubame-update-2.json`, the same bytes, the name updaters read from
     the bridge release on ([updater.md](updater.md#the-ci-key)); and a
     check that the
     updater requires Authenticode signatures exactly when the workflow
     signs ([Signing](#signing));
   - `SHA256SUMS` of the installer, the SBOM and the manifest (both
     names);
   - on a tag, or by hand with `attest=true`: GitHub attestations, the
     build provenance of the installer and the SBOM bound to it;
   - the files as a workflow artifact, kept 14 days.
   **The macOS release job**, when the variable is set and after
   `macos.yml` passed, on a macOS 26 runner ([macOS](#macos)):
   - fetches llama.cpp, the model and the dictionary data, each checked
     against its SHA-256 by its script, and builds the dictionary;
   - builds the bundle for the owner's team (the repository variable
     `APPLE_TEAM_ID`), with its licences and `BUILD-INFO.txt`, runs the
     import check on it and the part of `check-release.sh` that needs no
     signature (every program built for the team), and makes, all unsigned
     ([`build-release.sh`](../packaging/macos/build-release.sh)):
     `tsubame-<version>-macos-arm64-unsigned.tar.gz` (the bundle),
     `tsubame-<version>-macos-arm64-unsigned.pkg` (the installer package)
     and `tsubame-uninstall-unsigned.pkg` (the uninstaller package);
   - the SBOM, `tsubame-<version>-macos-arm64.cdx.json`, as for Windows,
     of the crates `build-bundle.sh` builds into the bundle, with the
     runner's Xcode as the tool that built it;
   - `SHA256SUMS` of those files;
   - on a tag, or by hand with `attest=true`: the build provenance of the
     tar file and both packages, and the SBOM bound to the installer
     package;
   - the files as a workflow artifact, kept 14 days.
3. **A tag only**: a *draft* release with the files of both, and one
   `SHA256SUMS` for all of them. The owner signs the manifest, signs and
   notarizes the macOS packages, reads the draft and publishes it; nothing
   in the workflow publishes, and nothing in it can sign. Without
   `APPLE_TEAM_ID` the draft has Windows' files only, and its notes begin
   with **No macOS files in this release**. A macOS job that failed, or
   was skipped because `macos.yml` failed, stops the draft while the
   variable is set: a release does not lose its macOS files without
   saying so.

Why attestations are not made on every run by hand: they are signed through
Sigstore and recorded in its public transparency log, permanently, with
the repository, workflow and commit. That is the point for a release, and
noise for a trial run.

**Caches.** A release restores none. `macos.yml` restores the same kinds
on its own runs as `windows.yml`, and is called with `without-caches` too;
`scripts/check-workflows.py` holds both to the rule below and refuses a
call of any other workflow from `release.yml`. `windows.yml` restores four
on its own runs: the llama.cpp source archive (checked against its SHA-256 again
after restoring), the llama.cpp build (not checked again: compiled
objects), the dictionary data (checked file by file again, except the
extracted KNB corpus, trusted by a marker of its archive; it is measured
against, never built in), and the model (used by tests only). A tag's run
could read those from `main`, where any step of any workflow run on `main`
can write a cache entry (a pull request cannot: GitHub scopes caches to the
ref and the default branch). So nothing that runs on `main` may run code
from a pull request: the MSIX experiment, which runs another run's package
elevated, takes only runs of this repository's own code (the second
security review found it would take a fork's pull request whose branch was
named `main`). Decided
(2026-12-12): releases are built without caches. `release.yml` runs
`windows.yml` with `without-caches: true`, and each of its cache steps is
skipped then, so everything is fetched, checked and built in the run
itself; `scripts/check-workflows.py` fails CI if a step of `windows.yml`
that restores or saves a cache (`actions/cache` and its sub-actions, the
known caching actions, or a `cache:` input) does not have exactly that
condition, or if a job of `release.yml` itself has such a step.

**Third-party actions** in the workflow, each pinned by commit:
`actions/checkout`, `actions/download-artifact`, `actions/upload-artifact`,
`actions/attest`, and, only with signing on, `azure/login` and
`Azure/artifact-signing-action`.

## Protecting the release tags

A tag `v*` starts a release, and `gh attestation verify --source-ref`
(below) trusts what was built from it, so only the repository's
administrators may create, move or delete one: the owner's decision of
2026-12-12 on N3 of the
[second security review](security-review-2026-12-12-round2.md). This is a
*ruleset*, a setting of the repository, not of a workflow. The agent that
did the rest of that work could not create it: GitHub refused its token
("Resource not accessible by personal access token"), and it was not
worked around. **The owner set it on 2026-12-12**, before the first
release: the ruleset `Release tags`, active, as the check below
describes (checked by an AI agent with those commands on 2026-12-15). The
steps, to make it again, in GitHub's web interface, as someone who
administers the repository:

1. The repository → **Settings** → in the sidebar, under "Code and
   automation", **Rules** → **Rulesets**.
2. **New ruleset** → **New tag ruleset**.
3. "Ruleset name": `Release tags`.
4. "Enforcement status": it starts as **Disabled**; choose **Active**.
5. "Bypass list": **Add bypass** → search for *Repository admin*, select
   it under "Suggestions" → **Add Selected**. Next to it, "Always allow"
   stays as it is. Add nothing else: not the *Write* or *Maintain* role,
   no app.
6. "Target tags": **Add a target** → **Include by pattern** → `v*` →
   **Add Inclusion pattern**. No exclusions.
7. "Tag protections": tick **Restrict creations** and **Restrict
   updates**. **Restrict deletions** is ticked already (and **Block force
   pushes**, if it is): keep them.
8. **Create**.

To check it afterwards, from a clone with the GitHub CLI:

```
gh api 'repos/{owner}/{repo}/rulesets' --jq '.[] | [.id, .name, .target, .enforcement] | @tsv'
gh api 'repos/{owner}/{repo}/rulesets/<id>' --jq '.conditions, .rules, .bypass_actors'
```

The first must show a `tag` ruleset, `active`; the second, `refs/tags/v*`
included, the rules `creation`, `update` and `deletion` (and
`non_fast_forward` for the blocked force pushes), and one bypass actor of
type `RepositoryRole`. Do not push a `v*` tag to try it: a tag
on a commit of `main` starts a release.

What it changes: `release.yml` makes a draft release from a tag that
exists (`gh release create --verify-tag`) and creates no tag, so it is not
affected. A collaborator with write access, and any workflow's token, can
no longer create or move a `v*` tag; the administrators can, as before.

## Publishing a release

The release workflow makes a draft. The updater installs a release only
when its manifest carries the owner's signature
([updater.md](updater.md#authenticity)), so the owner signs the manifest
before publishing. On the owner's own machine, never in CI.

**Once, before the first release:**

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

**For each release:**

1. Make the tag on a commit of `main` and push it:
   `git tag v0.1.0 <commit>`, then `git push origin v0.1.0`. Wait until the
   release workflow has finished. It makes a draft release.
2. Check out the tag (`git checkout v0.1.0`) and run, in the clone:
   - Windows (PowerShell):
     `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\sign-update-manifest.ps1 -Tag v0.1.0`
   - macOS or Linux: `scripts/sign-update-manifest.sh v0.1.0`

   The script takes the commit from **your clone's** tag, not from
   GitHub, and stops unless that commit is checked out. It reads the keys
   and the release workflow from that commit. Then it downloads the
   draft's manifest, installers and `SHA256SUMS`, and checks:
   - the release is a draft, and the manifest is for this version;
   - the manifest names the commit's keys, its `MINIMUM_VERSION`, and
     `authenticode` on exactly when its `SIGNING` is not `off` (the
     scripts know `off` and `azure`, and stop at any other value); a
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
   - GitHub's provenance of each installer **and of the manifest**:
     made by this repository's release workflow, as that workflow is at
     the commit, from the commit, for the tag, on GitHub's own runners
     (`gh attestation verify` with `--source-digest` and `--signer-digest`
     set to the commit, and `--deny-self-hosted-runners`). So a draft
     whose files someone else built, from another commit or with another
     workflow, is refused, even if the tag was moved and moved back.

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
   `tsubame-update.json.sig` to the draft, and the same file as
   `tsubame-update-2.json.sig` when the draft has `tsubame-update-2.json`
   (it checks that the two manifests are the same bytes). At the first
   problem it stops, says why, and uploads nothing.
3. On a Mac: sign, notarize and staple the macOS packages, and try them
   ([macOS](#signing-and-notarizing-on-the-owners-mac)).
4. Open the draft on GitHub. It has `tsubame-<version>-x64.msi`,
   `tsubame-<version>-x64.cdx.json`, `tsubame-update.json`,
   `tsubame-update.json.sig`, `tsubame-update-2.json`,
   `tsubame-update-2.json.sig` (from the version whose updater reads it
   on), the macOS files
   ([the table above](#macos)) and `SHA256SUMS`. Write the release notes.
5. Publish it as an ordinary release, marked *latest*. **Not as a
   pre-release**: the updater asks GitHub for the latest release, and
   GitHub never counts a pre-release as the latest.
6. Check it from a Windows computer with an earlier version installed and updates
   on: *Check now* in the settings (*Updates*). The scheduled task then
   runs at once, as it does every day: it installs the new version, and
   the page says so. (`tsubame-update.exe check` in a terminal is no
   substitute: it does not know the sequence number the task remembered,
   so it cannot show a refusal of an older manifest, and it installs
   nothing.)
7. Update the official site: the version, date, file name and size under
   its first download button, and the file name in its first installation
   step, in `site/index.html`, from the published release
   ([site.md](site.md#on-each-release)), in a pull request like any other;
   `pages.yml` publishes it when it merges.

Good to know:

- The script never signs anything but the draft's `tsubame-update.json`
  (whose copy `tsubame-update-2.json` has the same bytes), and the private
  key never leaves the password manager: `ssh-keygen` gets
  the public key and the agent signs.
- A release with a mistake is not taken back by deleting it: updaters that
  installed it keep it, and they never install an older version. Publish
  a fixed version with a higher number.
- A release that changes keys is signed with a key the installed updaters
  trust now, which the script takes from the release published last
  ([updater.md](updater.md#replacing-keys-from-the-updaters-first-version)):
  the signing key when only the signing key changes and it is not lost
  or stolen; the spare (`-Spare`, `--spare`) when the spare changes too,
  or the signing key is lost or stolen.
- `MINIMUM_VERSION` at the top of the release workflow is the oldest
  version a release updates; older installations are told to install by
  hand. Raise it in a reviewed change when a release cannot update from
  older ones.
- Without the manifest's `.sig` the updater offers nothing ("not
  signed (yet)"); a release published unsigned can be signed afterwards
  only by making a new one, because the script signs drafts only.

## Checking a release

```
sha256sum -c SHA256SUMS
gh attestation verify tsubame-<version>-x64.msi --repo tattsun/tsubame \
  --signer-workflow tattsun/tsubame/.github/workflows/release.yml \
  --source-ref refs/tags/v<version> \
  --source-digest <commit> --signer-digest <commit> --deny-self-hosted-runners
```

The second shows which workflow run, on which commit, built the file. With
`--repo` alone it would accept any workflow of the repository, and a run
started by hand with `attest=true` (from `main`, or before the second
security review from any branch): `--signer-workflow` and `--source-ref`
hold it to the release workflow run for the version's tag. A tag can be
moved, so `--source-digest` and `--signer-digest` hold it to the commit
(the 40 hexadecimal digits `git rev-parse v<version>^{commit}` prints in a
clone you trust: the certificate GitHub's attestation carries has the
commit there exactly so, without a prefix), and `--deny-self-hosted-runners`
to GitHub's own runners. `tsubame-update.json` is attested the same way.
Once signing is on, Windows shows the publisher when the installer is
opened, and `Get-AuthenticodeSignature tsubame-<version>-x64.msi` checks it.

**macOS.** The unsigned files (`*-unsigned.tar.gz`, `*-unsigned.pkg`,
`tsubame-uninstall-unsigned.pkg`) are attested like the installer above,
with the same command. The signed packages were made on the owner's Mac,
so GitHub attests nothing of them; they carry the team's Developer ID and
Apple's notarization instead, which any Mac checks:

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

The macOS files of a release are built by the release workflow and signed
by the owner. CI holds no Apple credential, and is not to: no certificate,
no notarization password or key (the macOS beta's contract). The owner
signs, notarizes and staples on their own Mac with
[`scripts/sign-macos.sh`](../scripts/sign-macos.sh)
([below](#signing-and-notarizing-on-the-owners-mac)).

**The bundle is built for the owner's team.** The two ends of the Mach
service check each other's code signature, and a release requires the
team's ([macos-frontend.md](macos-frontend.md#signing)). The Team ID is
compiled into the programs, so the release job needs it when it builds
them: it comes from the repository variable `APPLE_TEAM_ID` and is never
written in the repository. It is not a credential, and it is not secret
once a release is out: every program signed with the Developer ID shows it
(`codesign -dv`). It becomes public a little earlier, in the release job's
log and in the unsigned files of its workflow artifact, which anyone can
download. Without the variable a release has no macOS files, says so
in the run's summary and in the draft's notes, and the Windows release
goes on (the owner's decision, 2026-12-17: a Windows release is not held
up by the Apple account). A value that is not a Team ID stops the
release.

**What CI tests of it, and what it cannot.** `macos.yml` runs whole on the
same commit, and tests a development build of the same code, signed ad
hoc, the installer packages included. The release bundle differs from it
by the Team ID compiled in: its programs accept only each other's
signatures by the team, so unsigned, or signed ad hoc, they do not work
together, and nothing on CI types through it. What CI checks of the
release bundle: that it was built for the team (`tsubame-host signing`,
and `check-release.sh`, which must find nothing wrong but the missing
signatures), the import check, and, every night with a stand-in Team ID
(`0000000000`), that `build-release.sh` makes all three files from such a
build, with the licences in the bundle, and that `sign-bundle.sh` refuses
to sign it ad hoc. The owner tries the signed package on their own Mac
before publishing.

**Once, before the first macOS release** (the owner, in GitHub's web
interface): the repository → **Settings** → **Secrets and variables** →
**Actions** → **Variables** → **New repository variable**: name
`APPLE_TEAM_ID`, value the Team ID of the Apple Developer account that
signs (developer.apple.com → Account → Membership details → *Team ID*:
ten upper-case letters and digits). A variable, not a secret: it grants
nothing.

| File | Made by | For |
|---|---|---|
| `tsubame-<version>-macos-arm64-unsigned.tar.gz` | the release workflow | the bundle the owner signs |
| `tsubame-<version>-macos-arm64-unsigned.pkg` | the release workflow | what the signed package is compared with |
| `tsubame-uninstall-unsigned.pkg` | the release workflow | the uninstaller the owner signs |
| `tsubame-<version>-macos-arm64.cdx.json` | the release workflow | the SBOM, bound to the unsigned installer package |
| `tsubame-<version>-macos-arm64.pkg` | `sign-macos.sh` | **what people install**: signed, notarized, stapled |
| `tsubame-uninstall.pkg` | `sign-macos.sh` | what people remove tsubame with: signed, notarized, stapled |

The unsigned files stay in the published release beside the signed ones:
they are what the attestations are of, and what a signed package can be
compared with (`compare-pkg.py`, below). The workflow artifact that holds
them is kept 14 days only. Their names say `unsigned`; macOS does not run
them as they are (the programs refuse each other until signed, and a
browser's download of an unsigned package is stopped by Gatekeeper).

### Signing and notarizing on the owner's Mac

**Once, before the first macOS release:**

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

**For each release**, after the tag's release run has made the draft, in
the clone, with the tag checked out (`git checkout v0.4.0`):

```
export TSUBAME_TEAM_ID=<Team ID>
export TSUBAME_APP_IDENTITY="Developer ID Application: <name> (<Team ID>)"
export TSUBAME_INSTALLER_IDENTITY="Developer ID Installer: <name> (<Team ID>)"
export TSUBAME_NOTARY_PROFILE=tsubame-notary
scripts/sign-macos.sh v0.4.0
```

The names are read from the environment and never written anywhere in the
clone. Either identity may be given by its SHA-1 hash instead (the first
column of `security find-identity -v`). The script stops at the first
problem, and uploads nothing before every check has passed:

1. **This Mac and this clone**: the tag's commit checked out, no changes
   to tracked files, the tools; both identities in the keychain, valid, of
   the right kind and of the team; the notarytool profile works.
2. **The draft**: a draft, with the three unsigned files and `SHA256SUMS`,
   and no signed packages yet (`--force` replaces them). Each unsigned
   file is in `SHA256SUMS` with its SHA-256, and GitHub's provenance says
   that this repository's release workflow made it, as that workflow is at
   the commit, from the commit, for the tag, on GitHub's own runners (the
   same check as for the manifest).
3. **The bundle**: version of the tag, built for the team (`tsubame-host
   signing`), signed with the Developer ID Application identity by
   `sign-bundle.sh` (every program with its own entitlements from the
   commit, the hardened runtime, a secure timestamp; the host's code hash
   into `Info.plist`), then `check-release.sh`.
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
6. **Upload**: `tsubame-<version>-macos-arm64.pkg` and
   `tsubame-uninstall.pkg` to the draft, and their lines added to the
   draft's `SHA256SUMS`.

It keeps its folder (it says where) with the signed files and Apple's
logs; delete it when done.

**Then try it on this Mac, as a user would**, before publishing:

1. In the browser, signed in to GitHub, open the draft and download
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
certificate and no credential anywhere; the steps exist so that switching
on is a reviewed change of one line plus the setup below.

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

### With Azure Artifact Signing (as designed in)

Microsoft's signing service (formerly Trusted Signing). Decided by the
owner (2026-12-12): the organisation's name may appear in the
certificate, so this is the route, with a *public trust* certificate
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

14. In `release.yml`: `SIGNING: "azure"`, and `environment: release` on
    the release job. From then on the release job waits for a reviewer's
    approval, and runs only for tags. In the same pull request, the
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
15. The first tag's run is the first signed build: its log lists each file
    as signed by the publisher, or fails. To try signing before a tag,
    allow the pull request's branch in the environment for that one run by
    hand, and take it out again.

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

In each case the steps marked *Signing* are replaced; the rest of the
workflow stays.

## Decisions for the owner

All decided by the owner on 2026-12-12.

1. **Who signs, under which name.** Azure Artifact Signing under the
   organisation's name, as designed in. The owner is setting it up (a
   tenant made from Partner Center, a pay-as-you-go subscription, the
   provider registered; the signing account and the identity validation
   next): the steps above.
2. **A release build without caches.** Yes. Built (security review of
   2026-12-12): `windows.yml`'s `without-caches` input, set by this
   workflow only.
3. **Attestations on every tag.** Yes, as designed.
4. **The `release` environment with required reviewers.** Yes. Set up
   together with signing (steps 11 and 14 above); `release.yml` gets
   `environment: release` in that change.
5. **A ruleset for `v*` tags** (second security review, N3). Yes: only the
   repository's administrators create, move or delete them. Set by the
   owner on 2026-12-12:
   [Protecting the release tags](#protecting-the-release-tags).
6. **The publisher's name in the release steps' logs** (second security
   review, N5). Accepted: it stays a variable, printed once it is set; it
   is public in every signed file.
