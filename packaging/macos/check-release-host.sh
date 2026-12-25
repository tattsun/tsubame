#!/bin/bash
# The host of a macOS release keeps to its installed bundle, whatever starts
# it (docs/ipc-security.md, "What a host that keeps to its bundle takes from
# whoever starts it"):
#
#   check-release-host.sh <tsubame.app> <work folder>
#
# On the release's own host program, a release build (a Team ID, a stand-in
# one too; checked first with `tsubame-host signing`):
# * `--dict` and `--user-data-dir` refused before it does anything else
#   (exit status 2, the option named), with a Mach service and without;
# * where the bundle was built (the user's folder) it does not serve (exit
#   status 1: only from a bundle that only an administrator can change), nor
#   does a copy of the program outside a bundle;
# * a copy of the bundle that only root can change (made with sudo in a
#   folder of its own under /Library) serves, with $TSUBAME_DICT naming a
#   file that does not exist and started in a folder with a
#   data/tsubame.dic that is not a dictionary: `status` says ready, with
#   the entries of its bundle's dictionary, and its log says its sandbox
#   took (no user data and no neural lane, so it opens no container and
#   asks for no inference service);
# * the folders an installer puts tsubame in (/, /Library,
#   /Library/Input Methods) are root's and writable by no one else, as the
#   host requires of them; their access lists are shown.
set -euo pipefail

usage="usage: check-release-host.sh <tsubame.app> <work folder>"
app=${1:?$usage}
work=${2:?$usage}
host="$app/Contents/MacOS/tsubame-host"
mkdir -p "$work"
failed=0

team=$("$host" signing | sed -n 1p)
case "$team" in
  team*none*)
    echo "not a release build: $team"
    exit 1
    ;;
esac
echo "the host: $team"

# A run of a host that must end at once with `want`, saying `says`.
expect_exit() {
  local want=$1 says=$2 name=$3
  shift 3
  local status=0
  "$@" > "$work/$name.txt" 2>&1 < /dev/null || status=$?
  if [ "$status" = "$want" ] && grep -qF -- "$says" "$work/$name.txt"; then
    echo "$name: exit status $status: $(head -n 1 "$work/$name.txt")"
  else
    echo "$name: exit status $status, wanted $want and a message with: $says"
    sed 's/^/    /' "$work/$name.txt"
    failed=1
  fi
}

expect_exit 2 '`--dict`' dict "$host" serve --no-neural --dict "$work/other.dic"
expect_exit 2 '`--dict`' dict-short "$host" serve -d "$work/other.dic"
expect_exit 2 '`--dict`' dict-service \
  "$host" serve --mach-service io.github.tattsun.tsubame.check --dict="$work/other.dic"
expect_exit 2 '`--user-data-dir`' data-dir \
  "$host" serve --no-neural --user-data-dir "$work/elsewhere"
expect_exit 2 '`--user-data-dir`' data-dir-service \
  "$host" serve --mach-service io.github.tattsun.tsubame.check \
  --user-data-dir="$work/elsewhere"
if [ -e "$work/elsewhere" ]; then
  echo "a refused host made the data folder it was given"
  failed=1
fi

# Its socket's path has a limit of about 100 bytes: a short folder.
run=$(mktemp -d /tmp/tsubame-release-host.XXXXXX)
expect_exit 1 'installed bundle' where-built \
  "$host" serve --no-neural --no-user-data --instance built --runtime-dir "$run"
mkdir -p "$work/copy"
cp "$host" "$work/copy/tsubame-host"
expect_exit 1 'installed bundle' copy \
  "$work/copy/tsubame-host" serve --no-neural --no-user-data --instance copy \
  --runtime-dir "$run"

# A copy only root can change.
installed=/Library/tsubame-release-check
sudo rm -rf "$installed"
sudo mkdir -p "$installed"
sudo cp -R "$app" "$installed/tsubame.app"
sudo chown -R root:wheel "$installed"
sudo chmod -R go-w "$installed"
sudo chmod 755 "$installed"
root_host="$installed/tsubame.app/Contents/MacOS/tsubame-host"
mkdir -p "$work/started-here/data"
echo "not a dictionary" > "$work/started-here/data/tsubame.dic"
(
  cd "$work/started-here"
  TSUBAME_DICT=/nonexistent/tsubame.dic exec "$root_host" serve --no-neural --no-user-data \
    --instance check --runtime-dir "$run"
) > "$work/host.log" 2>&1 < /dev/null &
pid=$!
ready=0
for _ in $(seq 1 120); do
  if "$root_host" status --instance check --runtime-dir "$run" > "$work/status.txt" 2>&1; then
    ready=1
    break
  fi
  kill -0 "$pid" 2> /dev/null || break
  sleep 0.5
done
kill "$pid" 2> /dev/null || true
wait "$pid" 2> /dev/null || true
entries=$(sed -n 's/^  dictionary entries *\([0-9]*\)$/\1/p' "$work/status.txt")
if [ "$ready" = 1 ] && [ "${entries:-0}" -gt 0 ] && grep -q 'confined: no IP networking' "$work/host.log"; then
  echo "the copy only root can change: ready with its bundle's $entries entries, in its sandbox"
else
  echo "the copy only root can change: not ready with its bundle's dictionary in its sandbox"
  sed 's/^/    status: /' "$work/status.txt"
  failed=1
fi
sed 's/^/    log: /' "$work/host.log"
sudo rm -rf "$installed"
rm -rf "$run"

# Where an installer puts tsubame.
for folder in / /Library "/Library/Input Methods"; do
  if [ ! -d "$folder" ]; then
    echo "$folder: missing on this machine (an installer makes it)"
    continue
  fi
  owner=$(stat -f '%Su' "$folder")
  mode=$(stat -f '%Lp' "$folder")
  ls -lde "$folder" | sed 's/^/    /'
  if [ "$owner" = root ] && [ $((0$mode & 022)) -eq 0 ]; then
    echo "$folder: root's, mode $mode"
  else
    echo "$folder: owned by $owner, mode $mode: a release's host would not serve from it"
    failed=1
  fi
done

exit "$failed"
