# How a release is made and guarded

What [`release.yml`](../.github/workflows/release.yml) does, why it is laid
out so, and what the repository must have for it. How to make a release:
[release.md](release.md).

Five rules shape it:

- **What signs builds nothing, and what builds holds nothing.** The jobs
  with a signing credential take the files the build jobs made, check them
  and sign them. They run no compiler and no program that was built.
- **Nothing is signed with a real credential** without the approval of the
  `release` environment, or from a commit that is not on `main`.
- **What is released is what was tested.** On the same commit,
  `windows.yml` builds the package, installs it and types through it, and
  `macos.yml` runs whole. The Windows installer is built from the package
  that `windows.yml` tested; the macOS files are built again, for the
  team, by the scripts that `macos.yml` tried. Nothing comes from a cache.
  The workspace's tests on Linux and Windows are not run again: they are in
  `main`'s own runs, which whoever makes the release looks at first
  ([release.md](release.md#each-release)).
- **Windows does not depend on macOS.** Both parts are
  [approved together](#one-approval), but a macOS part that fails holds
  nothing up, and it adds its files to the release later.
- **The updaters trust signatures, not the place a file is in.** The files
  of a release can be replaced by whoever may write to the repository, but
  the updaters install nothing that the signed
  [update manifest](#who-signs-the-update-manifest) does not name. This
  protects updates; a download by hand is
  [checked by hand](release.md#checking-a-release).

## Modes

The first job, `on-main`
([`release-mode.sh`](../scripts/release-mode.sh)), decides what a run may
do. Every other job needs it.

| Started on | `publish` | Mode |
|---|---|---|
| `main` | `false` | **trial**: built, tested, attested, and signed with the real credentials after the approval; nothing published, no tag |
| `main` | `true` | **release** of a new version; the approved job makes the tag `v<version>` |
| the tag `v<version>` | `true` | **release** that finishes a version whose tag exists |
| the tag `v<version>` | `false` | **trial** |
| another branch | `false` | **rehearsal**: stand-in credentials made in the run; no approval, no attestation, nothing published |
| another branch with `true`, or another tag | | stops |

It stops the run before anything is built when the `commit` input is not
the run's commit, the version is not the one in `Cargo.toml`, a trial's or a
release's commit is not on `main`, the tag exists on another commit (or at
all, for a release started on `main`), a release of the macOS part alone is
started on `main` (it is added on the tag), a release with the Windows part
has no notes, the release published last is one of
[data](release.md#data-releases), or
`release-files-changed` is not what changed ([Release files](#release-files)).
One run per version runs at a time; a second one waits.

**No updater takes a trial's files.** The manifest of a trial or a
rehearsal says `"product": "tsubame-trial"`. Every updater refuses it, the
scripts that sign by hand do too, and it is not attested. So a trial proves
the credentials without making an update. Its macOS packages are really
signed and notarized, and lie in the run's artifacts.

A rehearsal attests nothing because attestations go into Sigstore's public
log for good.

## The jobs

```mermaid
flowchart LR
  on-main --> windows-test
  windows-test --> windows-package
  windows-package --> windows-attest-built
  on-main --> ask-together
  windows-attest-built -.-> ask-together
  macos-sign-runner -.-> ask-together
  ask-together --> windows-sign
  ask-together --> macos-sign
  ask-together --> macos-manifest
  windows-attest-built --> windows-sign
  windows-sign --> windows-verify
  windows-verify --> windows-attest-signed
  windows-attest-signed --> windows-publish
  on-main --> macos-team
  macos-team --> macos-test
  macos-test --> macos-package
  macos-package --> macos-attest-built
  macos-attest-built --> macos-sign-runner
  macos-sign-runner --> macos-sign
  macos-sign-runner --> macos-manifest
  macos-sign -.-> macos-manifest
  macos-sign --> macos-try
  macos-manifest --> macos-try
  macos-try --> macos-attest-signed
  macos-attest-signed --> macos-attach
  windows-publish -.-> macos-attach
```

| Job | Runs on | Token | Secrets | What it does |
|---|---|---|---|---|
| `on-main` | Ubuntu | `contents: read` | | the inputs, the commit, the mode |
| `ask-together` | Ubuntu | `contents: read`, `actions: read` | | ends when both parts are ready, so that one approval covers them |
| `windows-test` | `windows.yml` | `contents: read`, `actions: read` | | builds the package, installs it, types through it and tests the installer |
| `windows-package` | Windows | `contents: read` | | builds the installer, with the model, and its bill of materials |
| `windows-attest-built` | Ubuntu | `id-token: write`, `attestations: write` | | the provenance of what was built |
| **`windows-sign`** | Ubuntu | `contents: read`, `attestations: read` | `UPDATE_CI_KEY`, `RELEASE_TAG_KEY` (`SIGNPATH_API_TOKEN`) | writes and signs the manifest, makes the tag |
| `windows-verify` | Windows | `contents: read` | | the release's own updater reads the signed files |
| `windows-attest-signed` | Ubuntu | `id-token: write`, `attestations: write` | | the provenance of the manifest |
| `windows-publish` | Ubuntu | `contents: write` | | publishes the release |
| `macos-team` | Ubuntu | none | | whether `APPLE_TEAM_ID` is set |
| `macos-test` | `macos.yml` | `contents: read`, `id-token: write`, `attestations: write` | | every macOS test |
| `macos-package` | macOS 15 | `contents: read` | | builds the bundle, both packages, unsigned, and the bill of materials |
| `macos-attest-built` | Ubuntu | `id-token: write`, `attestations: write` | | the provenance of what was built |
| `macos-sign-runner` | macOS 15 | none | | only gets a runner like `macos-sign`'s |
| **`macos-sign`** | macOS 15 | `contents: read`, `attestations: read` | the `APPLE_…` ones | signs, notarizes, staples |
| **`macos-manifest`** | Ubuntu | `contents: read`, `actions: read` | `UPDATE_CI_KEY` | writes and signs the macOS manifest |
| `macos-try` | macOS 15 and 26 | `contents: read` | | installs the signed package, types through it, removes it |
| `macos-attest-signed` | Ubuntu | `id-token: write`, `attestations: write` | | the provenance of the signed packages |
| `macos-attach` | Ubuntu | `contents: write` | | adds the files to the release |

The three in bold are the only ones in the `release` environment, and no
job holds both the CI key and an Apple credential. The two `-attest-built`
jobs run in trials and releases; `windows-attest-signed`,
`macos-attest-signed` and the two publishing jobs in releases only.

In a rehearsal `windows-sign-standin`, `macos-sign-standin` and
`macos-manifest-standin` take the places of the signing jobs. They run the
same scripts with keys and self-signed identities made in the job and
thrown away, and notarize nothing. `macos-try` is skipped, because
Gatekeeper accepts only what Apple notarized.

**What the signing jobs check first**: `windows-sign` and `macos-sign` check
each file's SHA-256 as the build job gave it, and GitHub's provenance
([`release-provenance.sh`](../scripts/release-provenance.sh)): made by
`release.yml` as it is at this commit, from this commit and ref, in this
run, on GitHub's own runners. `macos-manifest` takes the package from this
run's `macos-sign` and, before it signs anything, checks it against the
SHA-256 that `macos-sign` gave.

**How it holds secrets**: each reaches only the step that uses it. The SSH
keys go into an `ssh-agent` started in that step and never onto the disk.
What must be a file (each `.p12`, the notary key, the keychain) lies in the
runner's temporary directory, readable by that user alone, and is deleted
in the same job.

### One approval

GitHub's approval covers the jobs that wait for it at that moment. So the
three signing jobs all need `ask-together`
([`release-ask-together.sh`](../scripts/release-ask-together.sh)), and are
asked for at the same time when it ends. In a run of both parts it ends when
`windows-attest-built` and `macos-sign-runner`, the last jobs before the
signing, have both ended, in whatever way; with one part, at once.

- **It reads how far the two jobs are, every 20 seconds, and does not need
  them.** When a job is run again, GitHub also runs again every job that needs
  it. If a Windows job needed one of the macOS part, running that part again
  after Windows was published would sign and publish Windows again; the
  release exists by then, so that would fail, and the macOS files would not be
  added.
- **It lets nothing pass that would not pass without it.** It holds no
  secret, and it does not fail because of what it sees: each signing job runs
  exactly when its own part succeeded.
- **It does not wait for ever.** It ends 60 minutes after the first part was
  ready, after 4 hours, and when GitHub has not answered for 10 minutes. Each
  part then asks for itself, and the run has a warning.
- **Waiting costs no macOS runner**, and no time of a signing job: a job's
  limit counts from when it has its runner. GitHub lets a run wait 30 days for
  an approval.

Windows is published later for it, by as much as macOS is ready later: 10 to
20 minutes so far, and less when nobody would have approved at once. If the
job itself is lost, its runner for example, nobody is asked, and the failed
jobs, run again, ask at once. In a rehearsal it waits as in a release; there
only `windows-verify` runs after it, because it waits for the result of
`windows-sign`, which is skipped once `ask-together` has ended.
[`ci-ask-together-test.py`](../scripts/ci-ask-together-test.py) tries it in
every pull request.

### Windows

- `windows-package` takes the package `windows-test` built and tested. It
  builds the installer's custom actions again, fetches the model at the
  address and SHA-256 of `models.lock`, and builds the MSI. That MSI itself
  is not installed before it is published, unless Authenticode is on: the
  installer that the tests install is built in the same way from the same
  package, without the model.
- `windows-sign`
  ([`release-sign-windows.sh`](../scripts/release-sign-windows.sh)) verifies
  the statement that names the CI key against the two keys in `keys.rs`,
  writes the manifest for the MSI, requires the CI key to be the one the
  statement names, signs, and verifies the signature. In a release started
  on `main` it then makes the tag with the tag key
  ([`release-tag.sh`](../scripts/release-tag.sh)), over SSH with GitHub's
  host keys pinned in `packaging/github-known-hosts`.
- `windows-verify`
  ([`release-verify-windows.sh`](../scripts/release-verify-windows.sh)) runs
  the updater of the tested package on the signed files, offline, as the
  updater of the release published last would read them (of
  `MINIMUM_VERSION` when none is). It must refuse a trial's manifest as a
  release's. It cannot check a rehearsal, whose stand-in keys it does not
  trust: `ssh-keygen` does that.
- `windows-publish` publishes with the version's notes, marked *latest*, and
  never over a release that exists.

### macOS

- **`macos-package`** builds the bundle for the team in `APPLE_TEAM_ID`: the
  programs of a release accept only each other, by the team's signature
  ([macos-frontend.md](macos-frontend.md#signing)), so the Team ID is
  compiled in. It is no credential: every signed program shows it.
- **One macOS makes the package twice.** `macos-sign` makes the installer
  package again around the signed bundle and compares it with
  `macos-package`'s
  ([`compare-pkg.py`](../packaging/macos/compare-pkg.py)): the same scripts,
  pages and files but for what signing writes. So `macos-package`,
  `macos-sign` and its stand-in run on one label, macOS 15, the oldest
  macOS tsubame supports, and `macos.yml` makes the testers' package on it
  too.
- **A runner before the approval.** GitHub asks for an environment's
  approval before it looks for the job's runner, and a macOS job that gets
  none is cancelled after about 15 minutes. `macos-sign-runner` finds one
  first; when there is none, `macos-sign` is skipped and nobody is asked.
  That makes an approval for nothing rarer, not impossible: the runner it
  found is gone when `macos-sign` asks for its own. It is the last job
  before `ask-together` ends, so when macOS is the later part, as it usually
  is, the approval is asked for seconds after a runner was there.
- **`macos-sign`** makes a keychain from the `.p12` files
  ([`release-keychain-macos.sh`](../scripts/release-keychain-macos.sh)),
  signs every program with the hardened runtime and its entitlements from
  the commit, signs both packages, has Apple notarize them, staples them,
  and requires Gatekeeper to accept them and the bundle
  ([`release-sign-macos.sh`](../scripts/release-sign-macos.sh)). It runs
  none of the bundle's programs; which team they were built for is read
  from their files.
- **`macos-manifest`** needs what `macos-sign` needs, so one approval covers
  both. It waits for the notarized package, whose size and SHA-256 exist
  only then
  ([`release-wait-macos-signed.sh`](../scripts/release-wait-macos-signed.sh)),
  and signs the macOS manifest
  ([`release-sign-macos-manifest.sh`](../scripts/release-sign-macos-manifest.sh)).
  A job reads another's outputs only when it needs it, which would ask for a
  second approval. So it reads the packages' SHA-256 in the log of
  `macos-sign`, in the line `signed packages:` that ends its signing. Without
  exactly one such line, or with a package or a `SHA256SUMS` that differs
  from it, it signs nothing.
  [`ci-macos-manifest-test.py`](../scripts/ci-macos-manifest-test.py) tries
  this in every pull request.
- **`macos-try`** is where a release first runs. The package gets a
  download's quarantine mark, must be accepted by Gatekeeper, and is
  installed, typed through and removed; the installed updater checks the
  release's own manifest and package
  ([`ci-try-release.sh`](../packaging/macos/ci-try-release.sh)). Before the
  signing, CI can run only a development build of the same code; `macos.yml`
  also builds the release's files for a stand-in team and signs them with
  stand-in identities.
- **`macos-attach`** adds the files to the release of the version, published
  or a draft, if it is on the commit and has no macOS file yet. They have
  their own `SHA256SUMS-macos`, so that no published file is rewritten. When
  the Windows part of the run failed, nothing is attached.

## Who signs the update manifest

An updater installs a release only if it can verify the release's manifest
([updater.md](updater.md#authenticity)). Beside the installer, its bill of
materials and `SHA256SUMS`, a release therefore has:

| File | Signed by |
|---|---|
| `tsubame-update-2.json`, `.sig`: the manifest of the Windows updater | the CI key; by hand, the main key or the spare |
| `tsubame-update-macos.json`, `.sig`: the manifest of the macOS updater | the CI key; there is none in a release signed by hand |
| `tsubame-update-key.json`, `.sig`: the statement that names the CI key, kept in `packaging/update/ci-key.json` | the main key or the spare, by hand |

The main key and the spare are never in CI. The CI key signs a release's
manifests only while the statement names it and `keys.rs` names the same
keys as at the release published last, if there is one: the updaters refuse
a change of keys that the CI key signed. Otherwise, or with
`owner-signs=true`, `on-main` leaves the manifest to be signed by hand, and
the run makes a draft ([release.md](release.md#owner-signed-releases)). A
trial signs with the CI key whenever the statement names it, unless
`owner-signs` is set.

## What guards a release

| What | Guard |
|---|---|
| Starting a run | write access to the repository; by itself it signs and publishes nothing |
| The credentials | they are in the `release` environment only, which gives them to a run on `main` or a `v*` tag after its approval |
| What the approved jobs run | the workflow and the scripts of a commit on `main`; the approval shows the commit and whether [release files](#release-files) changed |
| Creating a `v*` tag | a ruleset: administrators, and the tag key, which only `windows-sign` gets |
| Moving or deleting a `v*` tag | a ruleset: administrators only |
| What the updaters accept | the manifest's signature, by a key they trust or one that such a key's statement names |
| What macOS accepts | the Developer ID signatures and Apple's notarization |

These guards rest on the maintainers who approve: the updaters accept what
they let through.

The CI key cannot change the keys the updaters trust. A new statement
revokes it ([release.md](release.md#replacing-or-revoking-the-ci-key)), on
each computer once its updater has read that statement; a computer that has
installed a bad release is not repaired by it.

### Release files

Some files decide what the approved jobs run, whom the updaters trust and
what runs as root on a user's Mac: the workflows, the release and signing
scripts, `check-workflows.py`, `packaging/update/`, the updaters' crates,
`packaging/github-known-hosts`, the macOS packages' own files
(`packaging/macos/pkg/`) and the scripts and entitlements in
`packaging/macos/` that `macos-sign` uses. The list is `critical` in
[`release-mode.sh`](../scripts/release-mode.sh).

`on-main` compares them with the release published last. With none
published yet, every one counts as changed. When any did, the run must have
been started with `release-files-changed=true`, and without it when none
did; it stops otherwise. So the run's name, which the approval shows, says
**RELEASE FILES CHANGED** exactly when it should, and the run's summary lists
the files, with a link to the changes when there is an earlier release.

## What check-workflows.py enforces

[`check-workflows.py`](../scripts/check-workflows.py) keeps this layout. CI
runs it, and its beginning has every rule. For `release.yml`:

- it is started by hand only, and every job needs `on-main`, which checks
  that the commit is on `main`;
- only the three signing jobs are in the environment, in trials and
  releases only, and only they have secrets, each by name in a step's
  `env:`; no job holds both the CI key and an Apple credential;
- the signing, attesting and publishing jobs run only a few harmless
  commands and the release scripts, no build tool and no program that was
  built. Every script they reach is a [release file](#release-files);
- only the attest jobs (and the call of `macos.yml`) may sign attestations,
  and only `windows-publish` and `macos-attach` may write to the repository,
  in a release, after a signing job;
- every signing job needs `ask-together`, which needs `on-main` alone, has no
  `if:` and no secret, and names the two jobs it waits for as they are named;
- no Windows job needs a macOS job;
- the stand-ins run in rehearsals only, with the same signing scripts;
- the jobs that make the macOS package run on one label, and `macos-sign`
  needs its runner job;
- nothing in a release restores a cache;
- a called workflow asks for no more than its caller grants. GitHub does not
  start a run in which one asks for more, and pull requests, which never run
  `release.yml`, would not show it.

It is a lint against mistakes, not a boundary. The marker for release files
is there so that the approver sees a change of the workflows and of this
check.

## Caches

A release restores no cache. Any run on `main` can write the caches that
other runs on `main` read, and some of what they hold, such as compiled
objects, cannot be checked again. So `release.yml` calls `windows.yml` and
`macos.yml` with `without-caches`, and everything is fetched, checked and
built in the run itself. For the same reason nothing that runs on `main`
may run code from a pull request.

## Authenticode through SignPath (prepared, off)

`SIGNING` in `release.yml` is `"off"`, and the steps for `"signpath"` are
skipped. What must be settled and changed to switch it on:
[release.md](release.md#signing). With it on:

1. `windows-package` also uploads the MSI alone, the artifact that SignPath
   takes from this run (`windows-msi`).
2. `windows-sign` sends the signing request with SignPath's own action,
   which lets SignPath verify that the artifact comes from this workflow, on
   GitHub's runners. It waits, at most three hours (the job's own limit has
   to be raised for that), for the approval that SignPath asks for itself,
   beside GitHub's. The signed MSI takes the unsigned one's place in the
   manifest and `SHA256SUMS`.
3. `windows-verify`
   ([`release-verify-authenticode.ps1`](../scripts/release-verify-authenticode.ps1))
   checks the signature of the MSI and of every program and DLL in it
   (valid, by `PUBLISHER_NAME`, with a timestamp), and installs and removes
   the MSI. The custom actions DLL is inside the MSI's Binary table, where
   this does not look.
4. `windows-attest-signed` also records the provenance of the signed MSI.

[`signpath.xml`](../packaging/windows/signpath.xml) says what SignPath signs:
every program and DLL in the MSI, then the MSI. SignPath signs only files
with version information, which every one has
([windows-frontend.md](windows-frontend.md#version-information)). The
publisher Windows shows would be SignPath Foundation. The updater of a
signed release has `PUBLISHER_NAME` built in and requires a signature by
that name of every installer
([updater.md](updater.md#the-authenticode-check)).

## Repository settings

What `release.yml` needs from the repository.

**The environment `release`** (Settings → Environments). It is made before
the first trial or release: when a job names an environment that does not
exist, GitHub makes it, without any protection.

- *Required reviewers*: the maintainers who may approve a release;
- *Allow administrators to bypass configured protection rules*: off;
- *Deployment branches and tags*: the branch `main` and the tags `v*`;
- its secrets:

| Secret | What it is | Without it |
|---|---|---|
| `UPDATE_CI_KEY` | the private half of the CI key, RSA 4096, without a passphrase; the statement in `packaging/update/` must name it | `windows-sign` and `macos-manifest` stop, unless the manifest is signed by hand |
| `RELEASE_TAG_KEY` | the private half of the tag key, below | a release stops before its tag |
| `APPLE_DEVELOPER_ID_P12`, `APPLE_DEVELOPER_ID_PASSWORD` | a `.p12` in base64 with the *Developer ID Application* identity, and the *Developer ID Installer* one unless the next two are set | `macos-sign` stops |
| `APPLE_DEVELOPER_ID_INSTALLER_P12`, `APPLE_DEVELOPER_ID_INSTALLER_PASSWORD` | the *Developer ID Installer* identity in a `.p12` of its own; both or neither | (one alone stops `macos-sign`) |
| `APPLE_NOTARY_KEY`, `APPLE_NOTARY_KEY_ID`, `APPLE_NOTARY_ISSUER` | an App Store Connect team key with *Developer* access: the text of its `.p8`, its ID, the issuer's ID | `macos-sign` stops |
| `SIGNPATH_API_TOKEN` | only with `SIGNING` on | |

**Repository variables**, which are not secret:

| Variable | What it is | Without it |
|---|---|---|
| `APPLE_TEAM_ID` | the Team ID the macOS programs are built for: ten upper-case letters and digits | releases have no macOS files |
| `PUBLISHER_NAME` | the publisher in Windows' list of apps, and with `SIGNING` on the name in the certificate; the public logs show it | the installer's default name |
| `SIGNPATH_ORGANIZATION_ID`, `SIGNPATH_PROJECT_SLUG`, `SIGNPATH_POLICY_SLUG` | only with `SIGNING` on | |

**The tag key** is a deploy key with write access, and the only one: the
second ruleset lets every such key pass.

**Two rulesets for the tags `v*`**, both active:

| Ruleset | Rules | May pass |
|---|---|---|
| `Release tags` | restrict updates, restrict deletions, block force pushes | *Repository admin* |
| `Release tag creation` | restrict creations | *Repository admin*, *Deploy keys* |

No other ruleset may let deploy keys pass, `main`'s least of all. To look at
them:

```
gh api 'repos/{owner}/{repo}/keys' --jq '.[] | [.title, .read_only] | @tsv'
gh api 'repos/{owner}/{repo}/rulesets' --jq '.[] | [.id, .name, .target, .enforcement] | @tsv'
gh api 'repos/{owner}/{repo}/rulesets/<id>' --jq '.conditions, .rules, .bypass_actors'
```

**Also:**

- *Release immutability* is off (Settings → General → Releases): the macOS
  files are added to a release that is published already, and so is a new
  statement when the CI key is revoked.
- The repository is public, which GitHub's artifact attestations need.
- The ruleset for `main` and the checks it requires: [ci.md](ci.md). The
  site's settings (Pages): [site.md](site.md).

The keys are made and set so; the files are deleted afterwards. The CI key:
[release.md](release.md#replacing-or-revoking-the-ci-key).

```
# The tag key.
ssh-keygen -t ed25519 -N "" -C "tsubame release tags" -f tag-key
gh repo deploy-key add tag-key.pub --allow-write --title "release tags"
gh secret set --env release RELEASE_TAG_KEY < tag-key

# The Developer ID identities, exported from Keychain Access with their
# private keys, here as one .p12 for each. (base64 -w0 <file> on Linux and
# in Git Bash.) The passwords are asked for.
base64 -i application.p12 | gh secret set --env release APPLE_DEVELOPER_ID_P12
gh secret set --env release APPLE_DEVELOPER_ID_PASSWORD
base64 -i installer.p12 | gh secret set --env release APPLE_DEVELOPER_ID_INSTALLER_P12
gh secret set --env release APPLE_DEVELOPER_ID_INSTALLER_PASSWORD

# The notary key, from App Store Connect (Users and Access, Integrations).
gh secret set --env release APPLE_NOTARY_KEY < AuthKey_<key id>.p8
gh secret set --env release APPLE_NOTARY_KEY_ID
gh secret set --env release APPLE_NOTARY_ISSUER
```
