// tsubame-update: the Mac's updater (docs/updater.md, "macOS"). Its
// launchd agent starts it every 20 minutes as the logged-in user
// (`tsubame-update scheduled`); the Rust core (crates/tsubame-update-
// macos) decides when to check, checks, and calls back here to fetch
// (Fetch.swift) and to open the package in Installer (Installer.swift).
//
// The user's switch and what the settings app shows are the preferences of
// the domain io.github.tattsun.tsubame.update (Preferences.swift):
// `scheduled` reads them before anything goes on the network, and writes
// them after a check. `check`, by hand, asks GitHub also when the switch is
// off, and writes nothing. The program runs in App Sandbox
// (tsubame-update.entitlements): the network as a client, its own
// container, that one domain of preferences, and Gatekeeper's system
// service, which it asks about a package.

import Foundation

let arguments = CommandLine.arguments
let command = arguments.count > 1 ? arguments[1] : ""

if command == "scheduled" {
    let (on, decidedBy) = Preferences.automaticChecks()
    if !on {
        print(decidedBy == .organisation
            ? "automatic updates are off by the organisation's settings"
            : "automatic updates are off")
        exit(0)
    }
}

/// Copies `text` into a C buffer of `size` bytes, NUL-terminated.
func write(_ text: String, into buffer: UnsafeMutablePointer<CChar>?, size: Int) {
    guard let buffer = buffer, size > 0 else { return }
    var count = 0
    for byte in text.utf8.prefix(size - 1) {
        buffer[count] = CChar(bitPattern: byte)
        count += 1
    }
    buffer[count] = 0
}

let fetcher = Fetcher()
var callbacks = tsubame_update_callbacks(
    context: Unmanaged.passUnretained(fetcher).toOpaque(),
    fetch: { context, address, limit, into, message, size in
        guard let context = context, let address = address, let into = into else { return 2 }
        let fetcher = Unmanaged<Fetcher>.fromOpaque(context).takeUnretainedValue()
        let (code, why) = fetcher.fetch(String(cString: address), limit: limit, into: String(cString: into))
        write(why, into: message, size: size)
        return code
    },
    open: { _, package, message, size in
        guard let package = package else { return 2 }
        let (code, why) = openInInstaller(String(cString: package))
        write(why, into: message, size: size)
        return code
    }
)

// The program's own arguments, as C strings, for as long as it runs.
let argv: [UnsafePointer<CChar>?] = arguments.map { strdup($0).map { UnsafePointer($0) } }
var status: UnsafeMutablePointer<CChar>?
// In App Sandbox, the container's: where the program keeps its state and
// the package.
let home = NSHomeDirectory()
let code = argv.withUnsafeBufferPointer { argvBuffer in
    tsubame_update_run(Int32(argv.count), argvBuffer.baseAddress, home, &callbacks, &status)
}
if let status = status {
    Preferences.keep(lastCheck: String(cString: status))
    tsubame_update_free(status)
}
exit(code)
