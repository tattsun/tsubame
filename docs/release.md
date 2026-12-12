# Releases (Windows)

[`release.yml`](../.github/workflows/release.yml) builds a release: the
installer with the language model, `SHA256SUMS`, a software bill of
materials, build provenance, and the manifest the updater reads. The owner
signs that manifest by hand and publishes the release
([Publishing a release](#publishing-a-release)). No release has been made
yet.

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
   `scripts/check-workflows.py` fails CI if the job that runs `windows.yml`
   does not need it or if its check is taken out. It cannot stop someone
   who may push to `main` or move a tag; who may create, move or delete a
   `v*` tag is a ruleset's to say
   ([Protecting the release tags](#protecting-the-release-tags)).
1. **`windows.yml`, whole**, on the same commit: build, the import check,
   the fresh-machine installation, typing through it, the installer's own
   tests, uninstalling. What is released is what passed, except the
   installer's custom actions DLL: the release job builds it again from
   the same commit and source (and checks its imports), and the installer
   built around it is not installed again before it is released.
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
     read back by the release's own updater; and a check that the
     updater requires Authenticode signatures exactly when the workflow
     signs ([Signing](#signing));
   - `SHA256SUMS` of the installer, the SBOM and the manifest;
   - on a tag, or by hand with `attest=true`: GitHub attestations, the
     build provenance of the installer and the SBOM bound to it;
   - the files as a workflow artifact, kept 14 days.
3. **A tag only**: a *draft* release with those files. The owner signs the
   manifest, reads the draft and publishes it; nothing in the workflow
   publishes, and nothing in it can sign the manifest.

Why attestations are not made on every run by hand: they are signed through
Sigstore and recorded in its public transparency log, permanently, with
the repository, workflow and commit. That is the point for a release, and
noise for a trial run.

**Caches.** A release restores none. `windows.yml` restores four on its
own runs: the llama.cpp source archive (checked against its SHA-256 again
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
worked around. **Until the owner sets it, it is not set.** The steps, in
GitHub's web interface, as someone who administers the repository:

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

- `gh`, signed in (`gh auth login`) with access to the repository.
- OpenSSH 8.1 or later (`ssh -V` says the version). Windows 11 has it
  (`C:\Windows\System32\OpenSSH\ssh-keygen.exe`); so has macOS.
- The password manager's SSH agent, on, with the signing key in it.
  - Windows: Windows' own `ssh-keygen` talks to the agent through the pipe
    `\\.\pipe\openssh-ssh-agent`. If Windows' "OpenSSH Authentication
    Agent" service runs, stop it and set it to disabled, so that the pipe
    is the password manager's.
  - macOS and Linux: `SSH_AUTH_SOCK` points at the password manager's
    agent.
- A clone of this repository. The script reads the public keys from it.

**For each release:**

1. Make the tag on a commit of `main` and push it:
   `git tag v0.1.0 <commit>`, then `git push origin v0.1.0`. Wait until the
   release workflow has finished. It makes a draft release.
2. Check out the tag (`git checkout v0.1.0`) and run, in the clone:
   - Windows (PowerShell):
     `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\sign-update-manifest.ps1 -Tag v0.1.0`
   - macOS or Linux: `scripts/sign-update-manifest.sh v0.1.0`

   The script downloads the draft's manifest, installers and
   `SHA256SUMS`, and checks them: the release is a draft; the manifest is
   for this version; each installer has the manifest's name, size and
   SHA-256 and is in `SHA256SUMS`; GitHub's provenance of each installer
   verifies (built by this repository's release workflow for this tag,
   as in [Checking a release](#checking-a-release)); the manifest
   names this clone's keys. It shows the manifest, and asks the agent to
   sign it (`ssh-keygen -Y sign -n tsubame-update`). **The password
   manager asks for approval: approve only a signature you started just
   now.** Then the script verifies the signature and uploads
   `tsubame-update.json.sig` to the draft. At the first problem it stops,
   says why, and uploads nothing.
3. Open the draft on GitHub. It has `tsubame-<version>-x64.msi`,
   `tsubame-<version>-x64.cdx.json`, `SHA256SUMS`, `tsubame-update.json`
   and `tsubame-update.json.sig`. Write the release notes.
4. Publish it as an ordinary release, marked *latest*. **Not as a
   pre-release**: the updater asks GitHub for the latest release, and
   GitHub never counts a pre-release as the latest.
5. Check it from a computer with an earlier version installed and updates
   on: *Check now* in the settings (*Updates*), or
   `"C:\Program Files\tsubame\tsubame-update.exe" check` in an
   administrator's terminal. It names the new version.

Good to know:

- The script never signs anything but the draft's `tsubame-update.json`,
  and the private key never leaves the password manager: `ssh-keygen` gets
  the public key and the agent signs.
- A release with a mistake is not taken back by deleting it: updaters that
  installed it keep it, and they never install an older version. Publish
  a fixed version with a higher number.
- A release that changes keys is signed with the spare key (`-Spare`,
  `--spare`; [updater.md](updater.md#replacing-keys-from-the-updaters-first-version)).
- Without `tsubame-update.json.sig` the updater offers nothing ("not
  signed (yet)"); a release published unsigned can be signed afterwards
  only by making a new one, because the script signs drafts only.

## Checking a release

```
sha256sum -c SHA256SUMS
gh attestation verify tsubame-<version>-x64.msi --repo tattsun/tsubame \
  --signer-workflow tattsun/tsubame/.github/workflows/release.yml \
  --source-ref refs/tags/v<version>
```

The second shows which workflow run, on which commit, built the file. With
`--repo` alone it would accept any workflow of the repository, and a run
started by hand with `attest=true` (from `main`, or before the second
security review from any branch): the two other options hold it to the
release workflow run for the version's tag.
Once signing is on, Windows shows the publisher when the installer is
opened, and `Get-AuthenticodeSignature tsubame-<version>-x64.msi` checks it.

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

### With Azure Artifact Signing (as designed in)

Microsoft's signing service (formerly Trusted Signing). Decided by the
owner (2026-12-12): the organisation's name may appear in the
certificate, so this is the route, with a *public trust* certificate
profile validated for the organisation (Microsoft accepts organisations in
Japan; individuals only in the United States or Canada). The validated
name is the publisher Windows shows, and the installer's publisher in
Settings > Apps must be the same: it reaches the build from the
repository variable `PUBLISHER_NAME` (the name is not written in the
repository, but the two steps that use it print it at the top of their
logs, which are public: once the variable is set, the name is public, as
it will be in every signed file), and with signing on the workflow refuses
to finish if a signature is not by that name.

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
    in `crates/tsubame-update/src/lib.rs` set to `true`, and the
    updater's build in `windows.yml` given `TSUBAME_PUBLISHER` from
    `PUBLISHER_NAME` when the release workflow runs it. The release
    workflow fails if `SIGNING` and `REQUIRE_AUTHENTICODE` disagree, or if
    the updater was built without the publisher's name. The manifest of a
    signed release says `"authenticode": true`, so updaters of unsigned
    versions check the signature of the first signed installer too.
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
   repository's administrators create, move or delete them. The owner's
   to set: [Protecting the release tags](#protecting-the-release-tags).
6. **The publisher's name in the release steps' logs** (second security
   review, N5). Accepted: it stays a variable, printed once it is set; it
   is public in every signed file.
