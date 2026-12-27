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

# stop_agents_for <uid>: unloads the engine host's agent and the updater's
# from the user's session, which ends the host, and an updater's run.
# Neither needs to be running.
stop_agents_for() {
  launchctl bootout "gui/$1/$TSUBAME_HOST_LABEL" 2> /dev/null || true
  launchctl bootout "gui/$1/$TSUBAME_UPDATE_ID" 2> /dev/null || true
}

# end_input_method_for <uid>: ends the user's input method, if it runs.
# macOS starts it again from the bundle that is there then, when an
# application next needs it.
end_input_method_for() {
  pkill -U "$1" -f "$TSUBAME_IM_PROCESS" 2> /dev/null || true
}

newline='
'

# remove_unless_roots: Installer puts the new files into the folder that is
# there. If anything in it is not as a package leaves it (root's, for nobody
# else to write, without access control lists, links or names of more than
# one line), the whole bundle is deleted, and Installer puts a new one
# there. After a package nothing is, and nothing is touched. Fails if the
# bundle, or a part of it, cannot be deleted: nothing may be installed into
# that.
remove_unless_roots() {
  bundle="$TSUBAME_INPUT_METHODS/tsubame.app"
  [ -e "$bundle" ] || [ -L "$bundle" ] || return 0
  # What find cannot read or do counts as well.
  other=$(find "$bundle" \( ! -user root -o -perm -020 -o -perm -002 -o -acl -o -type l -o -name "*$newline*" \) -print 2>&1 | head -n 1)
  [ -n "$other" ] || return 0
  rm -rf "$bundle"
  if [ -e "$bundle" ] || [ -L "$bundle" ]; then
    echo "tsubame: $bundle was put there or changed by hand, and cannot be deleted; nothing was installed. Delete it, then install again." >&2
    return 1
  fi
  echo "tsubame: deleted $bundle, which was not as a package leaves it; a new one is installed"
}

# remove_left_over <list>: deletes from the installed bundle whatever the
# list, the new bundle's files and folders (build-pkg.sh), does not name:
# what an earlier version had and this one has not. Installer leaves it,
# since it puts the new files into the folder that is there, and one file
# too many breaks the bundle's signature. The seals (_CodeSignature) are
# not in the list and are not looked at: every bundle has its own. Each
# path goes from find to rm as it is, never through lines of text, and is
# one below the bundle.
remove_left_over() {
  bundle="$TSUBAME_INPUT_METHODS/tsubame.app"
  [ -s "$1" ] && [ -d "$bundle" ] && [ ! -L "$bundle" ] || return 0
  find "$bundle" -mindepth 1 -depth ! -path '*/_CodeSignature' ! -path '*/_CodeSignature/*' -exec sh -c '
    bundle=$1 list=$2 newline=$3
    shift 3
    for path; do
      name=${path#"$bundle"/}
      case $name in
        "" | "$path" | .. | ../* | */.. | */../*) continue ;; # not below the bundle
        *"$newline"*) ;;                                      # no line of the list
        *) if grep -qxF -- "./$name" "$list"; then continue; fi ;;
      esac
      rm -rf -- "$path"
    done' sh "$bundle" "$1" "$newline" {} +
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

# wait_for_host_of <uid>: until the engine host that load_for had launchd
# start says that it is ready, for at most ten seconds. It takes a second
# or two to start from new files. An input method that starts before that
# gets no answer, asks again only after a pause, and lets keys through
# unconverted meanwhile. The host's own program, just installed and owned
# by root, asks, as the user: the host answers nobody else.
wait_for_host_of() {
  until_when=$(($(date +%s) + 10))
  while ! launchctl asuser "$1" sudo -u "#$1" -H "$TSUBAME_INPUT_METHODS/tsubame.app/Contents/MacOS/tsubame-host" \
    status --mach-service "$TSUBAME_HOST_LABEL" > /dev/null 2>&1; do
    if [ "$(date +%s)" -ge "$until_when" ]; then
      echo "tsubame: the engine host of user $1 is not ready yet"
      return 0
    fi
    sleep 0.2
  done
  echo "tsubame: the engine host of user $1 is ready"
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
