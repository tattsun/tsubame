# What the installer package's scripts share (sourced, not run; build-pkg.sh
# puts it beside them, with ids.sh). They run as root, from Installer or
# from `installer -pkg`, on the Mac's own disk only.

# The users logged in to a graphical session now, by user id: each such
# session has a loginwindow process of the user's. Accounts of the system
# (ids below 500) have none that matters here. The launchd agent of a user
# who is not logged in is loaded by launchd at the next login, from
# /Library/LaunchAgents.
gui_users() {
  ps -axo uid=,comm= |
    awk '$2 ~ /\/loginwindow$/ && $1 >= 500 { print $1 }' |
    sort -un
}

# stop_for <uid>: unloads the engine host's agent from the user's session
# (which ends the host) and ends the user's input method. Neither needs to
# be running.
stop_for() {
  launchctl bootout "gui/$1/$TSUBAME_HOST_LABEL" 2> /dev/null || true
  pkill -U "$1" -f "$TSUBAME_IM_PROCESS" 2> /dev/null || true
}

# remove_old_for <uid>: what an earlier tsubame put into the user's own
# Library (install.sh before the security review of 2026-12-16 did). As the
# user, not as root: in the user's own folders, a link could otherwise
# point root's rm at anything.
remove_old_for() {
  sudo -u "#$1" -H /bin/sh -c 'rm -rf "$HOME/Library/Input Methods/tsubame.app" "$HOME/Library/LaunchAgents/$0.plist"' \
    "$TSUBAME_HOST_LABEL" 2> /dev/null || true
}

# The Mac's own disk only (the packages' Distribution allows nothing else).
on_this_mac() {
  case "${1:-/}" in
    / | "") ;;
    *) echo "tsubame: only the Mac's own disk, not $1" >&2; exit 1 ;;
  esac
}
