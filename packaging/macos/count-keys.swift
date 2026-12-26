// Writes a line for every key press that macOS hands to an application:
// when, and the process it goes to, never which key. For CI's typing test
// (ci-typing.sh): when a word is not whole in an application, it says
// whether macOS handed over as many presses as were typed.
//
//     count-keys
//
//     <date> <time> <process id>
//
// The time is as `log show` writes it. Only listens. Without the
// permission to, it says so and ends, without having macOS ask for it: a
// question of macOS's own could take the keys the test types.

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

guard CGPreflightListenEventAccess() else {
    say("not counting: this program may not listen")
    exit(1)
}
tap = CGEvent.tapCreate(
    tap: .cgAnnotatedSessionEventTap, place: .tailAppendEventTap, options: .listenOnly,
    eventsOfInterest: CGEventMask(1 << CGEventType.keyDown.rawValue),
    callback: { _, type, event, _ in
        if type == .keyDown {
            say("\(event.getIntegerValueField(.eventTargetUnixProcessID))")
        } else {
            // macOS switches a tap off that is slow to answer.
            say("not counting for a moment: macOS switched it off")
            if let tap { CGEvent.tapEnable(tap: tap, enable: true) }
        }
        return Unmanaged.passUnretained(event)
    }, userInfo: nil)
guard let tap else {
    say("not counting: macOS gave nothing to listen with")
    exit(1)
}
CFRunLoopAddSource(CFRunLoopGetCurrent(), CFMachPortCreateRunLoopSource(nil, tap, 0), .commonModes)
say("counting")
CFRunLoopRun()
