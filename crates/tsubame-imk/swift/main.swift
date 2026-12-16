// tsubame's input method: an InputMethodKit server whose controllers hand
// everything to the Rust core, which reaches the engine host through the
// launchd agent's Mach service. See docs/macos-frontend.md.

import Cocoa
import InputMethodKit

let info = Bundle.main.infoDictionary ?? [:]
guard let connection = info["InputMethodConnectionName"] as? String,
      let service = info["TsubameHostService"] as? String
else {
    FileHandle.standardError.write("tsubame: Info.plist names no connection or host service\n".data(using: .utf8)!)
    exit(1)
}

// The hash of the engine host's code, written by sign-bundle.sh when it
// signed the host: the input method accepts no other program as the host.
let hostCode = info["TsubameHostCodeHash"] as? String
if !Core.start(service: service, hostCode: hostCode) {
    NSLog("tsubame: the core did not start: Info.plist's host service, or the host's code hash (TsubameHostCodeHash, which sign-bundle.sh writes), is missing or not valid")
}
let server = IMKServer(name: connection, bundleIdentifier: Bundle.main.bundleIdentifier)
withExtendedLifetime(server) {
    NSApplication.shared.run()
}
