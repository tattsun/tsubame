// Not for main. Writes a line for every key press that macOS hands to an
// application: when, and the process it goes to. Never which key.

import CoreGraphics
import Foundation

let format = DateFormatter()
format.locale = Locale(identifier: "en_US_POSIX")
format.dateFormat = "yyyy-MM-dd HH:mm:ss.SSS"
var tap: CFMachPort?

func say(_ what: String) {
    print("\(format.string(from: Date())) \(what)")
    fflush(stdout)
}

tap = CGEvent.tapCreate(
    tap: .cgAnnotatedSessionEventTap, place: .tailAppendEventTap, options: .listenOnly,
    eventsOfInterest: CGEventMask(1 << CGEventType.keyDown.rawValue),
    callback: { _, type, event, _ in
        if type == .keyDown {
            say("\(event.getIntegerValueField(.eventTargetUnixProcessID))")
        } else {
            say("the tap was switched off")
            if let tap = tap { CGEvent.tapEnable(tap: tap, enable: true) }
        }
        return Unmanaged.passUnretained(event)
    }, userInfo: nil)
guard let tap = tap else {
    say("no tap: this program may not listen")
    exit(1)
}
CFRunLoopAddSource(CFRunLoopGetCurrent(), CFMachPortCreateRunLoopSource(nil, tap, 0), .commonModes)
say("listening")
CFRunLoopRun()
