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

# The code signing identifiers sign-bundle.sh gives the programs inside the
# bundle (the input method's is its bundle identifier). The two ends of the
# Mach service require them of each other: the Rust code names them too
# (crates/tsubame-ipc/src/transport/signing.rs), and its tests fail if they
# disagree with this file.
TSUBAME_HOST_ID=io.github.tattsun.tsubame.host
TSUBAME_INFER_ID=io.github.tattsun.tsubame.infer

# The settings app: a bundle of its own inside the input method's
# (docs/macos-frontend.md, "The settings app"). Its bundle identifier is
# its code signing identifier, and the host accepts it as a client. It
# must not contain ".inputmethod.": it is not an input method.
TSUBAME_SETTINGS_ID=io.github.tattsun.tsubame.settings
TSUBAME_SETTINGS_APP="Contents/Helpers/tsubame Settings.app"

# Where install.sh puts the bundle and the agent's property list: folders
# owned by root, which programs of the user cannot change (security review
# of 2026-12-16, M1).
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
