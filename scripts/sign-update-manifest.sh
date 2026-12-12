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
# Needs gh (signed in, with access to the repository), ssh-keygen of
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
keys="$here/../crates/tsubame-update/src/keys.rs"
fail() { echo "error: $*" >&2; exit 1; }
constant() {
    sed -n "s/^pub const $1: &str = \"\\([^\"]*\\)\";\$/\\1/p" "$keys" | grep . || fail "no $1 in $keys"
}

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
work=$(mktemp -d)
echo "downloading the draft's files into $work"
gh release download "$tag" -R "$repository" -D "$work" -p tsubame-update.json -p SHA256SUMS -p '*.msi'
manifest="$work/tsubame-update.json"

# 2. The manifest against the draft's files (names, sizes, SHA-256,
# SHA256SUMS), and the keys it names against this checkout's.
signing=$(constant SIGNING_FINGERPRINT)
spare=$(constant SPARE_FINGERPRINT)
installers=$(python3 -I - "$manifest" "$version" "$tag" "$repository" "$work" "$signing" "$spare" <<'EOF'
import hashlib, json, os, re, sys
path, version, tag, repository, work, signing, spare = sys.argv[1:]
def fail(message):
    sys.exit("error: " + message)
with open(path, "rb") as file:
    manifest = json.loads(file.read().decode("utf-8"))
if manifest.get("format") != 1 or manifest.get("product") != "tsubame":
    fail("the manifest is not a tsubame manifest of format 1")
if manifest.get("version") != version:
    fail(f"the manifest is for {manifest.get('version')}, the tag for {version}")
if manifest.get("keys") != {"signing": signing, "spare": spare}:
    fail(f"the manifest names the keys {manifest.get('keys')}, this checkout {signing} and {spare}")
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
for name in $installers; do
    gh attestation verify "$work/$name" --repo "$repository" \
        --signer-workflow "$repository/.github/workflows/release.yml" --source-ref "refs/tags/$tag" > /dev/null
    echo "ok: $name matches the manifest and SHA256SUMS, built by $repository's release workflow for $tag"
done

# 3. The key to sign with, by its fingerprint.
fingerprint=$(constant "${key}_FINGERPRINT")
constant "$key" > "$work/key.pub"
ssh-keygen -l -E sha256 -f "$work/key.pub" | grep -qF " $fingerprint " ||
    fail "the key's fingerprint is not $fingerprint"

# 4. Sign and verify.
echo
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
