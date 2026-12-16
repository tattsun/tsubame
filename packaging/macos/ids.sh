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
