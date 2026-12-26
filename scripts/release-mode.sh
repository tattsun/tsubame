#!/bin/bash
# What a run of release.yml may do: its first job, on-main, runs this
# (docs/release-ci.md, "Modes"). Every other job needs on-main and reads
# the mode from its outputs.
#
# The environment: VERSION, COMMIT, PART, PUBLISH, OWNER_SIGNS,
# RELEASE_FILES_CHANGED (the inputs), GH_TOKEN (to ask which release was
# published last), and GitHub's GITHUB_REF, GITHUB_SHA, GITHUB_OUTPUT,
# GITHUB_STEP_SUMMARY. Needs a clone with the whole history and the tags.
#
#   ref           publish  mode
#   main          false    trial: signed after the approval, nothing published
#   main          true     release of a new version (no tag v<version> yet)
#   v<version>    false    trial
#   v<version>    true     release that finishes a version whose tag exists
#   other branch  false    rehearsal: stand-in keys, nothing attested or published
#   other branch  true     stops
#   another tag   any      stops
#
# A trial or a release needs the commit on main. The manifest is left for a
# maintainer to sign by hand (owner-signs) when asked, and whenever the CI
# key may not sign it: keys.rs naming other keys than the release published
# last, or no statement naming a CI key. A trial still signs with the CI key
# when the statement allows it, as a proof, unless owner-signs was asked for.
#
# The release files: those that decide what the approved jobs run and whom
# the updaters trust, the updaters themselves, and what the macOS packages
# run as root and tell Installer (below, `critical`). When one changed since
# the release published last (with none published, every one counts), the
# run must be started with release-files-changed=true, which puts a marker
# in the run's name, shown where the run is approved; and without it when
# none did, so that the marker always means it. The summary lists them, with
# a link to the changes when there is an earlier release
# (docs/release-ci.md, "What guards a release").

set -euo pipefail

fail() { echo "::error::$*"; exit 1; }
: "${VERSION:?}" "${COMMIT:?}" "${PART:?}" "${PUBLISH:?}" "${OWNER_SIGNS:?}" "${RELEASE_FILES_CHANGED:?}"
: "${GITHUB_REF:?}" "${GITHUB_SHA:?}"
out=${GITHUB_OUTPUT:-/dev/stdout}
summary=${GITHUB_STEP_SUMMARY:-/dev/null}

[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "the version $VERSION is not of the form 1.2.3"
[ "$COMMIT" = "$GITHUB_SHA" ] ||
    fail "the commit input is $COMMIT, this run is of $GITHUB_SHA: start it again on the commit you mean"
cargo=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version *= *"\(.*\)"/\1/p' Cargo.toml)
[ "$cargo" = "$VERSION" ] || fail "Cargo.toml has the version $cargo, the version input is $VERSION"
case "$PART" in both | windows | macos) ;; *) fail "part is $PART: both, windows or macos" ;; esac
tag="v$VERSION"

case "$GITHUB_REF" in
    refs/heads/main) where=main ;;
    "refs/tags/$tag") where=tag ;;
    refs/tags/*) fail "a run on the tag ${GITHUB_REF#refs/tags/} releases nothing: start it on main or on $tag" ;;
    refs/heads/*) where=branch ;;
    *) fail "a run on $GITHUB_REF releases nothing" ;;
esac
if [ "$where" = branch ]; then
    [ "$PUBLISH" = false ] || fail "a run on a branch other than main publishes nothing: publish=true is refused"
    mode=rehearsal
else
    git fetch --no-tags origin +refs/heads/main:refs/remotes/origin/main
    git merge-base --is-ancestor "$GITHUB_SHA" refs/remotes/origin/main ||
        fail "$GITHUB_SHA ($GITHUB_REF) is not on main: only what is on main is signed or released"
    echo "$GITHUB_SHA ($GITHUB_REF) is on main"
    if [ "$PUBLISH" = true ]; then mode=release; else mode=trial; fi
fi

# The tag on GitHub, peeled to its commit.
tagged=$(git ls-remote --tags origin "refs/tags/$tag" "refs/tags/$tag^{}" |
    awk -v ref="refs/tags/$tag" '$2 == ref "^{}" { peeled = $1 } $2 == ref { plain = $1 } END { print (peeled ? peeled : plain) }')
tag_exists=false
if [ -n "$tagged" ]; then
    tag_exists=true
    [ "$tagged" = "$GITHUB_SHA" ] || [ "$mode" = rehearsal ] ||
        fail "the tag $tag is on $tagged, not on $GITHUB_SHA"
fi
if [ "$mode" = release ]; then
    if [ "$where" = main ]; then
        [ "$tag_exists" = false ] ||
            fail "$tag exists already: to finish that version, start the run on the tag (--ref $tag)"
        [ "$PART" != macos ] || fail "the macOS part alone is added to a version that exists: start it on the tag"
    fi
    if [ "$PART" != macos ]; then
        notes="packaging/release-notes/$VERSION.md"
        [ -s "$notes" ] || fail "no release notes for $VERSION ($notes): the version's pull request adds them"
    fi
fi

# The release published last (none only if GitHub says so).
latest=
if ! latest_tag=$(gh release view --json tagName --jq .tagName 2> latest.err); then
    grep -qi 'not found' latest.err || fail "GitHub did not say which release was published last: $(cat latest.err)"
    latest_tag=
fi
rm -f latest.err
# A release of data that is not a pre-release can become the latest: the
# updaters would look for their files there.
[[ -z "$latest_tag" || "$latest_tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] ||
    fail "the release published last is $latest_tag, not a version of tsubame: a release of data must be a pre-release"
[ -z "$latest_tag" ] || latest=${latest_tag#v}

# The release files changed since the release published last (all of them
# when none is). Every repository script an approved job runs, and those
# they run, is one. The macOS ones sign with the entitlements files, also
# listed. So is what a user's computer relies on when it updates: the
# updaters' crates, whole (tsubame-update holds the checks of both systems,
# tsubame-update-macos the macOS program, in Rust and Swift), and what
# the macOS packages are made of besides the bundle: the scripts they run
# as root, what Installer is told to do and what it shows.
# scripts/check-workflows.py checks both against this list.
critical() {
    case "$1" in
        .github/workflows/* | scripts/release-* | scripts/check-workflows.py | scripts/sign-* | \
            packaging/update/* | packaging/github-known-hosts | \
            crates/tsubame-update/* | crates/tsubame-update-macos/* | packaging/macos/pkg/* | \
            packaging/macos/sign-programs.sh | packaging/macos/check-release.sh | packaging/macos/ids.sh | \
            packaging/macos/build-pkg.sh | packaging/macos/agent-plist.sh | packaging/macos/compare-pkg.py | \
            packaging/macos/check-entitlements.py | packaging/macos/*.entitlements) return 0 ;;
    esac
    return 1
}
if [ -n "$latest_tag" ]; then
    git rev-parse --verify --quiet "refs/tags/$latest_tag^{commit}" > /dev/null || fail "this clone has no tag $latest_tag"
    git diff --no-renames --name-only "refs/tags/$latest_tag" "$GITHUB_SHA" > changed.txt
    listed="Release files changed since $latest_tag"
else
    git ls-tree -r --name-only "$GITHUB_SHA" > changed.txt
    listed="Release files (all of them; no release is published yet)"
fi
changed=()
while IFS= read -r file; do
    if critical "$file"; then changed+=("$file"); fi
done < changed.txt
rm -f changed.txt
files_changed=false
[ "${#changed[@]}" -eq 0 ] || files_changed=true
if [ "$files_changed" = true ] && [ "$RELEASE_FILES_CHANGED" != true ]; then
    printf '  %s\n' "${changed[@]}"
    fail "$listed: ${#changed[@]}, listed above. Start the run again with -f release-files-changed=true, so that the approval shows it"
fi
if [ "$files_changed" = false ] && [ "$RELEASE_FILES_CHANGED" = true ]; then
    fail "no release file changed since $latest_tag: start the run again without release-files-changed, so that the marker keeps its meaning"
fi

# Whether the CI key may sign: why not, if not.
keys() { git show "$1:crates/tsubame-update/src/keys.rs" | grep -E '^pub const (SIGNING|SPARE)(_FINGERPRINT)?: '; }
statement=packaging/update/ci-key.json
named=
[ -f "$statement" ] && named=$(sed -n 's/^  "key": "\(.*\)",$/\1/p' "$statement")
why=
if [ ! -f "$statement" ]; then
    why="no statement names a CI key ($statement)"
elif [ -z "$named" ]; then
    why="the statement names no CI key (revoked)"
fi
ci_signs=true
[ -z "$why" ] || ci_signs=false
[ "$mode" != rehearsal ] || ci_signs=true
if [ -z "$why" ] && [ -n "$latest_tag" ]; then
    git rev-parse --verify --quiet "refs/tags/$latest_tag^{commit}" > /dev/null || fail "this clone has no tag $latest_tag"
    [ "$(keys "refs/tags/$latest_tag")" = "$(keys "$GITHUB_SHA")" ] ||
        why="keys.rs names other keys than $latest_tag, the release published last: a change of keys is signed by hand"
fi
owner_signs=false
if [ "$OWNER_SIGNS" = true ]; then
    owner_signs=true
    why="asked for (owner-signs)"
elif [ -n "$why" ]; then
    owner_signs=true
fi
# The CI key signs nothing of a release that is signed by hand. A trial
# signs with it whenever it can, as a proof, unless owner-signs was asked for.
[ "$mode" != release ] || [ "$owner_signs" = false ] || ci_signs=false
[ "$mode" != trial ] || [ "$OWNER_SIGNS" = false ] || ci_signs=false

windows=false macos=false
case "$PART" in both) windows=true macos=true ;; windows) windows=true ;; macos) macos=true ;; esac
signs=false
[ "$mode" = rehearsal ] || signs=true
signing=$(sed -n 's/^  SIGNING: "\([a-z0-9-]*\)"$/\1/p' .github/workflows/release.yml)
[ -n "$signing" ] || fail "release.yml has no SIGNING"

{
    echo "mode=$mode"
    echo "signs=$signs"
    echo "version=$VERSION"
    echo "tag=$tag"
    echo "tag-exists=$tag_exists"
    echo "windows=$windows"
    echo "macos=$macos"
    echo "ci-signs=$ci_signs"
    echo "owner-signs=$owner_signs"
    echo "latest=$latest"
    echo "signing=$signing"
    echo "release-files-changed=$files_changed"
} >> "$out"

case "$mode" in
    rehearsal) what="a rehearsal: stand-in keys, nothing attested, signed with a real key or published" ;;
    trial) what="a trial: signed with the real credentials after the approval, nothing published" ;;
    release) what="a release of $tag" ;;
esac
{
    echo "### tsubame $VERSION: $what"
    echo
    echo "| | |"
    echo "|---|---|"
    echo "| Commit | \`$GITHUB_SHA\` ($GITHUB_REF) |"
    echo "| Parts | Windows: $windows, macOS: $macos |"
    echo "| The tag $tag | $([ "$tag_exists" = true ] && echo "exists" || echo "not yet") |"
    echo "| The release published last | ${latest_tag:-none} |"
    if [ "$owner_signs" = true ]; then
        echo "| The update manifest | a release's would be signed by hand: $why |"
    else
        echo "| The update manifest | signed by the CI key $named |"
    fi
    echo "| The CI key signs in this run | $ci_signs |"
    echo "| Authenticode | $signing |"
    if [ "$signs" = false ]; then
        echo "| Approvals | none: nothing here is signed with a real credential |"
    elif [ "$PART" = both ]; then
        echo "| Approvals | one, for both parts: \`ask-together\` waits until both are ready, and a part that failed is not waited for |"
    else
        echo "| Approvals | one, when the part is ready |"
    fi
    echo "| $listed | ${#changed[@]} |"
    if [ "$files_changed" = true ]; then
        echo
        echo "### $listed: read them before approving"
        echo
        echo "These decide what the approved jobs run and whom the updaters trust."
        [ -z "$latest_tag" ] || echo "The changes: https://github.com/${GITHUB_REPOSITORY:-tattsun/tsubame}/compare/$latest_tag...$GITHUB_SHA"
        echo
        printf -- '- `%s`\n' "${changed[@]}"
    fi
} >> "$summary"
if [ "$files_changed" = true ]; then
    echo "::warning title=$listed::${#changed[@]} files that decide what the approved jobs run and whom the updaters trust: the run's summary lists them. Read them before approving."
fi
echo "mode $mode; windows $windows, macos $macos; tag $tag exists: $tag_exists; CI key signs: $ci_signs; signed by hand: $owner_signs${why:+ ($why)}"
