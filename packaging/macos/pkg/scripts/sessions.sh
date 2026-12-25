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

# stop_for <uid>: unloads the engine host's agent and the updater's from
# the user's session (which ends the host, and an updater's run) and ends
# the user's input method. None needs to be running.
stop_for() {
  launchctl bootout "gui/$1/$TSUBAME_HOST_LABEL" 2> /dev/null || true
  launchctl bootout "gui/$1/$TSUBAME_UPDATE_ID" 2> /dev/null || true
  pkill -U "$1" -f "$TSUBAME_IM_PROCESS" 2> /dev/null || true
}

# load_for <uid> <label>: loads the agent <label> from /Library/LaunchAgents
# into the user's session: as root into the session; failing that, from
# inside the user's own bootstrap namespace. Says which.
load_for() {
  list="$TSUBAME_LAUNCH_AGENTS/$2.plist"
  if launchctl bootstrap "gui/$1" "$list" ||
    launchctl asuser "$1" launchctl bootstrap "gui/$1" "$list"; then
    echo "tsubame: loaded $2 for user $1"
  else
    echo "tsubame: could not load $2 for user $1; it is loaded at the next login"
  fi
}

# remove_updates_for <uid>: the updater's preferences and its container
# (its state, its log, a downloaded package), as the user. macOS may keep
# the container from another program; it is removed in the Finder then.
remove_updates_for() {
  sudo -u "#$1" -H /bin/sh -c 'defaults delete "$1"; rm -rf "$HOME/Library/Containers/$0"' \
    "$TSUBAME_UPDATE_ID" "$TSUBAME_UPDATE_DOMAIN" 2> /dev/null || true
}

# remove_old_for <uid>: a per-user copy of tsubame.app and its agent's list
# in the user's own Library, which must not stay beside the package's. As
# the user, not as root: in the user's own folders, a link could otherwise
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
