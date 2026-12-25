# The names macOS knows tsubame by, in one place for the scripts here
# (sourced, not run). The entitlements files in this folder name them as
# well, as text: check-sandbox.sh fails if they disagree with this file.
# See docs/macos-frontend.md.

# The input method's bundle. macOS treats a bundle as an input method only
# if its identifier contains ".inputmethod.".
TSUBAME_BUNDLE_ID=io.github.tattsun.inputmethod.tsubame

# The launchd agent that runs the engine host, and the Mach service it
# declares, through which the sandboxed input method reaches the host.
TSUBAME_HOST_LABEL=io.github.tattsun.tsubame.host

# The code signing identifiers sign-programs.sh gives the programs inside
# the bundle (the input method's is its bundle identifier). The two ends of the
# Mach service require them of each other: the Rust code names them too
# (crates/tsubame-ipc/src/transport/signing.rs), and its tests fail if they
# disagree with this file.
TSUBAME_HOST_ID=io.github.tattsun.tsubame.host
TSUBAME_INFER_ID=io.github.tattsun.tsubame.infer

# The inference program: an XPC service in the bundle, which launchd starts
# for the engine host. Its bundle identifier is its code signing identifier
# and the name the host asks for it by.
TSUBAME_INFER_SERVICE="Contents/XPCServices/$TSUBAME_INFER_ID.xpc"

# The command-line tool (crates/tsubame-cli), which is not in the bundle.
# On macOS it reaches the host's data through the Mach service, as the
# settings app does, and the host accepts it by this identifier, which
# sign-cli.sh gives it.
TSUBAME_CLI_ID=io.github.tattsun.tsubame.cli

# The app group of a release's engine host, after the Team ID: the host
# keeps the user's data in ~/Library/Group Containers/<Team ID>.<this>
# (docs/user-data.md). The Team ID is given when a release is built and
# signed, never kept here; a development build has no group.
TSUBAME_GROUP_NAME=io.github.tattsun.tsubame

# The settings app: a bundle of its own inside the input method's
# (docs/macos-frontend.md, "The settings app"). Its bundle identifier is
# its code signing identifier, and the host accepts it as a client. It
# must not contain ".inputmethod.": it is not an input method.
TSUBAME_SETTINGS_ID=io.github.tattsun.tsubame.settings
TSUBAME_SETTINGS_APP="Contents/Helpers/tsubame Settings.app"

# The updater (docs/updater.md, "macOS"): Contents/MacOS/tsubame-update,
# the one program of tsubame on macOS that goes on the network, in App
# Sandbox. One name for its bundle and code signing identifier (in the
# Info.plist built into the program), so its sandbox container's, the
# label of the launchd agent that starts it as each logged-in user, and
# its folders in its container. Its preferences (the user's switch, what
# the settings app shows) are a domain of their own, which both programs
# reach in ~/Library/Preferences through an exception of their
# entitlements, and which a configuration profile names: App Sandbox
# keeps a program's own domain inside its container.
# crates/tsubame-update-macos names both too, and its tests fail if they
# disagree.
TSUBAME_UPDATE_ID=io.github.tattsun.tsubame.updater
TSUBAME_UPDATE_DOMAIN=io.github.tattsun.tsubame.update

# Where the installer package and install.sh put the bundle and the
# agents' property lists: folders owned by root, which programs of the user
# cannot change.
TSUBAME_INPUT_METHODS="/Library/Input Methods"
TSUBAME_LAUNCH_AGENTS=/Library/LaunchAgents

# The input method's process, as pgrep -f and pkill -f find it: the program
# in the installed bundle, and not the command-line tool that is also named
# tsubame.
TSUBAME_IM_PROCESS="^$TSUBAME_INPUT_METHODS/tsubame\.app/Contents/MacOS/tsubame( |\$)"

# The installer package's receipt (build-pkg.sh; pkgutil --pkg-info shows
# it once installed), and the uninstaller package's, which leaves none.
TSUBAME_PKG_ID=io.github.tattsun.tsubame.pkg
TSUBAME_UNINSTALL_PKG_ID=io.github.tattsun.tsubame.uninstall
