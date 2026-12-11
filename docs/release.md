# Releases (Windows)

[`release.yml`](../.github/workflows/release.yml) builds a release: the
installer with the language model, `SHA256SUMS`, a software bill of
materials, and build provenance. No release has been made yet.

## How it runs

Started only by a tag `v<version>` (which must match the version in
`Cargo.toml`) or by hand:

```
gh workflow run release.yml --ref <branch or tag>          # files only
gh workflow run release.yml --ref <tag> -f attest=true     # with attestations
```

1. **`windows.yml`, whole**, on the same commit: build, the import check,
   the fresh-machine installation, typing through it, the installer's own
   tests, uninstalling. What is released is what passed.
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
   - `SHA256SUMS` of the installer and the SBOM;
   - on a tag, or by hand with `attest=true`: GitHub attestations, the
     build provenance of the installer and the SBOM bound to it;
   - the files as a workflow artifact, kept 14 days.
3. **A tag only**: a *draft* release with those files. A person reads it and
   publishes it; nothing in the workflow publishes.

Why attestations are not made on every run by hand: they are signed through
Sigstore and recorded in its public transparency log, permanently, with
the repository, workflow and commit. That is the point for a release, and
noise for a trial run.

**Caches.** The release job restores none. `windows.yml`, its first job,
restores four, which a tag's run can read only from `main` (GitHub scopes
caches to the ref and the default branch, so a pull request cannot write
one a release reads): the llama.cpp source archive (checked against its
SHA-256 again after restoring), the llama.cpp build, the dictionary data
(checked file by file again), and the model (used by tests only; the
release fetches its own). The llama.cpp build is the one not checked again.
Building a release without any cache would need a switch in `windows.yml`
for those steps; worth doing before the first release (a decision below).

**Third-party actions** in the workflow, each pinned by commit:
`actions/checkout`, `actions/download-artifact`, `actions/upload-artifact`,
`actions/attest`, and, only with signing on, `azure/login` and
`Azure/artifact-signing-action`.

## Checking a release

```
sha256sum -c SHA256SUMS
gh attestation verify tsubame-<version>-x64.msi --repo tattsun/tsubame
```

The second shows which workflow run, on which commit, built the file.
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

Microsoft's signing service (formerly Trusted Signing). What the owner
would set up:

1. An Azure subscription, an Artifact Signing account and a certificate
   profile of the *public trust* kind. Microsoft validates the identity
   behind it: an organisation (Japan is among the countries it accepts), or
   an individual only in the United States or Canada. The validated name is
   the publisher Windows shows, and **whether the organisation's name may
   appear there is not decided**.
2. An identity for the workflow (an app registration or a user-assigned
   managed identity) with a federated credential for this repository's
   tags (or a GitHub environment, below), and the role *Artifact Signing
   Certificate Profile Signer* on the profile. The sign-in is OIDC: no
   password or key is stored in GitHub.
3. Repository variables (not secrets; none of them grants anything):
   `AZURE_CLIENT_ID`, `AZURE_TENANT_ID`, `AZURE_SUBSCRIPTION_ID`,
   `ARTIFACT_SIGNING_ENDPOINT`, `ARTIFACT_SIGNING_ACCOUNT`,
   `ARTIFACT_SIGNING_PROFILE`.
4. Recommended: a GitHub environment `release` with required reviewers and
   the federated credential bound to it, and `environment: release` on the
   release job, so that signing needs a person's approval in GitHub too.
5. `SIGNING: "azure"`.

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

1. **Who signs, under which name** (above): Azure Artifact Signing as
   designed in, if an organisation can be validated and its name may be
   shown; otherwise another CA, or SignPath Foundation.
2. **A release build without caches.** Recommendation: yes, through a
   switch of `windows.yml` used only by this workflow, before the first
   release.
3. **Attestations on every tag.** Recommendation: yes (as designed).
4. **The `release` environment with required reviewers.** Recommendation:
   yes, at the latest when signing is switched on.
