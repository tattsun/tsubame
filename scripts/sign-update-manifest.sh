#!/bin/sh
# Signs the update manifest of a draft release, by hand, on the owner's own
# machine: the same as sign-update-manifest.ps1, for macOS and Linux
# (docs/release.md, "Signing the update manifest").
#
#     scripts/sign-update-manifest.sh [--spare] [--force] v0.1.0
#
#     --spare   sign with the spare key instead of the signing key (only for
#               a release that changes keys)
#     --force   replace a signature the draft has already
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
force=
while [ $# -gt 1 ]; do
    case "$1" in
        --spare) key=SPARE ;;
        --force) force=1 ;;
        *) echo "error: unknown option $1" >&2; exit 2 ;;
    esac
    shift
done
[ $# -eq 1 ] || { echo "usage: $0 [--spare] [--force] v1.2.3" >&2; exit 2; }
tag=$1
case "$tag" in
    v[0-9]*.[0-9]*.[0-9]*) version=${tag#v} ;;
    *) echo "error: $tag is not a tag of the form v1.2.3" >&2; exit 2 ;;
esac
here=$(cd "$(dirname "$0")" && pwd)
fail() { echo "error: $*" >&2; exit 1; }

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
constant() {
    sed -n "s/^pub const $1: &str = \"\\([^\"]*\\)\";\$/\\1/p" "$work/keys.rs" | grep . || fail "no $1 in keys.rs at $commit"
}
signing_on=$(sed -n -E 's/^  SIGNING: "(on|off)"$/\1/p' "$work/release.yml")
minimum=$(sed -n -E 's/^  MINIMUM_VERSION: "([0-9.]+)"$/\1/p' "$work/release.yml")
[ -n "$signing_on" ] && [ -n "$minimum" ] || fail "release.yml at $commit has no SIGNING or MINIMUM_VERSION"
echo "the tag $tag is commit $commit (checked out); signing in its release workflow: $signing_on"

# 1. The draft and its files.
draft=$(gh release view "$tag" -R "$repository" --json isDraft,assets \
    --jq '(.isDraft|tostring) + " " + ([.assets[].name] | join(" "))')
case "$draft" in
    "true "*) ;;
    *) fail "$tag is not a draft: a published release is not signed afterwards" ;;
esac
case " $draft " in *" tsubame-update.json "*) ;; *) fail "the draft $tag has no tsubame-update.json" ;; esac
case " $draft " in
    *" tsubame-update.json.sig "*) [ -n "$force" ] || fail "the draft $tag has a signature already (--force replaces it)" ;;
esac
created=$(gh release view "$tag" -R "$repository" --json createdAt --jq .createdAt)
echo "downloading the draft's files into $work"
gh release download "$tag" -R "$repository" -D "$work" -p tsubame-update.json -p SHA256SUMS -p '*.msi'
manifest="$work/tsubame-update.json"
# The manifest of the release published last, if it has one.
published=none
latest=$(gh release view -R "$repository" --json tagName --jq .tagName 2>/dev/null || true)
if [ -n "$latest" ]; then
    mkdir "$work/published"
    if gh release download "$latest" -R "$repository" -D "$work/published" -p tsubame-update.json 2>/dev/null; then
        published="$work/published/tsubame-update.json"
    fi
fi

# 2. The manifest against the draft's files (names, sizes, SHA-256,
# SHA256SUMS) and against this commit (keys, minimum version,
# Authenticode), and its sequence number against the draft's date and the
# published manifest's.
signing=$(constant SIGNING_FINGERPRINT)
spare=$(constant SPARE_FINGERPRINT)
installers=$(python3 -I - "$manifest" "$version" "$tag" "$repository" "$work" "$signing" "$spare" \
    "$signing_on" "$minimum" "$created" "$published" <<'EOF'
import datetime, hashlib, json, os, re, sys, time
path, version, tag, repository, work, signing, spare, signing_on, minimum, created, published = sys.argv[1:]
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
if manifest.get("authenticode") is not (signing_on == "on"):
    fail(f"the manifest's authenticode is {manifest.get('authenticode')}, but signing is {signing_on} at this commit")
publisher = manifest.get("publisher")
if not isinstance(publisher, str) or (publisher != "") != (signing_on == "on"):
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
# is at this commit, from this commit, for this tag, on GitHub's runners.
provenance() {
    gh attestation verify "$1" --repo "$repository" \
        --signer-workflow "$repository/.github/workflows/release.yml" --source-ref "refs/tags/$tag" \
        --source-digest "$commit" --signer-digest "$commit" --deny-self-hosted-runners > /dev/null ||
        fail "$(basename "$1") was not made by the release workflow of commit $commit for $tag"
}
for name in $installers; do
    provenance "$work/$name"
    echo "ok: $name matches the manifest and SHA256SUMS, built by the release workflow from $commit"
done
provenance "$manifest"
echo "ok: tsubame-update.json was written by the release workflow from $commit"

# 3. The key to sign with, by its fingerprint.
fingerprint=$(constant "${key}_FINGERPRINT")
constant "$key" > "$work/key.pub"
ssh-keygen -l -E sha256 -f "$work/key.pub" | grep -qF " $fingerprint " ||
    fail "the key's fingerprint is not $fingerprint"

# 4. Sign and verify.
echo
echo "the manifest, made from commit $commit ($tag):"
cat "$manifest"
echo "signing with the $(echo "$key" | tr 'A-Z' 'a-z') key $fingerprint; the agent asks for approval"
ssh-keygen -Y sign -n "$namespace" -f "$work/key.pub" "$manifest"
printf '%s %s\n' "$namespace" "$(constant "$key")" > "$work/allowed_signers"
ssh-keygen -Y verify -f "$work/allowed_signers" -I "$namespace" -n "$namespace" -s "$manifest.sig" < "$manifest"

# 5. Upload.
if [ -n "$force" ]; then
    gh release upload "$tag" "$manifest.sig" -R "$repository" --clobber
else
    gh release upload "$tag" "$manifest.sig" -R "$repository"
fi
echo "uploaded tsubame-update.json.sig to the draft $tag."
echo "Next: read the draft once more and publish it as the latest release (docs/release.md)."
rm -rf "$work"
