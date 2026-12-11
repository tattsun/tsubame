#!/usr/bin/env bash
# Downloads the third-party data tsubame needs but does not redistribute:
#
#   * Mozc's open-source dictionary (the default dictionary source) and its
#     tables of symbols, emoticons, emoji and single kanji
#   * AJIMEE-Bench (the accuracy benchmark)
#   * the KNB corpus (source of the larger evaluation set)
#   * Japan Post's postal code file (postal code to address)
#
# Every file is fetched at a pinned upstream commit, or as a versioned release
# archive, and checked against a SHA-256 recorded here, so a build is
# reproducible and a changed or tampered download fails loudly. Files that are
# already present and intact are kept.
#
# Usage: scripts/fetch-data.sh [--no-postal] [DEST_DIR]     (default: data)
#
# --no-postal leaves the postal code file out; `tsubame dict build` then
# builds a dictionary without postal codes.
#
# See THIRD_PARTY_NOTICES for the licenses and terms of what this downloads,
# and docs/special-conversions.md for what is known about the postal code
# file's terms and how it goes out of date.
set -euo pipefail

MOZC_COMMIT=2b9916deb8204f121a91e6ddad7bf88f0567d706
AJIMEE_COMMIT=401666cd56d1a570c2021798b64b6da4396bfd45

MOZC_BASE="https://raw.githubusercontent.com/google/mozc/${MOZC_COMMIT}"
AJIMEE_BASE="https://raw.githubusercontent.com/azooKey/AJIMEE-Bench/${AJIMEE_COMMIT}"

dest=data
postal=1
for arg in "$@"; do
  case "$arg" in
    --no-postal) postal=0 ;;
    -*) echo "error: unknown option $arg" >&2; exit 2 ;;
    *) dest="$arg" ;;
  esac
done

if command -v sha256sum >/dev/null 2>&1; then
  sha256() { sha256sum "$1" | cut -d' ' -f1; }
elif command -v shasum >/dev/null 2>&1; then
  sha256() { shasum -a 256 "$1" | cut -d' ' -f1; }
else
  echo "error: need sha256sum or shasum to verify downloads" >&2
  exit 1
fi

# fetch URL PATH SHA256
fetch() {
  local url="$1" path="$2" want="$3" got
  if [ -f "$path" ] && [ "$(sha256 "$path")" = "$want" ]; then
    echo "ok       $path"
    return
  fi
  mkdir -p "$(dirname "$path")"
  echo "fetching $path"
  curl --fail --silent --show-error --location --proto '=https' --tlsv1.2 \
    --retry 3 --output "$path.part" "$url"
  got="$(sha256 "$path.part")"
  if [ "$got" != "$want" ]; then
    rm -f "$path.part"
    echo "error: checksum mismatch for $url" >&2
    echo "  expected $want" >&2
    echo "  got      $got" >&2
    exit 1
  fi
  mv "$path.part" "$path"
}

mozc_dict="src/data/dictionary_oss"
fetch "$MOZC_BASE/LICENSE"                                 "$dest/mozc/LICENSE"                      44cdd923b91ea9199293abecc2762c70c87dbf1e581c027a94c416368d1a648c
fetch "$MOZC_BASE/$mozc_dict/README.txt"                   "$dest/mozc/README.txt"                   6b1de66bc6fa30e0b45dc45b8c8f6c57bd78aff923c261a3efffac8eb86f7bac
fetch "$MOZC_BASE/$mozc_dict/id.def"                       "$dest/mozc/id.def"                       07a05a268c3783b7e02b36e4aa591555a2dd19a1f3c93891576740761c154f2d
fetch "$MOZC_BASE/$mozc_dict/connection_single_column.txt" "$dest/mozc/connection_single_column.txt" 07aa59453223ecbff74739b5219da7bfdc6a3691a6f8a13a56fc2d4d509432c5
# The endings of each conjugation type, from which the dictionary build makes
# the forms of the verbs and adjectives in a user dictionary (`走る` →
# `走らない`, `走った`, …). Used if it is there.
fetch "$MOZC_BASE/src/data/rules/cforms.def"               "$dest/mozc/cforms.def"                   947d82de803181bb9df8bb4fede6d0d3c3677c7de88c946ff3a35dbfc2bce0ab
fetch "$MOZC_BASE/$mozc_dict/dictionary00.txt"             "$dest/mozc/dictionary00.txt"             039b20a4b438ab7093b5ac4cef156dac0b14b1a9085eaa8e2f1fb22be7c25e69
fetch "$MOZC_BASE/$mozc_dict/dictionary01.txt"             "$dest/mozc/dictionary01.txt"             520eff6061e4c5e353c9be3e5c1a15045073cf9f0a923dddac49a9ad326c1271
fetch "$MOZC_BASE/$mozc_dict/dictionary02.txt"             "$dest/mozc/dictionary02.txt"             179724de6225d211ccaff4b9cffc77bb3c0efdb741b8048d732cc21f5732c2f1
fetch "$MOZC_BASE/$mozc_dict/dictionary03.txt"             "$dest/mozc/dictionary03.txt"             ce17e3b0bcc99e93f62bfffce2a90b949cbddd1888ae39f8eed5ce1e39db8886
fetch "$MOZC_BASE/$mozc_dict/dictionary04.txt"             "$dest/mozc/dictionary04.txt"             344ffdeb3e47da57bd61f205d44c7e603a3133c650efbe6fb2ebf1ba1d2cb85e
fetch "$MOZC_BASE/$mozc_dict/dictionary05.txt"             "$dest/mozc/dictionary05.txt"             9b19fc5846dd7cb99ce8c042b4323221c612fe7a4ad74dae76d8709b3f3a188f
fetch "$MOZC_BASE/$mozc_dict/dictionary06.txt"             "$dest/mozc/dictionary06.txt"             81fdbd1c2c43be71c9fb29008be4816f2b67077a19c3ce9360c6f7a9b0de983b
fetch "$MOZC_BASE/$mozc_dict/dictionary07.txt"             "$dest/mozc/dictionary07.txt"             22313f1e26bf6c79ae01e1097f64a610014025e3ae3de3ff9f0687084ec7f835
fetch "$MOZC_BASE/$mozc_dict/dictionary08.txt"             "$dest/mozc/dictionary08.txt"             65bb3f78f21dbe07597dbf484cdbf36a3d8a287c7eb02e32bdbb0523679d21bb
fetch "$MOZC_BASE/$mozc_dict/dictionary09.txt"             "$dest/mozc/dictionary09.txt"             4de999526072040953294b2b326db4a0064a2e896213246f6eb0969caf7cf5ce
# Symbols, emoticons and emoji by reading. `tsubame dict build --mozc` uses
# them if they are there.
fetch "$MOZC_BASE/src/data/symbol/symbol.tsv"              "$dest/mozc/symbol.tsv"                   bc68b032a195f203dccba6f95667424199ba9b185fee2be64eeaa959253c097a
fetch "$MOZC_BASE/src/data/emoticon/emoticon.tsv"          "$dest/mozc/emoticon.tsv"                 366558b380bef07dda26822c9100d1efabee539f7961b2c6363d4614c4a762c4
fetch "$MOZC_BASE/src/data/emoji/emoji_data.tsv"           "$dest/mozc/emoji_data.tsv"               cd469564e1cc4e5ec4dc4035cde38568e86da4528849ca7374c96bf628160572
# Kanji by reading, offered after the words of a reading (`かん` → `汗`,
# `乾`, …). `tsubame dict build --mozc` uses it if it is there.
fetch "$MOZC_BASE/src/data/single_kanji/single_kanji.tsv"  "$dest/mozc/single_kanji.tsv"             bfa6a4be1319a144f770ba281dfc04091a05320e334357f949b293dc5f9c3d0c

fetch "$AJIMEE_BASE/README.md"                             "$dest/ajimee/README.md"                  4ca749b3bbd907cca9de26fadcc3e2bfbb6f247d310ac9a2c6acc72fa636d79b
fetch "$AJIMEE_BASE/JWTD_v2/v1/evaluation_items.json"      "$dest/ajimee/evaluation_items.json"      e9eb668fd6aa14b1e26436f429b5550108af0a1dfd443b8cea0bcb3ab3028fca

# --- KNB corpus (evaluation set) ---------------------------------------------
# Kyoto University and NTT Blog Corpus 1.0, BSD-3-Clause. Not in a version
# control system: the release is one archive whose name carries its date, so
# the checksum is what pins it. `tsubame bench derive` turns the extracted
# corpus1 directory into the dev and held-out evaluation sets.
KNBC_RELEASE=KNBC_v1.0_090925_utf8
KNBC_SHA256=2df066f321f57413dc94404a60273b84a85c67b55fc5d2c8a34926074c1b83a4
fetch "https://nlp.ist.i.kyoto-u.ac.jp/kuntt/$KNBC_RELEASE.tar.bz2" "$dest/knbc/$KNBC_RELEASE.tar.bz2" "$KNBC_SHA256"
# Extract only what is used, and only from the archive just verified. The
# marker records which archive the directory came from.
if [ "$(cat "$dest/knbc/$KNBC_RELEASE/.extracted" 2>/dev/null)" = "$KNBC_SHA256" ]; then
  echo "ok       $dest/knbc/$KNBC_RELEASE/"
else
  echo "extracting $dest/knbc/$KNBC_RELEASE/"
  rm -rf "$dest/knbc/$KNBC_RELEASE"
  tar -xjf "$dest/knbc/$KNBC_RELEASE.tar.bz2" -C "$dest/knbc" \
    "$KNBC_RELEASE/README.txt" "$KNBC_RELEASE/corpus1"
  echo "$KNBC_SHA256" > "$dest/knbc/$KNBC_RELEASE/.extracted"
fi

# --- Japan Post postal codes (unless --no-postal) ----------------------------
# Japan Post publishes one file under one name and replaces it every month,
# so its own address cannot be pinned. This is a mirror that keeps each
# edition under version control (the one Mozc's build pins too); the archive
# at this commit is byte for byte the edition Japan Post published on
# 2026-11-30. The UTF-8 edition has one row per code and town.
JAPANPOST_MIRROR_COMMIT=fcb89b058f3dc8d1b97de2216bf44c7a78406350
JAPANPOST_EDITION=2026-11-30
JAPANPOST_CSV_SHA256=b2e2ebc544e91e3779d9bffdba39a676035374afe9588d98c3d48ff9dd801a29
# Writes one member of a zip archive to standard output: unzip where there is
# one, otherwise a tar that reads zip archives (bsdtar: macOS, and Windows'
# own tar.exe). In Git Bash `tar` is GNU tar, which reads no zip archives,
# and the Windows runner image of 2026-12-07 has no unzip there either.
unzip_member() {
  local windows_tar=
  if [ -n "${SYSTEMROOT:-}" ] && command -v cygpath >/dev/null 2>&1; then
    windows_tar="$(cygpath -u "$SYSTEMROOT")/System32/tar.exe"
  fi
  if command -v unzip >/dev/null 2>&1; then
    unzip -p "$1" "$2"
  elif command -v bsdtar >/dev/null 2>&1; then
    bsdtar -xOf "$1" "$2"
  elif [ -n "$windows_tar" ] && [ -x "$windows_tar" ]; then
    # Into a directory beside the archive, not to standard output, so that
    # the bytes pass through no Windows text mode.
    local dir="${1%/*}/unzip.tmp" status
    rm -rf "$dir" && mkdir "$dir" && "$windows_tar" -xf "$1" -C "$dir" "$2" && cat "$dir/$2"
    status=$?
    rm -rf "$dir"
    return "$status"
  else
    tar -xOf "$1" "$2"
  fi
}
if [ "$postal" = 1 ]; then
  fetch "https://raw.githubusercontent.com/hiroyuki-komatsu/japanpost_zipcode/${JAPANPOST_MIRROR_COMMIT}/utf_ken_all.zip" \
    "$dest/postal/utf_ken_all.zip" a091fca4727f031abdf17235f6835984de6e4a8f14b053e9c5424d6aa1108cf4
  csv="$dest/postal/utf_ken_all.csv"
  if [ -f "$csv" ] && [ "$(sha256 "$csv")" = "$JAPANPOST_CSV_SHA256" ]; then
    echo "ok       $csv"
  else
    echo "extracting $csv"
    unzip_member "$dest/postal/utf_ken_all.zip" utf_ken_all.csv > "$csv.part" || true
    if [ "$(sha256 "$csv.part")" != "$JAPANPOST_CSV_SHA256" ]; then
      rm -f "$csv.part"
      echo "error: could not extract the postal code file, or its checksum does not match" >&2
      echo "  (needs unzip, or a tar that reads zip archives; --no-postal skips this file)" >&2
      exit 1
    fi
    mv "$csv.part" "$csv"
  fi
  # `tsubame dict build` records this in the dictionary, so that a
  # dictionary says which month's postal codes it has.
  echo "$JAPANPOST_EDITION" > "$dest/postal/edition.txt"
else
  # A file left from an earlier run would be compiled in all the same.
  if [ -e "$dest/postal/utf_ken_all.csv" ]; then
    echo "note: $dest/postal/utf_ken_all.csv is there from an earlier run;" >&2
    echo "      build with --no-postal for a dictionary without postal codes" >&2
  fi
fi

cat <<NEXT

Data is in $dest/. Build the dictionary with:

  cargo run --release -p tsubame-cli -- dict build \\
      --mozc $dest/mozc --output $dest/tsubame.dic \\
      --note mozc_commit=$MOZC_COMMIT

and the evaluation set with:

  cargo run --release -p tsubame-cli -- bench derive \\
      --knbc $dest/knbc/$KNBC_RELEASE/corpus1 --output $dest/eval
NEXT
