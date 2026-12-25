#!/usr/bin/env bash
# Fetches the llama.cpp source the neural lane is built from (it is not in
# this repository and nothing is downloaded during a build).
#
# The revision is pinned in crates/tsubame-infer/llama.cpp.lock twice: by
# git commit, and by the SHA-256 of an archive of the files tsubame compiles.
# This script
#
#   1. fetches that one commit from the repository named in the lock file,
#   2. writes the pinned paths of it to a tar archive (DEST.tar),
#   3. checks the archive's SHA-256 against the lock file, and
#   4. unpacks it to DEST and records what was verified in DEST.verified,
#      which the build script requires.
#
# The unpacked tree is always exactly the archive whose hash was checked. An
# archive that is already present is verified again and reused without any
# network access, so DEST.tar is the thing to cache in CI.
#
# Usage: scripts/fetch-llama.sh [--print-sha256] [DEST]
#        (default DEST: third_party/llama.cpp)
#
#   --print-sha256   After changing `commit` or `paths` in the lock file:
#                    fetch, print the archive's SHA-256 and stop.
#
# Needs git, tar and sha256sum or shasum. See THIRD_PARTY_NOTICES for the
# licenses of what this downloads.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
lock="$root/crates/tsubame-infer/llama.cpp.lock"
. "$root/scripts/download.sh"

print_only=0
dest=""
for arg in "$@"; do
  case "$arg" in
    --print-sha256) print_only=1 ;;
    -h|--help) sed -n '2,/^set -euo/p' "${BASH_SOURCE[0]}" | sed '$d; s/^# \{0,1\}//'; exit 0 ;;
    -*) echo "error: unknown option $arg" >&2; exit 2 ;;
    *) dest="$arg" ;;
  esac
done
dest="${dest:-$root/third_party/llama.cpp}"
# git runs in another directory, so the paths given to it must be absolute.
case "$dest" in
  /*|[A-Za-z]:[\\/]*) ;;
  *) dest="$PWD/$dest" ;;
esac

# value KEY: the value of `KEY = value` in the lock file.
value() {
  sed -n "s/^$1[[:space:]]*=[[:space:]]*//p" "$lock" | tr -d '\r' | head -n 1
}
repository="$(value repository)"
commit="$(value commit)"
paths="$(value paths)"
want="$(value archive_sha256)"
if [ -z "$repository" ] || [ -z "$paths" ] || ! [[ "$commit" =~ ^[0-9a-f]{40}$ ]]; then
  echo "error: $lock does not name a repository, a full commit id and paths" >&2
  exit 1
fi

if command -v sha256sum >/dev/null 2>&1; then
  sha256() { sha256sum "$1" | cut -d' ' -f1 | tr -d '\\'; }
elif command -v shasum >/dev/null 2>&1; then
  sha256() { shasum -a 256 "$1" | cut -d' ' -f1 | tr -d '\\'; }
else
  echo "error: need sha256sum or shasum to verify downloads" >&2
  exit 1
fi

archive="$dest.tar"
stamp="$dest.verified"

# The temporary git repository, removed however the script ends.
scratch=""
trap 'if [ -n "$scratch" ]; then rm -rf "$scratch"; fi' EXIT

# Writes the pinned paths of the pinned commit to "$1".
make_archive() {
  local out="$1" repo
  repo="$(mktemp -d "${TMPDIR:-/tmp}/tsubame-llama.XXXXXX")"
  scratch="$repo"
  echo "fetching $repository at $commit"
  git init --quiet --bare "$repo"
  # Objects are checked as they arrive; nothing of the repository is run.
  download_git -C "$repo" -c transfer.fsckObjects=true -c protocol.version=2 \
    fetch --quiet --depth 1 --no-tags "$repository" "$commit"
  if [ "$(git -C "$repo" rev-parse FETCH_HEAD)" != "$commit" ]; then
    echo "error: the fetched commit is not $commit" >&2
    return 1
  fi
  # The options fix everything that could make the bytes of the archive
  # depend on this machine's git configuration.
  # shellcheck disable=SC2086
  git -C "$repo" -c tar.umask=0022 -c core.autocrlf=false -c core.eol=lf \
    archive --format=tar --output "$out" "$commit" -- $paths
}

if [ "$print_only" = 1 ]; then
  tmp="$(mktemp "${TMPDIR:-/tmp}/tsubame-llama-archive.XXXXXX")"
  make_archive "$tmp"
  sha256 "$tmp"
  rm -f "$tmp"
  exit 0
fi

if ! [[ "$want" =~ ^[0-9a-f]{64}$ ]]; then
  echo "error: $lock has no archive_sha256 (see --print-sha256)" >&2
  exit 1
fi

mkdir -p "$(dirname "$dest")"
if [ -f "$archive" ] && [ "$(sha256 "$archive")" = "$want" ]; then
  echo "ok       $archive"
else
  rm -f "$archive" "$archive.part"
  make_archive "$archive.part"
  got="$(sha256 "$archive.part")"
  if [ "$got" != "$want" ]; then
    rm -f "$archive.part"
    echo "error: checksum mismatch for llama.cpp at $commit" >&2
    echo "  expected $want" >&2
    echo "  got      $got" >&2
    exit 1
  fi
  mv "$archive.part" "$archive"
fi

if [ -d "$dest" ] && [ "$(cat "$stamp" 2>/dev/null)" = "$commit $want" ]; then
  echo "ok       $dest"
else
  # Only ever replace something this script made, or another tree of
  # llama.cpp.
  if [ -e "$dest" ] && [ ! -f "$stamp" ] && [ ! -f "$dest/include/llama.h" ]; then
    echo "error: $dest exists and is not a llama.cpp tree; not touching it" >&2
    exit 1
  fi
  rm -f "$stamp"
  rm -rf "$dest"
  mkdir -p "$dest"
  echo "unpacking $dest"
  tar -xf "$archive" -C "$dest"
  printf '%s %s\n' "$commit" "$want" > "$stamp"
fi

cat <<NEXT

llama.cpp $commit is in $dest. Build with the neural lane:

  cargo build --release --locked -p tsubame-cli --features neural

(needs CMake 3.16 or newer and a C++17 compiler; see crates/tsubame-infer/README.md)
NEXT
