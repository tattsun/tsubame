# Prototypes of another look for the settings window (TSU-53)

Not shipped, not in the package, not accepted: two ways to give the settings
window (`crates/tsubame-settings`) the look of Windows 11's Settings, tried
out on its first page (全般) so that the owner can choose. Both show the
model's first page (`PAGES[0]`, its texts from `text.rs`) with made-up
values and change nothing: neither talks to the engine host.

| | Where | What it adds |
|---|---|---|
| Win32, drawn in the Fluent style | `crates/tsubame-settings/src/bin/prototype_win32.rs` | Nothing: `windows-sys` as before. Windows' own controls (list box, combo box, check box, push button), drawn by the program (owner draw, custom draw). |
| WinUI 3 | `prototypes/winui3` (a workspace of its own) | Microsoft's `windows-reactor` 0.101 (a preview) and 11 more `windows-*` crates; the Windows App Runtime 2.6.4 (about 60 MB of Microsoft binaries from nuget.org) staged next to the program. |

The WinUI 3 prototype is a workspace of its own, as `fuzz/` is, so that its
dependencies stay out of the main `Cargo.lock` and out of the main
`cargo deny` check until a choice is made.

The Windows workflow builds both and photographs them beside the current
window, light and dark, at 100% and 175%, and in high contrast, the way
`tsubame-settings-check` photographs the real windows
(`tsubame-settings-check --look <name>=<program>`; the pictures are
`look-*.png` in the artifact `windows-probe-evidence`, with what UI
Automation saw of each window and how long each took to show).
