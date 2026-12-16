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

if !Core.start(service: service) {
    FileHandle.standardError.write("tsubame: the core did not start\n".data(using: .utf8)!)
}
let server = IMKServer(name: connection, bundleIdentifier: Bundle.main.bundleIdentifier)
withExtendedLifetime(server) {
    NSApplication.shared.run()
}
