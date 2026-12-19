# Releases finished in CI (design, TSU-121)

**A design, approved on 2026-12-17 and being built** ([Progress](#progress)).
[release.md](release.md) describes the release workflow as it is. This
document is the plan that replaces the owner's signing by hand. It was
written for review (TSU-121) before any workflow changes. What it builds
on:

- the owner's decisions of 2026-12-17: the one approval tap stays; the
  Apple credentials may live in the `release` environment's secrets;
  Windows code signing goes through SignPath Foundation, prepared and
  switched off until SignPath approves the project; Windows and macOS are
  released independently;
- the rules of the earlier reviews (O2 and N6 of the
  [first](security-review-2026-12-12.md) and
  [second](security-review-2026-12-12-round2.md) security reviews, N3's
  tag ruleset): a job that holds a signing credential or `id-token: write`
  builds nothing; attestations are made in a job that builds nothing; only
  the owner creates `v*` tags; `scripts/check-workflows.py` enforces the
  layout.

## In short

- **Home starts a release** with `workflow_dispatch` on `main`. The
  owner's one step is approving the `release` environment, which GitHub's
  phone app offers as a notification.
- **Windows publishes as soon as its part is done.** The macOS part
  attaches its files to the same release when they are ready, in the same
  run or, much later, in a run of its own.
- **The update manifest is signed in CI with a CI key of its own.** The
  owner's main key stays offline. It signs, once, a short statement naming
  the CI key, and it signs again only to replace or revoke that key. The
  updater learns to read such statements in a release that is still signed
  the old way (the bridge release, [below](#the-order-of-releases)).
- **The Mac files are signed, notarized and stapled in CI**, with the
  Developer ID certificates and an App Store Connect API key from the
  `release` environment's secrets. A job without credentials then installs
  the signed package and types through it, which until now only the owner
  could do on their Mac.
- **Authenticode through SignPath Foundation** is prepared and switched
  off. SignPath approves each release itself, in its own web app.

## Decisions to take first

Decided on 2026-12-17, with the design's approval: 1 as recommended (A), a
late macOS part asks for a second tap; 2 accepted, and the version
resources are added to every signed program as part of the SignPath
preparation, with the question about the custom actions DLL listed for
SignPath in the owner's steps; 3 accepted, the owner is asked to sign in to
GitHub with a security key or a passkey; 4 and 5 as proposed. The text
below is as it was proposed.

1. **A macOS part that comes after the tap needs a second tap.** GitHub
   approves the jobs that are waiting for the environment when the owner
   taps. Its documentation describes the approval of jobs, not of a run,
   so a job that reaches the gate later waits again (to be confirmed by
   the first trial run). The Windows and macOS signing jobs each wait for
   the tap. When both are waiting, one tap approves both. When the macOS
   part is still waiting for runners at the tap, it asks again when it
   gets there.
   - **(A) Recommended: keep every credential behind the approval.** One
     tap when both parts are ready together, a second one when macOS
     comes later. The run's summary says whether the macOS part is still
     building, so the owner can also wait and tap once.
   - **(B) One tap always.** The Apple credentials go to a second
     environment that has no reviewers and is limited to `v*` tags, and
     the macOS signing runs in a run started on the tag that the approved
     Windows job made. The guard for the Apple credentials is then the tag
     ruleset, not an approval: anyone with write access could start that
     run on an existing tag, though only with the workflow and the code
     of that tag's commit. This goes against "the approval gate guards
     every signing job", so it is not recommended.
2. **SignPath asks for its own approval.** Its terms for free open-source
   certificates (read 2026-12-17; the page calls itself a draft) say that
   every release needs a manual approval of the signing request by a
   trusted team member, with multi-factor sign-in to SignPath and to
   GitHub. So once Authenticode is on, each Windows release takes the
   GitHub tap and an approval in SignPath. This is SignPath's condition;
   no design avoids it.
3. **The owner's GitHub account becomes as valuable as the main key.**
   Today a thief needs the main key, kept in the owner's password manager,
   and a way to publish a release here. With the CI key in the `release`
   environment, the owner's GitHub account alone can approve a run that
   signs an update. Mitigations: the approval (Home's token cannot give
   it, [below](#what-guards-a-release)), a security key for the owner's
   GitHub sign-in (recommended), revocation without the main key leaving
   the owner's hands, and later SignPath's own approval.
   [updater.md](updater.md#where-the-manifest-key-lives) has said "never
   in CI" since 2026-12-12. That stays true of the main key, and the page
   will say what changed.
4. **Release notes come from the version pull request.** The owner wrote
   them on the draft until now. Proposed: the version pull request adds
   `packaging/release-notes/<version>.md` (Japanese, for users), and the
   workflow refuses to publish without it.
5. **The Azure Artifact Signing steps leave the workflow.** SignPath is
   the route; Azure stays in [release.md](release.md#signing) as the
   fallback, not wired in.

## Starting a release

Only by hand (`workflow_dispatch`). The `push: tags` trigger goes, for two
reasons: Home cannot create `v*` tags, and the approved job now creates the
tag, which must not start a second run.

```
gh workflow run release.yml --ref main -f version=0.5.0 -f commit=<sha> -f publish=true
```

| Input | Default | Meaning |
|---|---|---|
| `version` | (required) | The version to release: must be the one in `Cargo.toml` |
| `commit` | (required) | The commit Home means: must be the run's own (`github.sha`), so a run started after something else merged stops at once |
| `part` | `both` | `windows`, `macos` or `both` |
| `publish` | `false` | `false`: a trial, which publishes nothing |
| `owner-signs` | `false` | Leave the manifest for the owner to sign by hand ([Owner-signed releases](#owner-signed-releases)) |
| `release-files-changed` | `false` | Must be `true` exactly when a release file changed since the release published last ([What guards a release](#what-guards-a-release)) |

The run is named after the version, part and mode (`run-name:`), so the
approval on the phone says what it approves. With
`release-files-changed`, the name also says **RELEASE FILES CHANGED**. One run per version at a time
(`concurrency: release-<version>`, nothing cancelled).

**Modes.** The first job, `on-main`, decides the mode. Every mode requires
that the `commit` input is the run's commit and that the version is the
one in `Cargo.toml`. Every mode except a rehearsal requires that the
commit is on `main` (`git merge-base --is-ancestor`, as today).

| Ref the run is started on | `publish` | Mode |
|---|---|---|
| `main` | `false` | **trial**: built, tested, attested, signed with the real credentials after the tap; nothing published, no tag; its manifest is a trial's, which no updater accepts |
| `main` | `true` | **release** of a new version: there is no tag `v<version>` yet |
| `v<version>` | `true` | **release** that finishes a version whose tag exists: `part=macos` (the Mac files later), or `part=windows` when its publishing failed after the tag was made |
| `v<version>` | `false` | **trial** |
| any other branch | `false` | **rehearsal**: stand-in credentials made in the job, no environment, no attestation, nothing published: the proof of a pull request |
| any other branch | `true` | stops |

So the old rule changes in one place: a branch's run may now build. What
the rule promised still holds: nothing is signed with a release credential
or published from a commit that is not on `main`.

**A trial's manifest.** A trial signs the manifest with the CI key, so
that the trial proves the key, the statement and `verify-release`. A
manifest signed so would otherwise be a release's: anyone could put a
trial's files in the release of that version, and the updaters would take
them, though the owner never approved a release. So in a trial or a
rehearsal the manifest says `"product": "tsubame-trial"`. Every updater,
from v0.1.0 on, accepts only `"product": "tsubame"`, and refuses it;
`verify-release --trial` checks it as a trial's, with every other rule of a
release. The owner's signing scripts refuse it too, so an owner-signed
trial leaves nothing an updater takes either. Only a release's manifest
gets an attestation.

## The jobs

```mermaid
flowchart LR
  on-main --> windows-test
  windows-test --> windows-package
  windows-package --> windows-attest-built
  windows-attest-built --> windows-sign
  windows-sign --> windows-verify
  windows-sign --> windows-attest-signed
  windows-verify --> windows-publish
  windows-attest-signed --> windows-publish
  on-main --> macos-team
  macos-team --> macos-test
  macos-test --> macos-package
  macos-package --> macos-attest-built
  macos-attest-built --> macos-sign
  macos-sign --> macos-try
  macos-sign --> macos-attest-signed
  macos-try --> macos-attach
  macos-attest-signed --> macos-attach
  windows-publish -.-> macos-attach
```

`windows-sign` and `macos-sign` are the only jobs in the `release`
environment. No Windows job needs a macOS job, so Windows never waits for
macOS. The dotted line: `macos-attach` attaches to the release that
`windows-publish` made, and waits for it when the macOS part comes first.
In a rehearsal, stand-ins take the places of the two signing jobs
(`windows-sign-standin`, `macos-sign-standin`). They run the same scripts
with credentials made in the job: an RSA key and a statement for the
manifest, self-signed stand-ins for the Developer ID identities, and no
notarization. The attest and publish jobs are skipped, and so is
`macos-try`, because Gatekeeper accepts only Apple's signatures.

### Who holds what

| Job | Runner | Token (`permissions:`) | Secrets | What it runs |
|---|---|---|---|---|
| `on-main` | Ubuntu | `contents: read` | none | git, the input checks |
| `windows-test` | (windows.yml, whole) | `contents: read`, `actions: read` (the call's grant, as today) | none | the build and every test, without caches |
| `windows-package` | Windows | `contents: read` | none | the custom actions DLL (cargo), the model, the MSI (WiX, pinned), the SBOM (cargo-cyclonedx, pinned): all the building of the Windows part |
| `windows-attest-built` | Ubuntu | `id-token: write`, `attestations: write` | none | `actions/attest` on what `windows-package` made |
| **`windows-sign`** | Ubuntu | `contents: read`, `attestations: read` | `UPDATE_CI_KEY`, `RELEASE_TAG_KEY`; later `SIGNPATH_API_TOKEN` | downloads, hash and provenance checks, SignPath (when on), the manifest, `ssh-keygen`, the tag |
| `windows-verify` | Windows | `contents: read` | none | the release's own updater on the signed files; Authenticode checks and an install of the signed MSI (when on) |
| `windows-attest-signed` | Ubuntu | `id-token: write`, `attestations: write` | none | `actions/attest` on the published files |
| `windows-publish` | Ubuntu | `contents: write` | none | `gh release create` |
| `macos-team` | Ubuntu | none | none | reads `APPLE_TEAM_ID`, as today |
| `macos-test` | (macos.yml, whole) | as today | none | the macOS tests, without caches |
| `macos-package` | macOS 26 | `contents: read` | none | the bundle built for the team, `check-release.sh`'s part that needs no signature (`build-release.sh` asks the host which team it was built for, here and nowhere later), the tar file, both packages, the SBOM |
| `macos-attest-built` | Ubuntu | `id-token: write`, `attestations: write` | none | `actions/attest` |
| **`macos-sign`** | macOS 26 | `contents: read`, `attestations: read` | `APPLE_DEVELOPER_ID_P12`, `APPLE_DEVELOPER_ID_PASSWORD` (and `APPLE_DEVELOPER_ID_INSTALLER_P12`, `APPLE_DEVELOPER_ID_INSTALLER_PASSWORD` when the Installer identity is a `.p12` of its own), `APPLE_NOTARY_KEY`, `APPLE_NOTARY_KEY_ID`, `APPLE_NOTARY_ISSUER` | downloads, checks, a temporary keychain, `codesign`, `pkgbuild`/`productbuild` through `build-pkg.sh`, `compare-pkg.py`, `productsign`, `notarytool`, `stapler`, `spctl` |
| `macos-try` | macOS (15 and 26) | `contents: read` | none | installs the signed package as a user would, Gatekeeper's verdict with a download's quarantine mark, the typing test through the signed bundle (`ci-typing.sh`), the uninstaller |
| `macos-attest-signed` | Ubuntu | `id-token: write`, `attestations: write` | none | `actions/attest` |
| `macos-attach` | Ubuntu | `contents: write` | none | `gh release upload` |

**Why the two signing jobs build nothing.** They check out the repository
for its scripts, its keys file and its statement, never to compile. They
download the files the build jobs made and compare each file's SHA-256
with the build job's output. They then check its provenance with `gh
attestation verify`: made by `release.yml` from this commit, on GitHub's
runners, in this run (the certificate's run address). Then they sign. They
run Apple's tools, OpenSSH's `ssh-keygen`, `gh`, `git`, and the
repository's shell and Python scripts. They run no compiler, no package
manager, and no program that was built. Which team the bundle was built
for is read from its programs' files: each holds the words of a team
build's requirement and the Team ID, which `sign-programs.sh` and
`check-release.sh` look for. (Proposed first: a file that `macos-package`
would write after asking the host. Reading the programs' files needs no
file of its own to trust.) `sign-bundle.sh`, which asks the host, is left
for builds of one's own. Making the package
again around the signed bundle (`build-pkg.sh`) is Apple's `pkgbuild` and
`productbuild` on the repository's scripts and pages, as on the owner's
Mac today, not a build. Each secret reaches only the steps that use it,
through the step's `env:`. The two SSH keys never touch the disk: each
goes to an `ssh-agent` started in its step. What must be a file (each
`.p12`, the `.p8`, a temporary keychain) lives in the runner's temporary
directory, made with `umask 077`, and is deleted in the same step.

**When the tap comes.** GitHub checks an environment's rules before it
sends a job to a runner. So the tap comes after the builds, and a macOS
signing job that is approved then waits for its runner, holding nothing
yet.

### Windows

1. `windows-test`: `windows.yml`, whole, as today.
2. `windows-package` builds what is released, uploads it as the artifact
   `windows-built` (and the MSI alone as `windows-msi`, the one file
   SignPath takes), and gives each file's SHA-256 as an output.
3. `windows-attest-built`: the MSI's provenance, and the SBOM bound to it.
4. `windows-sign`, after the tap:
   - the checks above;
   - with Authenticode on, the signing request to SignPath, which waits
     for SignPath's approval, then the signed MSI
     ([below](#authenticode-through-signpath-prepared-off));
   - `tsubame-update-2.json`, the manifest
     ([below](#the-ci-key-for-the-update-manifest)), naming the final MSI;
   - its signature with the CI key (`ssh-keygen -Y sign -n
     tsubame-update`, through the agent), verified with `ssh-keygen -Y
     verify` against the key that the repository's statement names. The
     statement is verified first, against the two keys in `keys.rs`. A CI
     key that is not the one the statement names stops the job;
   - the bridge files, downloaded from the bridge release and checked
     against the SHA-256 pinned in the repository and against `keys.rs`;
   - `SHA256SUMS`;
   - the artifact `windows-signed`;
   - in a release, the tag `v<version>` on the commit, pushed with the tag
     key. A tag of that name on another commit stops the job.
5. `windows-verify`, on Windows, holding nothing: the release's own updater
   (from the package `windows-test` tested) decides on the signed files as
   the updater of the latest published version would, offline (a new
   subcommand, `tsubame-update verify-release`). It reads the bridge
   files with the old updaters' rules. With Authenticode on, every
   signature in the MSI and on it is checked (valid, timestamped, by the
   publisher), and the signed MSI installs and uninstalls. In a rehearsal
   the updater cannot take part, because it trusts only the real keys:
   the stand-in signatures are checked with `ssh-keygen` alone, and the
   summary says so.
6. `windows-attest-signed`: provenance of the published MSI (when signing
   changed it), the SBOM bound to it, and `tsubame-update-2.json`.
7. `windows-publish`, in a release: `gh release create v<version>
   --verify-tag --latest`, with the notes file and every Windows file.
   While the macOS part is still to come, the notes get a line saying that
   the Mac files follow; `macos-attach` removes it. In owner-signed mode,
   it makes a draft instead ([below](#owner-signed-releases)).

### macOS

1. `macos-team` and `macos-test`, as today.
2. `macos-package`: today's `release-macos` job without its attestations.
   It builds the bundle for the team, makes the tar file and both
   packages unsigned, writes the SBOM, and uploads them as `macos-built`
   with their SHA-256 as outputs.
3. `macos-attest-built`: provenance of the three unsigned files, the SBOM
   bound to the unsigned installer package.
4. `macos-sign`, after the tap. Steps 2 to 4 of
   [`sign-macos.sh`](../scripts/sign-macos.sh) are
   [`release-sign-macos.sh`](../scripts/release-sign-macos.sh), which
   both the job and the owner's script run:
   - the checks above;
   - a temporary keychain with the Developer ID Application and
     Developer ID Installer identities from the `.p12` (one with both, or
     one for each), found by kind and Team ID
     ([`release-keychain-macos.sh`](../scripts/release-keychain-macos.sh)).
     The log shows their SHA-1 hashes and the Team ID, not the
     certificate's name (which every signed file shows anyway). Apple's
     Developer ID intermediate certificate (G2) is in the runner image's
     System keychain on macOS 15 and 26, and a `.p12` may bring it too
     (an `openssl pkcs12` re-export keeps every certificate of its
     input). It is looked for by its SHA-256 in the job keychain, the
     System keychain and the search list, and fetched from Apple and
     checked against the pinned SHA-256 only when it is in none of them.
     An import that says it is there already ("The specified item
     already exists in the keychain", which stopped v0.5.0's first macOS
     try) is believed only if the pinned certificate is then found; the
     identity check decides the rest. A rehearsal makes the keychain
     from stand-ins with one `.p12` for each, as the owner's are;
     `macos.yml` tries both layouts every night, one for each with the
     intermediate and without;
   - `sign-programs.sh` (hardened runtime, each program's entitlements
     from the commit, a secure timestamp, the host's code hash into
     `Info.plist`), then `check-release.sh`'s signature checks;
   - the installer package made again around the signed bundle and
     compared with the unsigned one (`compare-pkg.py`), as today;
   - both packages signed with `productsign`; the keychain is deleted
     when the signing ends, whether it went through or not;
   - both packages notarized: `notarytool submit --wait` with the App
     Store Connect API key (`--key`, `--key-id`, `--issuer`), Apple's log
     fetched either way, anything but *Accepted* stops the job; then the
     key file is deleted;
   - `stapler staple`, `stapler validate`, and Gatekeeper's verdict
     (`spctl --assess`, *Notarized Developer ID*) for both packages and
     the bundle;
   - the artifact `macos-signed`.
5. `macos-try`
   ([`ci-try-release.sh`](../packaging/macos/ci-try-release.sh)), holding
   nothing, on two fresh runners at once (macOS 15 and 26):
   the signed package with a download's quarantine mark, accepted by
   Gatekeeper, installed with `installer`, the typing test through the
   signed bundle, then the uninstaller. Until now a release build could
   not be tried on CI: its programs accept only each other's signatures by
   the team ([release.md](release.md#macos)). Signed, they can.
6. `macos-attest-signed`: provenance of the two signed packages.
7. `macos-attach`, in a release ([next section](#windows-first-macos-when-it-is-ready)).

## Windows first, macOS when it is ready

The Windows part makes the release: the tag, the release, *latest*. The
macOS part never holds it up, and adds to it:

- **In the same run.** `macos-attach` needs `windows-publish`. Its
  condition lets it run when `windows-publish` is skipped only in a
  `part=macos` run, so a failed Windows part never gets Mac files
  attached to nothing. It checks that the release `v<version>` exists, is
  on the commit and has no signed Mac files yet. It uploads the signed
  packages, the unsigned files the attestations are of, and the SBOM.
  It adds `SHA256SUMS-macos` beside Windows' `SHA256SUMS` instead of
  rewriting a published file. Then it removes the line in the notes that
  said the Mac files would follow. In owner-signed mode it attaches to
  the draft.
- **Much later, in a run of its own.** When the macOS jobs fail, or GitHub
  gives up waiting for a runner, Home starts the macOS part alone on the
  tag:

  ```
  gh workflow run release.yml --ref v0.5.0 -f version=0.5.0 -f commit=<the tag's commit> -f part=macos -f publish=true
  ```

  It builds and tests the tag's commit on macOS, waits for a tap, and
  attaches as above. Re-running a failed job also asks for a tap again,
  because it is a new deployment.
- **Without `APPLE_TEAM_ID`**, as today: no macOS jobs, a warning in the
  summary, and notes that say the release has no Mac files.

A release must stay open to new files after it is published, so the
repository's *release immutability* setting (Settings → General →
Releases) stays off. Home's token cannot read that setting; the owner
checks it once ([below](#the-owners-one-time-steps-in-order)). The site
links to a release's files by their versioned addresses and is updated by
a pull request after publishing, as today; while the Mac files are
missing, its Mac links stay on the previous release's package
([site.md](site.md#on-each-release)).

## The CI key for the update manifest

The updaters before the bridge release (v0.1.0 to v0.4.0) trust two keys
compiled in: the main key and the spare
([updater.md](updater.md#replacing-keys-from-the-updaters-first-version)).
They act only on `tsubame-update.json` in the latest release, signed by one
of the two. So no CI key can sign for them, and the change takes two
releases: a bridge release, signed the old way, whose updater can trust a
CI key, and then the CI-signed ones.

### The files in a release

| File | Signed by | Read by |
|---|---|---|
| `tsubame-update.json`, `.sig` | the main key, by hand, once: from the first CI-signed release on, a copy of the bridge release's own files, frozen | updaters of v0.1.0 to the version before the bridge, which install the bridge release and go on from there |
| `tsubame-update-2.json`, `.sig` | the CI key, in CI; for a change of keys, the main key or the spare by hand | updaters from the bridge release on |
| `tsubame-update-key.json`, `.sig` | the main key (or the spare), by hand, only when the CI key changes | updaters from the bridge release on, when the manifest is signed by a key that is not compiled in |

`tsubame-update-2.json` has the format of `tsubame-update.json` (format 1);
only its name is new, so that each updater reads the files it can verify.
The bridge release has both manifests, with the same bytes and the same
signature. The repository pins the bridge files' SHA-256
(`packaging/update/bridge.txt`, added after the bridge release, v0.5.0,
was published). It also holds the statement and its signature
(`packaging/update/ci-key.json`, `.sig`), which CI attaches to every
release.

### The statement

```json
{
  "format": 1,
  "product": "tsubame",
  "purpose": "update-ci-key",
  "serial": 1,
  "key": "SHA256:<the CI key's fingerprint>",
  "made": 1797500000
}
```

An OpenSSH file signature of its exact bytes by the main key (or the
spare), in its own namespace, `tsubame-update-key`. A manifest signature,
namespace `tsubame-update`, can therefore never pass for a statement, nor
a statement for a manifest. The owner makes and signs it with a new
script, `scripts/sign-ci-key.ps1` (and `.sh`): it reads the CI key's public
half, takes the next serial, signs through the password manager's agent
(which asks for approval, as for a manifest), and verifies the result.
`"key": ""` names no CI key at all.

The CI key is RSA 4096 and signs `rsa-sha2-512`, like the main key: the
updater verifies with Windows' CNG, which has no Ed25519
([updater.md](updater.md#the-algorithm-and-the-format)). The owner makes
it on their own machine and puts it into the `release` environment's
secrets. No copy is kept: a lost CI key is replaced by a new one and a new
statement.

### What the updater does, from the bridge release on

1. It fetches `tsubame-update-2.json` and its signature, with the same
   size caps as now.
2. If the signature is by the main key or the spare, everything goes as
   today.
3. Otherwise it fetches the statement and its signature (at most 4 and
   8 KiB). It verifies the statement's signature with the main key or the
   spare (namespace `tsubame-update-key`) before reading a byte of it as
   JSON. It refuses a statement whose serial is below the highest it has
   seen (remembered in `state.txt` as `key-serial`; that file's reader
   already skips names it does not know, so older versions still read
   it), or below the serial compiled in at build time from the
   repository's statement. Then the manifest's signer must be an RSA 4096
   key with the statement's fingerprint, and the manifest's signature
   must verify with it (namespace `tsubame-update`). Only then does it
   read the manifest. It remembers the statement's serial.
4. A manifest signed by the CI key may not change keys: its `keys` must
   be the ones compiled in. Like the main key, it can never bring in
   another publisher's name for the Authenticode check (only the spare
   can, as now).

These are small additions to readers that are already fuzzed (`sshsig.rs`,
`json.rs`). The statement's reader gets a fuzz target of its own, and the
tests sign statements and manifests with keys that `ssh-keygen` makes in
the test, as the manifest's tests do now.

### What the CI key can do, and what it cannot

It can sign a manifest that the updaters from the bridge release on act on.
That is the power the main key has over routine releases: the installer it
names runs as the system account, and nothing can constrain what an
installer does. It cannot change the keys, the spare or the publisher's
name built in. Alone it is useless: updaters fetch only from this
repository's releases, so a thief also needs to publish here. Anyone who
can publish here and approve a run already gets the CI key's signature
without stealing it (decision 3 above).

### Revocation

1. **Stop it in CI.** The owner deletes or replaces `UPDATE_CI_KEY` in the
   environment (`gh secret delete --env release UPDATE_CI_KEY`, or `set`
   with a new key).
2. **Tell the updaters.** The owner signs a statement with the next
   serial, naming the new CI key or none, by hand with the main key
   (`scripts/sign-ci-key.ps1`). The main key never leaves the password
   manager. Home commits it in a pull request and uploads it at once to
   the latest release (`gh release upload --clobber`). Updaters that read
   it refuse anything signed by the old key from then on, the latest
   release's own manifest included, until the next release, which is
   signed by the new key.
3. **What it cannot do**, as for any key: a machine that installs a
   thief's update before it reads the new statement is the thief's. A
   thief who controls the repository's releases can keep serving the old
   statement, which only the machines that saw the new one refuse.

No expiry date. It would bound a theft nobody noticed, but it would make
the owner sign a statement every few months, which is the work this
design removes. It could be added later as a field of the statement.

**After a change of the main key** (lost or stolen, signed by the spare,
as today), the statement must be signed again by the new main key, since
the new updaters no longer trust the old one. Until then CI-signed
manifests are refused, and releases are owner-signed.

### Owner-signed releases

The by-hand path stays, for what CI must not sign:

- the bridge release, which updaters that trust no CI key must accept;
- a change of keys in `keys.rs` (the CI key may not sign one);
- the spare-key recovery;
- the time between revoking a CI key and its new statement.

`on-main` chooses it by itself when `packaging/update/bridge.txt` is
missing or `keys.rs` differs from `keys.rs` at the latest published
release's tag. Home can also ask for it (`owner-signs`). A trial still
signs with the CI key whenever the statement allows it, as a proof (a
trial's manifest, which no updater accepts), and its summary says that a
release would be owner-signed. The run then does
everything else (the tap, SignPath, the tag, the Mac files), and
`windows-publish` makes a draft with the manifest unsigned. The owner runs
[`sign-update-manifest.ps1`](../scripts/sign-update-manifest.ps1) as
today, and publishes the draft. The script learns three things: the
provenance of a run started on `main` (`--source-ref refs/heads/main`); a
draft with both manifest names, where it uploads the signature under both;
and the CI-signed releases it may find as the release published last.

### The order of releases

1. **Pull request: the updater** (the steps above, the `verify-release`
   subcommand, the owner's scripts). It needs no key, because the CI key
   is named by the statement, not compiled in.
2. **Pull requests: the release workflow** (the jobs, the checks, the
   documents). Their proof is a rehearsal on their branch.
3. **The owner's one-time steps** ([below](#the-owners-one-time-steps-in-order)),
   with the CI key and its statement.
4. **Pull request: the statement** (`packaging/update/ci-key.json`, `.sig`),
   so that the bridge release's updater has its serial compiled in.
5. **A trial on `main`**: the Windows files with the manifest signed by
   the CI key, and the Mac files signed, notarized and stapled, nothing
   published. This is TSU-121's proof.
6. **The bridge release** (v0.5.0, published on 2026-12-18),
   **owner-signed**. It carries the new updater. Its Mac part can already
   be signed in CI.
7. **Pull request: `packaging/update/bridge.txt`**, pinning the bridge
   release's `tsubame-update.json` and `.sig`.
8. **The first CI-signed release.** Updaters of the bridge release take it
   from `tsubame-update-2.json`. Older ones take the bridge first, and
   this one the next day. From here on a release is one tap (and, once
   Authenticode is on, SignPath's approval).

## What guards a release

Home and the agents work through the owner's own GitHub account, with a
fine-grained token. So what the owner's tap means depends on what that
token may do. Checked by an AI agent on 2026-12-17, with requests that
change nothing: GitHub refused it the review of a deployment ("Resource
not accessible by personal access token", asking for `deployments=write`;
tried on a run that does not exist), and reading the repository's
secrets, an environment's secrets and the variables (asking for
`secrets`, `environments` and `actions_variables`). It was refused
creating a ruleset on 2026-12-12 ([release.md](release.md#protecting-the-release-tags)).

| What | Guard |
|---|---|
| Starting a release | Anyone with write access, Home included. Starting signs and publishes nothing by itself |
| The CI key, the tag key, SignPath's token, the Apple credentials | In the `release` environment only. Only `windows-sign` and `macos-sign` name it. They run after the owner's tap, only for runs on `main` or a `v*` tag (the environment's rule and `on-main`'s). Administrators cannot skip the rule (setting off). The agents' token cannot approve |
| What the approved jobs run | The workflow and scripts of a commit on `main`. `check-workflows.py` keeps those jobs to downloads, checks and signing. The tap shows the commit. `main` requires CI to pass, not a review. SignPath may ask for a stricter rule on `main` when it is switched on (its "GitHub SCM policies") |
| Creating a `v*` tag | The tag ruleset: administrators, and the tag key, which only `windows-sign` holds. A `v*` tag therefore exists only for an approved release, or one the owner made |
| Moving or deleting a `v*` tag | Administrators only, as today (a second ruleset, which the tag key does not pass) |
| What installed updaters accept | The manifest's signature, by a key the updater trusts or one that the main key's statement names. Files on GitHub are not the root of trust: today any workflow run of this repository that asks for `contents: write` can change a release's files, and the signatures (manifest, Authenticode, Developer ID with notarization) are what stop a changed one |
| What Macs accept | The Developer ID signatures and Apple's notarization, as before |

The approval is still the owner's own judgement. The approval page shows
the run and its commit, and the run's summary lists what each signing job
will sign.

**What remains: one account.** The owner, Home and the agents act through
one GitHub account, the owner's; Home and the agents with a token. That
token can change `main`, and `main` requires CI to pass, not a review: a
required review cannot work with one identity, because GitHub never
counts an author's own approval. So a change to the workflow or to a
script the approved jobs run reaches the next release with no other
person having read it, and `check-workflows.py` is a lint for honest
mistakes, not a boundary (the same token can change it). Whoever holds
that token can therefore have the approved jobs sign or publish what they
choose, if the owner approves the run. What stands against that:

- the token cannot approve, read a secret, or change the environment or
  the rulesets (checked as above);
- the CI key cannot change the keys or the publisher
  ([What the CI key can do](#what-the-ci-key-can-do-and-what-it-cannot)),
  and it is revoked by a statement;
- the release files: `.github/workflows/`, `scripts/release-*`,
  `scripts/check-workflows.py`, `scripts/sign-*`, `packaging/update/`,
  `crates/tsubame-update/src/keys.rs`, `packaging/github-known-hosts`, and
  the `packaging/macos/` scripts and entitlements `macos-sign` uses (the
  list is `critical` in `scripts/release-mode.sh`; `check-workflows.py`
  checks that it covers every script an approved job reaches).
  `on-main` lists those that changed since the release published last (by
  `git diff` against its tag), and stops unless the run was started with
  `release-files-changed` matching. So when any did, the run's name, which
  the approval screen shows, says **RELEASE FILES CHANGED**, as does
  `windows-sign`'s name, and the summary lists them with a link to their
  changes. The owner then reads those changes, or asks for them to be
  read, before approving.

A second person, or a second account of the owner's for Home with its
own token and a required review from the owner on `main`, would close
this. It would also need the owner to review every change of the release
files.

## Authenticode through SignPath (prepared, off)

`SIGNING: "off"` until SignPath approves the project; `"signpath"` then.
Everything for it is in the workflow and skipped while off.

- **One signing request per release, if SignPath can deep-sign all of
  it.** The request is the unsigned MSI. Its artifact configuration (kept
  in the repository, `packaging/windows/signpath.xml`, for the owner to
  paste into SignPath) signs every program and DLL in it, re-packs it, and
  signs the MSI ([SignPath's example](https://docs.signpath.io/artifact-configuration/examples),
  read 2026-12-17). **Open point:** the installer's custom actions DLL is
  in the MSI's Binary table, which that example does not cover. If
  SignPath cannot sign it there, the fallback is two requests: the
  programs and the custom actions DLL before the MSI is built, then the
  MSI. That means two approvals in SignPath and two taps, because the MSI
  is built between them in a job that holds nothing. To ask SignPath
  when applying.
- **The request** goes through SignPath's own action,
  `signpath/github-action-submit-signing-request`, pinned by commit, used
  only with signing on. It is the one third-party action this adds, for a
  reason: it is how SignPath verifies the artifact's origin (this
  repository's run, every job before it on GitHub's own runners). The job
  waits for SignPath's approval, at most a few hours.
- **SignPath Foundation's conditions** ([terms](https://signpath.org/terms),
  read 2026-12-17, marked a draft): a manual approval of every release in
  SignPath; multi-factor sign-in to SignPath and GitHub for everyone in
  the team; a code signing policy on the project's home page (the site),
  with their attribution; the project already released in the form to be
  signed, and some reputation; only the project's own binaries signed;
  **every signed binary with version information**, product name the
  project's, product version the same in each build. Every program and
  DLL has it now, the custom actions DLL too, and CI checks it on Windows
  ([windows-frontend.md](windows-frontend.md#version-information)).
- **The publisher Windows shows is "SignPath Foundation"**: the
  certificate is issued to the foundation. `PUBLISHER_NAME` becomes that
  name, and every project the foundation signs shares it. So the updater's
  name check means "signed through SignPath Foundation", weaker than a
  certificate in tsubame's own name. Whether to pin more (the issuer) is
  the open point TSU-64 and TSU-92 already have, with the RFC 3161
  timestamp question. Both are settled in the pull request that switches
  signing on.

**What is in the workflow, skipped while `SIGNING` is `"off"`:**

1. `windows-package` uploads the MSI alone as the artifact `windows-msi`
   (with `SIGNING: "signpath"` only), and gives its artifact's ID as an
   output. That artifact is what the signing request names: SignPath
   downloads it from this run, a zip file with the one MSI, which
   `signpath.xml` describes.
2. `windows-sign`, after the tap and the checks of the unsigned files: the
   step "Authenticode, through SignPath", SignPath's action with
   `SIGNPATH_API_TOKEN` (a secret of the `release` environment, in that
   step's inputs only), the organisation, project and policy from
   repository variables, the artifact's ID, waiting for the signed MSI at
   most three hours, into `authenticode/`. Then
   `release-sign-windows.sh`, given that folder (`AUTHENTICODE_DIR`),
   takes the signed MSI in place of the unsigned one: the folder must hold
   that one file and nothing else, and it must differ from the unsigned
   MSI. The manifest names the signed MSI, `SHA256SUMS` lists it, and the
   job gives its SHA-256 as an output (`msi-sha256`). With signing off,
   `AUTHENTICODE_DIR` must be empty; in a rehearsal it is too (SignPath
   signs only for the `release` environment), and the script says that
   the MSI is not signed.
3. `windows-verify`, in a trial or a release:
   `scripts/release-verify-authenticode.ps1` checks the MSI's signature
   and that of every program and DLL in it, taken out by an administrative
   installation (`msiexec /a`, which runs no custom action): each valid
   (Windows' own check, the chain to a root it trusts), by
   `PUBLISHER_NAME` (the certificate's common name), with a timestamp.
   Then it installs the signed MSI quietly and removes it. It says that
   the custom actions DLL in the Binary table is not checked there (the
   open point above). The release's own updater, run before it, checks
   the MSI's signature as every user's will once `REQUIRE_AUTHENTICODE` is
   on.
4. `windows-attest-signed`, in a release: the signed MSI is another file
   than the one `windows-attest-built` attested, so it checks the signed
   MSI against `windows-sign`'s `msi-sha256`, and attests its provenance
   and the SBOM bound to it. The provenance of the unsigned MSI stays
   (what SignPath was given).

**Switching on** is one reviewed pull request, and these are its changes:

- `SIGNING: "signpath"` at the top of the workflow, and
  `REQUIRE_AUTHENTICODE = true` in the updater;
- `windows-sign`'s `permissions:` gain `actions: read`: SignPath's action
  reads the job's details and the artifact with the job's token. While
  signing is off the job does not get it (`check-workflows.py` allows
  the signing jobs `contents: read` and `attestations: read` only, and
  changes with it);
- `windows-sign`'s `timeout-minutes` (15 now) becomes longer than the
  wait for SignPath's approval: a job's timeout cannot read the
  workflow's `env`, so it cannot follow `SIGNING`;
- the two points above (the custom actions DLL; the publisher and the
  timestamp in the updater).

Its proof is a trial run: `windows-verify` runs
`release-verify-authenticode.ps1` for the first time there (it has no
signed MSI to check before), and the trial's installer is the first one
signed.

## What check-workflows.py enforces

Beyond what it checks now (pinned actions, no stored credentials, a
top-level `permissions:`, no `pull_request_target`, nothing interpolated
into scripts, caches only with `without-caches`, every job needing
`on-main`, the called-workflow permission rule):

- `release.yml` is started only by `workflow_dispatch`, and its top-level
  `permissions:` write nothing.
- `on-main` checks the `commit` and `version` inputs and the ancestry, and
  is the only job that decides the mode.
- In `release.yml`, `environment:` appears in the jobs `windows-sign` and
  `macos-sign` only, as the literal `release`. Each of them has an `if:`
  with the term `needs.on-main.outputs.signs == 'true'` (a trial or a
  release, never a rehearsal), joined with `&&` only. `windows.yml` and
  `macos.yml` name no environment and no secret. (`pages.yml`'s
  `github-pages` environment is the site's own.)
- A secret appears only in those two jobs, by name (`secrets.NAME`, never
  all of them at once), only in a step's `env:` (or the SignPath action's
  `api-token`), never in a job's `env:`; nothing in `release.yml` passes
  `secrets: inherit`.
- The two signing jobs build nothing: their `uses:` are only checkout,
  download-artifact, upload-artifact and the SignPath action. Their
  `run:` scripts, and those of the attest and publishing jobs, run only
  what an allowlist names: `set`, `cd`, `printf`, `echo`, `sha256sum`,
  `cmp`, `tr`, and the release scripts by their paths. Nothing is run
  through a variable, `$(…)`, backticks, a here-document or a process
  substitution. The release scripts they run, and the repository's
  scripts those run (of `scripts/` and `packaging/`, by their paths, by
  `$root/…` or by `$here/…`, sourced too), call no build tool (cargo,
  rustup, rustc, `ci-install-rust.sh`, swift, swiftc, xcodebuild, clang,
  cc, make, cmake, dotnet, wix, npm, pip, brew, the repository's build
  and fetch scripts but `build-pkg.sh`, which only packages). They run
  programs by name only: a command that is a variable, or a path to
  anything but the system's programs (`/usr/`, `/bin/`, `/sbin/`,
  `/System/`) and the repository's scripts, is refused, and so is a
  script that cannot be found. That keeps the programs of the downloaded
  files (`.exe`, `Contents/MacOS/`) from being run. Their `permissions:`
  are `contents: read` and `attestations: read`, no more.
- `id-token: write` appears only in the attest jobs, whose steps are
  download-artifact, `actions/attest` and checks without build tools, and
  in the call of `macos.yml`, as today.
- Every repository script an approved, attest or publishing job reaches
  (by the reading above) is a release file: it matches a pattern of
  `critical` in `scripts/release-mode.sh`, so that the approval's marker
  covers it.
- `contents: write` appears only in `windows-publish` and `macos-attach`.
  They need a signing job and run only in a release (`mode == 'release'`),
  and they build nothing either.
- No Windows job needs a macOS job, directly or through others.
- The stand-in jobs run only in a rehearsal, hold no secret and no
  environment, and call the same signing scripts as the real jobs.
- The check reads what it checks: a job's key may be quoted (and is
  refused if it cannot be read, as with an anchor); an expression is
  read whole, also over several lines; `secrets['X']` counts as a secret;
  and a condition such as the one on `head_repository` counts only in the
  condition itself, not in a comment.

Self-tests with a small example of each mistake, as for the rules now.
It stays a lint: [What remains](#what-guards-a-release).

## The owner's one-time steps, in order

On the owner's own machine, signed in to GitHub with `gh` as the
repository's administrator. Nothing below goes into the repository except
public keys, a statement and its signature.

1. **Home's token.** Check that the token Home and the agents use has no
   *Deployments*, *Environments*, *Secrets*, *Variables* or
   *Administration* permission with write access (fine-grained token
   settings). Home checks the first again before each release, as above.
2. **The environment.** The repository → Settings → Environments → New
   environment `release`:
   - **Required reviewers**: the owner;
   - **Prevent self-review**: off, because Home starts the runs with the
     owner's account, and on it would lock the owner out of their own
     approval;
   - **Allow administrators to bypass configured protection rules**: off;
   - **Deployment branches and tags**: *Selected branches and tags*:
     branch `main`, tag `v*`.
3. **The tag rulesets**, in this order, so that creating a tag is never
   unrestricted in between:
   - new tag ruleset `Release tag creation`: **Active**; target `v*`;
     **Restrict creations** only; bypass: *Repository admin* and **Deploy
     keys**;
   - then edit `Release tags`: untick **Restrict creations**; keep
     **Restrict updates**, **Restrict deletions**, **Block force
     pushes**; bypass stays *Repository admin* alone. The tag key can then
     create a `v*` tag, but never move or delete one.
4. **The tag key.**
   ```
   ssh-keygen -t ed25519 -N "" -C "tsubame release tags" -f tag-key
   gh repo deploy-key add tag-key.pub --allow-write --title "release tags"
   gh secret set --env release RELEASE_TAG_KEY < tag-key
   ```
   Then delete both files. Check that it is the only deploy key that may
   write, since the creation bypass covers every deploy key, and that no
   other ruleset lets deploy keys pass ([release.md](release.md#the-owners-one-time-steps-in-order)
   has the commands). Again whenever a deploy key is added.
5. **The CI key for the update manifest.**
   ```
   ssh-keygen -t rsa -b 4096 -N "" -C "tsubame-update-ci" -f ci-key
   gh secret set --env release UPDATE_CI_KEY < ci-key
   ```
   Delete `ci-key` (the private half). Keep `ci-key.pub` for the next step.
6. **The statement**, with the main key in the password manager's agent, in
   a clone at `main`: `scripts\sign-ci-key.ps1 -Key ci-key.pub` (or
   `scripts/sign-ci-key.sh ci-key.pub`). Approve the signature in the
   password manager. Hand the two files it writes to Home, which commits
   them. They are public.
7. **Apple**:
   - the Developer ID identities, exported from Keychain Access each with
     its private key, either as one `.p12` with both (Export 2 items:
     `APPLE_DEVELOPER_ID_P12`, `APPLE_DEVELOPER_ID_PASSWORD`) or as one
     `.p12` for each (the Application one as above, the Installer one in
     `APPLE_DEVELOPER_ID_INSTALLER_P12` and
     `APPLE_DEVELOPER_ID_INSTALLER_PASSWORD`; both or neither). The
     commands for a Mac, PowerShell and Git Bash, and a check that a
     `.p12` holds its private key, are in
     [release.md](release.md#the-owners-one-time-steps-in-order), step 8.
     Then delete the `.p12` files;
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
     ([release.md](release.md#macos)).
8. **Release immutability** stays off: Settings → General → Releases.
9. **Later, SignPath.** Apply to SignPath Foundation once the conditions
   above are met. When it approves: create the project in SignPath with the
   repository's artifact configuration, a release-signing policy with the
   owner as approver, origin verification for GitHub and GitHub-hosted
   runners only; then a CI user's token:
   `gh secret set --env release SIGNPATH_API_TOKEN`; and the repository
   variables `SIGNPATH_ORGANIZATION_ID`, `SIGNPATH_PROJECT_SLUG`,
   `SIGNPATH_POLICY_SLUG` and `PUBLISHER_NAME`. Then the pull request
   that switches signing on.

The old steps no longer needed for each release: signing the manifest
(except owner-signed releases), signing and notarizing on the Mac, writing
notes on the draft, publishing it.

## Each release, afterwards

1. Home: the version pull request (`Cargo.toml`, the notes file), merged.
2. Home: `gh workflow run release.yml --ref main -f version=<v> -f
   commit=<its merge commit> -f publish=true`.
3. The owner: on the phone, the notification → **Review deployments** →
   `release` → **Approve and deploy**. Once Authenticode is on, also the
   signing request in SignPath. A second tap if the macOS part reaches its
   gate later.
4. Home: the site's pull request once Windows is published; a `part=macos`
   run if the Mac part did not make it.

## Progress

In the order of [The order of releases](#the-order-of-releases):

1. **The updater** (this step): `tsubame-update-2.json`, the statement and
   its rules, `key-serial` in `state.txt`, `verify-release`, the fuzz
   target, the owner's `scripts/sign-ci-key.ps1` and `.sh` (run end to end
   in CI with keys made there), and the current workflow and signing
   scripts writing and signing the manifest under both names, so that a
   release made before the workflow changes is a bridge release. The
   signing scripts' provenance of a run started on `main` moves to the
   workflow step, where such runs begin.
2. **The release workflow, Windows** (the first workflow pull request):
   the dispatch-only `release.yml` with the modes, the jobs of
   [The jobs](#the-jobs) for Windows, the tag made by the tag key, the
   notes file, owner-signed drafts with the macOS files added to them,
   the stand-in keys of a rehearsal, the rules of
   [What check-workflows.py enforces](#what-check-workflowspy-enforces)
   with their self-tests, the Azure steps taken out, the owner's signing
   scripts accepting provenance of a run on `main` and leaving the frozen
   bridge manifest alone, and [release.md](release.md) rewritten. Its
   proof is a rehearsal on its branch. After a security review of both
   pull requests: a trial's manifest says `tsubame-trial`, which every
   updater refuses; `on-main` marks a run when release files changed
   since the last release; `check-workflows.py` keeps the privileged jobs
   to an allowlist and reads quoted job keys and expressions over several
   lines; and the updater remembers the statement on every check.
   Both pull requests merged on 2026-12-18.
3. **The owner's signing scripts tried in CI**: `sign-update-manifest.ps1`
   (Windows PowerShell and PowerShell 7) and `.sh`, after the bridge
   release, before it and on a trial's draft, against a stand-in for `gh`
   ([release.md](release.md#owner-signed-releases), "Tried in CI").
4. **The macOS part signed in CI** (two pull requests).
   - First, the signing as one script for CI and the owner
     (`release-sign-macos.sh`). It runs no program that was built: which
     team a bundle was built for is read from its programs' files. CI
     signs the release files every night with self-signed stand-in
     identities.
   - Then the jobs: `macos-sign` behind its own approval, its rehearsal
     stand-in, `macos-try`, `macos-attest-signed`, and `macos-attach`
     adding the signed files to the release, published or a draft, with
     `SHA256SUMS-macos`. While the Mac files are to follow, the notes say
     so, and the summaries say that a second approval will come. The
     release files now include the macOS scripts `macos-sign` reaches,
     and `check-workflows.py` checks that. `sign-macos.sh` is the
     fallback, from a run's artifact.

   Their proof is a rehearsal on the branch. Notarizing, stapling,
   Gatekeeper and `macos-try` need the owner's Apple credentials, so a
   trial on `main` proves them. Both pull requests merged on 2026-12-18.
5. **SignPath's steps, prepared and off**: version information in every
   program and DLL and in the custom actions, checked on Windows;
   `packaging/windows/signpath.xml`; the steps of
   [Authenticode through SignPath](#authenticode-through-signpath-prepared-off),
   skipped while `SIGNING` is `"off"`; the list of what switching on
   changes.
6. **The statement** (step 4 of
   [The order of releases](#the-order-of-releases)): serial 1, signed by
   the owner's main key on 2026-12-18, in `packaging/update/ci-key.json`
   and `.sig`, with `CI_KEY_SERIAL_FLOOR` 1 in `keys.rs`.
7. **A trial on `main`** (step 5), of the Windows part only
   (`part=windows`): run
   [50250535951](https://github.com/tattsun/tsubame/actions/runs/50250535951)
   on 2026-12-18, version 0.5.0. The CI key in the `release` environment
   is the one the statement names: it signed the trial's manifest, and
   `windows-verify` (the release's own updater, `verify-release --trial`)
   accepted that signature and the statement, and refused the trial's
   manifest as a release's. The Mac part with the real credentials
   (notarizing, stapling, `macos-try`, `macos-attach`) had not run yet.
   Its first trial, run
   [50365879681](https://github.com/tattsun/tsubame/actions/runs/50365879681)
   on 2026-12-19 (version 0.5.1, `part=macos`), signed, notarized and
   stapled both packages, and Gatekeeper accepted them and the installed
   bundle. `macos-try` failed on both runners in the typing test: its
   checks expected the test dictionary's candidates (a release has
   Mozc's), and the host's first answer, late because of the Developer ID
   checks, lost the first keys typed in TextEdit on macOS 15
   ([macos-frontend.md](macos-frontend.md#how-the-input-method-reaches-the-host)).
   Both are fixed, and `macos.yml` now types through a package with
   Mozc's dictionary installed as a release's is, and makes the host's
   answer late in any build. `macos-attach` has not run yet.
8. **The bridge release** (step 6): v0.5.0, Windows only, from run
   [50254763371](https://github.com/tattsun/tsubame/actions/runs/50254763371).
   The owner signed its manifest with the main key, under both names, and
   it was published on 2026-12-18.
9. **`packaging/update/bridge.txt`** (step 7): the SHA-256 of v0.5.0's
   `tsubame-update.json` and `.sig`, as published.
10. Next: the first CI-signed release (step 8).

## What changes elsewhere, when this is built

- [release.md](release.md): rewritten from this document as built; the
  by-hand path kept for owner-signed releases.
- [updater.md](updater.md): the new files, the statement, the CI key,
  revocation, and "Where the manifest key lives" with the owner's decision
  of 2026-12-17.
- [macos-frontend.md](macos-frontend.md) and
  [macos-installer.md](macos-installer.md): signing and notarizing in CI;
  the release bundle tried on CI.
- [ci.md](ci.md) and [supply-chain.md](supply-chain.md): the release
  workflow's jobs and its actions.
- `scripts/sign-macos.sh` stays as the fallback for a Mac part that CI
  cannot finish, attaching to the published release instead of a draft.
