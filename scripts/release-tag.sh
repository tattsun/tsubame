#!/bin/bash
# Makes a release's tag on GitHub with the tag key: release.yml's
# windows-sign job, after the approval of the `release` environment
# (docs/release-ci.md).
#
#     scripts/release-tag.sh v<a.b.c> <commit>
#
# The environment: RELEASE_TAG_KEY, the private half of the repository's
# deploy key "release tags", which the tag ruleset lets create a `v*` tag
# and never move or delete one. It goes into an ssh-agent started here,
# never onto the disk. GitHub's host keys are the ones pinned in
# packaging/github-known-hosts. A tag of that name on another commit
# stops it; on this commit there is nothing to do.

set -euo pipefail
fail() { echo "::error::$*"; exit 1; }
[ $# -eq 2 ] || { echo "usage: $0 v<a.b.c> <commit>" >&2; exit 2; }
tag=$1 commit=$2
[[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "$tag is not a release's tag"
[[ "$commit" =~ ^[0-9a-f]{40}$ ]] || fail "$commit is not a commit"
root=$(cd "$(dirname "$0")/.." && pwd)
repository=${GITHUB_REPOSITORY:-tattsun/tsubame}

peeled() {
    git ls-remote --tags "https://github.com/$repository.git" "refs/tags/$tag" "refs/tags/$tag^{}" |
        awk -v ref="refs/tags/$tag" '$2 == ref "^{}" { p = $1 } $2 == ref { c = $1 } END { print (p ? p : c) }'
}
existing=$(peeled)
if [ -n "$existing" ]; then
    [ "$existing" = "$commit" ] || fail "the tag $tag exists on $existing, not on $commit"
    echo "the tag $tag is on $commit already"
    exit 0
fi

[ -n "${RELEASE_TAG_KEY:-}" ] || fail "RELEASE_TAG_KEY is empty: the release environment needs the tag key (docs/release-ci.md, Repository settings)"
eval "$(ssh-agent -s)" > /dev/null
trap 'ssh-agent -k > /dev/null || true' EXIT
printf '%s\n' "$RELEASE_TAG_KEY" | ssh-add -q - 2> /dev/null || fail "RELEASE_TAG_KEY is not a private key ssh-add reads"
unset RELEASE_TAG_KEY
export GIT_SSH_COMMAND="ssh -F /dev/null -o UserKnownHostsFile=$root/packaging/github-known-hosts -o StrictHostKeyChecking=yes -o BatchMode=yes"
git -C "$root" push "git@github.com:$repository.git" "$commit:refs/tags/$tag"
[ "$(peeled)" = "$commit" ] || fail "the tag $tag is not on $commit after the push"
echo "made the tag $tag on $commit"
