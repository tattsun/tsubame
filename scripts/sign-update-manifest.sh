#!/bin/sh
# Signs the update manifest of a draft release, by hand, on the owner's own
# machine: the same as sign-update-manifest.ps1, for macOS and Linux
# (docs/release.md, "Owner-signed releases").
#
#     scripts/sign-update-manifest.sh [--spare] [--key-from <ref>] [--force] v0.1.0
#     scripts/sign-update-manifest.sh --check-workflow <release.yml>
#
#     --spare             sign with the spare key instead of the signing key
#                         (only for a release that changes keys)
#     --key-from <ref>    take the key to sign with from keys.rs at this ref
#                         of your clone, instead of at the release published
#                         last (the keys the installed updaters trust)
#     --force             replace a signature the draft has already
#     --check-workflow    only read SIGNING and MINIMUM_VERSION from a
#                         release workflow and say what they mean (CI)
#
# Run it in your own clone, with the tag you reviewed checked out
# (git checkout v0.1.0): what it signs must have been built from that
# commit. Needs git, gh (signed in, with access to the repository; one
# whose `gh attestation verify` has --source-digest), ssh-keygen of
# OpenSSH 8.1 or later, python3 (to read the manifest), and the SSH agent
# that holds the key (SSH_AUTH_SOCK; the password manager's, which asks
# before every use). The private key never passes through here.
#
# Stops at the first problem; the checks are those of the .ps1, in the
# same order (see there).

set -eu

repository=tattsun/tsubame
namespace=tsubame-update
key=SIGNING
key_from=
force=
usage() { echo "usage: $0 [--spare] [--key-from <ref>] [--force] v1.2.3 | --check-workflow <release.yml>" >&2; exit 2; }
fail() { echo "error: $*" >&2; exit 1; }

# SIGNING and MINIMUM_VERSION of a release workflow ($1; $2 says which):
# the Authenticode check is on whenever signing is not off.
read_workflow() {
    signing_mode=$(sed -n -E 's/^  SIGNING: "([a-z0-9-]+)"$/\1/p' "$1")
    minimum=$(sed -n -E 's/^  MINIMUM_VERSION: "([0-9.]+)"$/\1/p' "$1")
    [ -n "$signing_mode" ] && [ -n "$minimum" ] || fail "release.yml $2 has no SIGNING or MINIMUM_VERSION"
    case "$signing_mode" in
        off) authenticode=false ;;
        signpath) authenticode=true ;;
        *) fail "release.yml $2 has SIGNING \"$signing_mode\", which this script does not know (off, signpath)" ;;
    esac
}

if [ $# -eq 2 ] && [ "$1" = --check-workflow ]; then
    read_workflow "$2" "($2)"
    echo "signing $signing_mode, authenticode $authenticode, minimum version $minimum"
    exit 0
fi
while [ $# -gt 1 ]; do
    case "$1" in
        --spare) key=SPARE ;;
        --force) force=1 ;;
        --key-from) [ $# -gt 2 ] || usage; key_from=$2; shift ;;
        *) echo "error: unknown option $1" >&2; exit 2 ;;
    esac
    shift
done
[ $# -eq 1 ] || usage
tag=$1
case "$tag" in
    v[0-9]*.[0-9]*.[0-9]*) version=${tag#v} ;;
    *) echo "error: $tag is not a tag of the form v1.2.3" >&2; exit 2 ;;
esac
here=$(cd "$(dirname "$0")" && pwd)

# 0. This clone: the tag's commit, checked out. The tag is read here, not
# on GitHub, and everything below must come from this commit.
root=$(git -C "$here" rev-parse --show-toplevel)
commit=$(git -C "$root" rev-parse --verify --quiet "refs/tags/$tag^{commit}") ||
    fail "this clone has no tag $tag (fetch it, or tag the commit you reviewed)"
head=$(git -C "$root" rev-parse --verify HEAD)
[ "$head" = "$commit" ] || fail "HEAD is $head, the tag $tag is $commit: check the tag out first (git checkout $tag)"
gh attestation verify --help 2>&1 | grep -q -- '--source-digest' ||
    fail "this gh cannot check which commit built a file (no --source-digest): update gh"
work=$(mktemp -d)
git -C "$root" show "$commit:crates/tsubame-update/src/keys.rs" > "$work/keys.rs"
git -C "$root" show "$commit:.github/workflows/release.yml" > "$work/release.yml"
git -C "$root" show "$commit:crates/tsubame-update/src/lib.rs" > "$work/lib.rs"
# The name the updater of this commit reads (lib.rs, MANIFEST_NAME), if
# it is not tsubame-update.json. Then, before the bridge release, the
# draft has the manifest under both names, the same bytes, and the one
# signature goes up under both; after it (packaging/update/bridge.txt at
# this commit), its tsubame-update.json is the bridge release's, signed
# and frozen, and only tsubame-update-2.json is signed here.
second=$(sed -n 's/^pub const MANIFEST_NAME: &str = "\([^"]*\)";$/\1/p' "$work/lib.rs")
case "$second" in
    tsubame-update.json) second= ;;
    '' | tsubame-update-2.json) ;;
    *) fail "lib.rs at $commit names the manifest $second, which this script does not know" ;;
esac
frozen=
if [ -n "$second" ] && git -C "$root" show "$commit:packaging/update/bridge.txt" > "$work/bridge.txt" 2> /dev/null; then
    frozen=1
fi
# A constant of keys.rs: $1, from the copy $2 (default: this commit's).
constant() {
    sed -n "s/^pub const $1: &str = \"\\([^\"]*\\)\";\$/\\1/p" "${2:-$work/keys.rs}" | grep . ||
        fail "no $1 in ${2:-keys.rs at $commit}"
}
read_workflow "$work/release.yml" "at $commit"
echo "the tag $tag is commit $commit (checked out); signing in its release workflow: $signing_mode"

# 1. The draft and its files.
draft=$(gh release view "$tag" -R "$repository" --json isDraft,assets \
    --jq '(.isDraft|tostring) + " " + ([.assets[].name] | join(" "))')
case "$draft" in
    "true "*) ;;
    *) fail "$tag is not a draft: a published release is not signed afterwards" ;;
esac
if [ -n "$frozen" ]; then signs=$second; else signs="tsubame-update.json $second"; fi
for name in tsubame-update.json $second; do
    case " $draft " in *" $name "*) ;; *) fail "the draft $tag has no $name" ;; esac
done
for name in $signs; do
    case " $draft " in
        *" $name.sig "*) [ -n "$force" ] || fail "the draft $tag has a signature already ($name.sig; --force replaces it)" ;;
    esac
done
created=$(gh release view "$tag" -R "$repository" --json createdAt --jq .createdAt)
echo "downloading the draft's files into $work"
if [ -n "$frozen" ]; then
    gh release download "$tag" -R "$repository" -D "$work" -p tsubame-update.json -p tsubame-update.json.sig \
        -p "$second" -p SHA256SUMS -p '*.msi'
    bridge_tag=$(sed -n 's/^tag \(v[0-9.]*\)$/\1/p' "$work/bridge.txt")
    for name in tsubame-update.json tsubame-update.json.sig; do
        want=$(sed -n "s/^sha256 \\([0-9a-f]\\{64\\}\\) $name\$/\\1/p" "$work/bridge.txt")
        [ -n "$want" ] || fail "bridge.txt at $commit has no SHA-256 for $name"
        got=$(python3 -I -c 'import hashlib, sys; print(hashlib.sha256(open(sys.argv[1], "rb").read()).hexdigest())' "$work/$name")
        [ "$got" = "$want" ] || fail "the draft's $name is not the bridge release's ($bridge_tag): SHA-256 $got, bridge.txt $want"
    done
    echo "ok: the draft's tsubame-update.json is the bridge release's ($bridge_tag), as bridge.txt pins it: it stays as it is"
    manifest="$work/$second"
elif [ -n "$second" ]; then
    gh release download "$tag" -R "$repository" -D "$work" -p tsubame-update.json -p "$second" -p SHA256SUMS -p '*.msi'
    cmp -s "$work/tsubame-update.json" "$work/$second" ||
        fail "the draft's $second is not the same bytes as its tsubame-update.json"
    manifest="$work/tsubame-update.json"
else
    gh release download "$tag" -R "$repository" -D "$work" -p tsubame-update.json -p SHA256SUMS -p '*.msi'
    manifest="$work/tsubame-update.json"
fi
# The release published last (none only if GitHub says so: its keys sign
# below) and its manifest, if it has one: tsubame-update-2.json when it
# has that, since its tsubame-update.json may be the bridge release's,
# frozen (docs/release-ci.md).
published=none
if ! latest=$(gh release view -R "$repository" --json tagName --jq .tagName 2> "$work/latest.err"); then
    grep -qi 'not found' "$work/latest.err" ||
        fail "GitHub did not say which release was published last: $(cat "$work/latest.err")"
    latest=
fi
if [ -n "$latest" ]; then
    mkdir "$work/published"
    assets=$(gh release view "$latest" -R "$repository" --json assets --jq '[.assets[].name] | join(" ")')
    for name in tsubame-update-2.json tsubame-update.json; do
        case " $assets " in
            *" $name "*)
                gh release download "$latest" -R "$repository" -D "$work/published" -p "$name" ||
                    fail "could not download the manifest of $latest, the release published last"
                published="$work/published/$name"
                break ;;
        esac
    done
fi

# 2. The manifest against the draft's files (names, sizes, SHA-256,
# SHA256SUMS) and against this commit (keys, minimum version,
# Authenticode), and its sequence number against the draft's date and the
# published manifest's.
signing=$(constant SIGNING_FINGERPRINT)
spare=$(constant SPARE_FINGERPRINT)
installers=$(python3 -I - "$manifest" "$version" "$tag" "$repository" "$work" "$signing" "$spare" \
    "$signing_mode" "$authenticode" "$minimum" "$created" "$published" <<'EOF'
import datetime, hashlib, json, os, re, sys, time
path, version, tag, repository, work, signing, spare, signing_mode, authenticode, minimum, created, published = sys.argv[1:]
signed = authenticode == "true"
def fail(message):
    sys.exit("error: " + message)
with open(path, "rb") as file:
    manifest = json.loads(file.read().decode("utf-8"))
if manifest.get("format") != 1 or manifest.get("product") != "tsubame":
    fail("the manifest is not a tsubame manifest of format 1")
if manifest.get("version") != version:
    fail(f"the manifest is for {manifest.get('version')}, the tag for {version}")
if manifest.get("keys") != {"signing": signing, "spare": spare}:
    fail(f"the manifest names the keys {manifest.get('keys')}, this commit {signing} and {spare}")
if manifest.get("minimum_version") != minimum:
    fail(f"the manifest's minimum version is {manifest.get('minimum_version')}, the release workflow's {minimum}")
if manifest.get("authenticode") is not signed:
    fail(f"the manifest's authenticode is {manifest.get('authenticode')}, but signing is {signing_mode} at this commit")
publisher = manifest.get("publisher")
if not isinstance(publisher, str) or (publisher != "") != signed:
    fail(f"the manifest's publisher is {publisher!r}: a name exactly when signing is on")
sequence = manifest.get("sequence")
start = datetime.datetime.fromisoformat(created.replace("Z", "+00:00")).timestamp() - 24 * 60 * 60
now = time.time()
if type(sequence) is not int or not start <= sequence <= now + 300:
    fail(f"the manifest's sequence {sequence} is not a time between a day before the draft ({created}) and now")
if published != "none":
    with open(published, "rb") as file:
        before = json.loads(file.read().decode("utf-8")).get("sequence")
    if type(before) is not int or sequence <= before:
        fail(f"the manifest's sequence {sequence} is not above the published manifest's ({before})")
    print(f"ok: sequence {sequence}, above the published manifest's {before}", file=sys.stderr)
else:
    print(f"ok: sequence {sequence} (no published manifest yet)", file=sys.stderr)
if publisher:
    print(f"the manifest names the publisher {publisher!r}: is that the name in the certificate?", file=sys.stderr)
sums = {}
with open(os.path.join(work, "SHA256SUMS")) as file:
    for line in file:
        match = re.match(r"^([0-9a-f]{64}) [ *](.+)$", line.rstrip("\n"))
        if match:
            sums[match[2]] = match[1]
installers = manifest.get("installers") or fail("the manifest names no installer")
for installer in installers:
    name = installer["name"]
    if name != f"tsubame-{version}-{installer['arch']}.msi" or installer["url"] != f"https://github.com/{repository}/releases/download/{tag}/{name}":
        fail(f"the manifest's installer {name} ({installer['url']}) is not named as this release's")
    file = os.path.join(work, name)
    if not os.path.isfile(file):
        fail(f"the draft has no {name}")
    size = os.path.getsize(file)
    digest = hashlib.sha256()
    with open(file, "rb") as data:
        for chunk in iter(lambda: data.read(1 << 20), b""):
            digest.update(chunk)
    sha = digest.hexdigest()
    if size != installer["size"]:
        fail(f"{name} has {size} bytes in the draft, {installer['size']} in the manifest")
    if sha != installer["sha256"]:
        fail(f"{name} has SHA-256 {sha} in the draft, {installer['sha256']} in the manifest")
    if sums.get(name) != sha:
        fail(f"{name} is not in SHA256SUMS with its SHA-256")
    print(name)
EOF
)
# GitHub's provenance: made by this repository's release workflow, as it
# is at this commit, from this commit, on GitHub's runners, in a run on
# this tag or on main (a release started on main makes the tag itself;
# docs/release-ci.md).
provenance() {
    for ref in "refs/tags/$tag" refs/heads/main; do
        gh attestation verify "$1" --repo "$repository" \
            --signer-workflow "$repository/.github/workflows/release.yml" --source-ref "$ref" \
            --source-digest "$commit" --signer-digest "$commit" --deny-self-hosted-runners > /dev/null 2>&1 &&
            return 0
    done
    fail "$(basename "$1") was not made by the release workflow of commit $commit, in a run on $tag or main"
}
for name in $installers; do
    provenance "$work/$name"
    echo "ok: $name matches the manifest and SHA256SUMS, built by the release workflow from $commit"
done
provenance "$manifest"
echo "ok: $(basename "$manifest") was written by the release workflow from $commit"

# 3. The key to sign with: one the installed updaters trust, so from
# keys.rs at the release published last (or at --key-from), not at this
# commit, whose keys may be new. A release that names another spare key
# is signed by the spare they trust (docs/updater.md, "Replacing keys").
if [ -n "$key_from" ]; then
    key_commit=$(git -C "$root" rev-parse --verify --quiet "$key_from^{commit}") ||
        fail "this clone has no $key_from (--key-from)"
    key_source="$key_from ($key_commit)"
elif [ -n "$latest" ]; then
    key_commit=$(git -C "$root" rev-parse --verify --quiet "refs/tags/$latest^{commit}") ||
        fail "this clone has no tag $latest, the release published last: fetch the tags, or name the trusted keys' commit with --key-from"
    key_source="$latest, the release published last ($key_commit)"
else
    key_commit=$commit
    key_source="$tag itself (no release published yet)"
fi
git -C "$root" show "$key_commit:crates/tsubame-update/src/keys.rs" > "$work/trusted.rs"
trusted_signing=$(constant SIGNING_FINGERPRINT "$work/trusted.rs")
trusted_spare=$(constant SPARE_FINGERPRINT "$work/trusted.rs")
if [ "$trusted_spare" != "$spare" ] && [ "$key" != SPARE ]; then
    fail "this release names the spare key $spare, the updaters of $key_source trust $trusted_spare: sign with --spare"
fi
if [ "$trusted_signing" != "$signing" ] || [ "$trusted_spare" != "$spare" ]; then
    echo "this release changes keys: it is signed with a key the updaters of $key_source trust"
fi
fingerprint=$(constant "${key}_FINGERPRINT" "$work/trusted.rs")
constant "$key" "$work/trusted.rs" > "$work/key.pub"
ssh-keygen -l -E sha256 -f "$work/key.pub" | grep -qF " $fingerprint " ||
    fail "the key's fingerprint is not $fingerprint"

# 4. Sign and verify.
echo
echo "the manifest, made from commit $commit ($tag):"
cat "$manifest"
echo "signing with the $(echo "$key" | tr 'A-Z' 'a-z') key $fingerprint, from keys.rs at $key_source; the agent asks for approval"
ssh-keygen -Y sign -n "$namespace" -f "$work/key.pub" "$manifest"
printf '%s %s\n' "$namespace" "$(constant "$key" "$work/trusted.rs")" > "$work/allowed_signers"
ssh-keygen -Y verify -f "$work/allowed_signers" -I "$namespace" -n "$namespace" -s "$manifest.sig" < "$manifest"

# 5. Upload: under both names, if the draft has both (the same bytes);
# only tsubame-update-2.json's after the bridge release.
if [ -n "$frozen" ]; then
    set -- "$manifest.sig"
elif [ -n "$second" ]; then
    cp "$manifest.sig" "$work/$second.sig"
    set -- "$manifest.sig" "$work/$second.sig"
else
    set -- "$manifest.sig"
fi
[ -z "$force" ] || set -- "$@" --clobber
gh release upload "$tag" "$@" -R "$repository"
uploaded=
for name in $signs; do uploaded="${uploaded:+$uploaded and }$name.sig"; done
echo "uploaded $uploaded to the draft $tag."
echo "Next: read the draft once more and publish it as the latest release (docs/release.md)."
rm -rf "$work"
