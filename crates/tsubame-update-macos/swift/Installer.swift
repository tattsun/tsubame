// Opens a checked package in macOS's Installer, for the Rust core's open
// callback. Installer shows the package's pages and asks for an
// administrator's name and password before it installs anything; the
// updater itself installs nothing and has no privileged helper
// (docs/updater.md, "macOS"). Installer is not brought to the front, so
// that keys being typed do not go to it: it waits behind the window in
// use, in the Dock. NSWorkspace with this one call is all of AppKit the
// updater names (scripts/check-macho-imports.py).

import AppKit

// Set from NSWorkspace's completion handler, on a queue of its own; read
// here under the lock.
private final class Opened: @unchecked Sendable {
    private let lock = NSLock()
    private var done = false
    private var failure: String?

    func finish(_ error: Error?) {
        lock.lock()
        failure = error.map { $0.localizedDescription }
        done = true
        lock.unlock()
    }

    var result: (Bool, String?) {
        lock.lock()
        defer { lock.unlock() }
        return (done, failure)
    }
}

/// Installer, where macOS has it: never another program the package's
/// type might open with.
let installerApp = URL(fileURLWithPath: "/System/Library/CoreServices/Installer.app")

/// Opens `path` in Installer: 0 done, 2 failed, with why.
func openInInstaller(_ path: String) -> (Int32, String) {
    let configuration = NSWorkspace.OpenConfiguration()
    configuration.activates = false
    configuration.addsToRecentItems = false
    configuration.promptsUserIfNeeded = false
    let opened = Opened()
    NSWorkspace.shared.open([URL(fileURLWithPath: path)], withApplicationAt: installerApp,
                            configuration: configuration) { _, error in
        opened.finish(error)
    }
    let deadline = Date().addingTimeInterval(60)
    while true {
        let (done, failure) = opened.result
        if done {
            return failure.map { (2, $0) } ?? (0, "")
        }
        if Date() > deadline {
            return (2, "Installer did not open within a minute")
        }
        RunLoop.current.run(mode: .default, before: Date().addingTimeInterval(0.1))
    }
}
