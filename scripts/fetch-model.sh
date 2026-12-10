#!/usr/bin/env bash
# Downloads a model for the neural lane. Model weights are not in this
# repository and the engine never downloads anything itself.
#
# The models tsubame knows are listed in crates/tsubame-neural/models.lock,
# each with the URL of one file at a pinned upstream revision, its size and
# its SHA-256. The download is checked against that hash here, and the engine
# checks it again every time it loads the file: it refuses a model whose hash
# is not the recorded one. A file that is already present and intact is kept.
#
# Usage: scripts/fetch-model.sh [--list] [NAME] [DEST_DIR]
#        (default NAME: the first model in the lock file; DEST_DIR: data/models)
#
# See THIRD_PARTY_NOTICES for the licenses of the models.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
lock="$root/crates/tsubame-neural/models.lock"

# Lines of the lock file that describe a model:
#   name  prompt-format  size-in-bytes  sha256  url
models() {
  tr -d '\r' < "$lock" | grep -v '^[[:space:]]*\(#.*\)\{0,1\}$'
}

name=""
dest=""
for arg in "$@"; do
  case "$arg" in
    --list) models | while read -r n format size _ url; do
              echo "$n  ($format, $size bytes)  $url"
            done
            exit 0 ;;
    -h|--help) sed -n '2,/^set -euo/p' "${BASH_SOURCE[0]}" | sed '$d; s/^# \{0,1\}//'; exit 0 ;;
    -*) echo "error: unknown option $arg" >&2; exit 2 ;;
    *) if [ -z "$name" ]; then name="$arg"; else dest="$arg"; fi ;;
  esac
done
dest="${dest:-data/models}"
if [ -z "$name" ]; then
  name="$(models | head -n 1 | cut -d' ' -f1)"
fi

entry="$(models | awk -v name="$name" '$1 == name { print; exit }')"
if [ -z "$entry" ]; then
  echo "error: no model named \`$name\` in $lock (see --list)" >&2
  exit 1
fi
read -r _ _ size want url <<< "$entry"
case "$url" in
  https://*) ;;
  *) echo "error: the URL of $name is not https" >&2; exit 1 ;;
esac

if command -v sha256sum >/dev/null 2>&1; then
  sha256() { sha256sum "$1" | cut -d' ' -f1 | tr -d '\\'; }
elif command -v shasum >/dev/null 2>&1; then
  sha256() { shasum -a 256 "$1" | cut -d' ' -f1 | tr -d '\\'; }
else
  echo "error: need sha256sum or shasum to verify downloads" >&2
  exit 1
fi

path="$dest/$name.gguf"
if [ -f "$path" ] && [ "$(sha256 "$path")" = "$want" ]; then
  echo "ok       $path"
else
  mkdir -p "$dest"
  echo "fetching $path ($size bytes)"
  curl --fail --silent --show-error --location --proto '=https' --tlsv1.2 \
    --retry 3 --max-filesize "$size" --output "$path.part" "$url"
  got="$(sha256 "$path.part")"
  if [ "$got" != "$want" ]; then
    rm -f "$path.part"
    echo "error: checksum mismatch for $url" >&2
    echo "  expected $want" >&2
    echo "  got      $got" >&2
    exit 1
  fi
  mv "$path.part" "$path"
fi

cat <<NEXT

The model is at $path. Try it (after scripts/fetch-llama.sh and a build with
\`--features neural\`):

  target/release/tsubame convert --neural --model $path きょうはいいてんきですね
NEXT
