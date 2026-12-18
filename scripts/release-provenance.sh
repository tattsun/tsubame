#!/bin/bash
# GitHub's provenance of files a build job of this run made: made by
# release.yml as it is at this commit, from this commit and ref, on
# GitHub's own runners, and in this run (the certificate's run address).
# For the signing jobs of release.yml, before they sign anything.
#
#     scripts/release-provenance.sh <file>...
#
# The environment: GH_TOKEN (attestations: read), and GitHub's
# GITHUB_REPOSITORY, GITHUB_SHA, GITHUB_REF, GITHUB_RUN_ID.

set -euo pipefail
fail() { echo "::error::$*"; exit 1; }
: "${GITHUB_REPOSITORY:?}" "${GITHUB_SHA:?}" "${GITHUB_REF:?}" "${GITHUB_RUN_ID:?}"
[ $# -gt 0 ] || { echo "usage: $0 <file>..." >&2; exit 2; }
for file in "$@"; do
    result=$(gh attestation verify "$file" --repo "$GITHUB_REPOSITORY" \
        --signer-workflow "$GITHUB_REPOSITORY/.github/workflows/release.yml" \
        --source-ref "$GITHUB_REF" --source-digest "$GITHUB_SHA" --signer-digest "$GITHUB_SHA" \
        --deny-self-hosted-runners --format json) ||
        fail "$(basename "$file") was not made by release.yml from $GITHUB_SHA ($GITHUB_REF)"
    # Every attestation that verified, of this run.
    echo "$result" | jq -e --arg run "/actions/runs/$GITHUB_RUN_ID/" \
        'length > 0 and all(.[]; .verificationResult.signature.certificate.runInvocationURI | contains($run))' > /dev/null ||
        fail "$(basename "$file") has provenance from another run than this one ($GITHUB_RUN_ID)"
    echo "ok: $(basename "$file") was made by release.yml from $GITHUB_SHA ($GITHUB_REF) in this run"
done
