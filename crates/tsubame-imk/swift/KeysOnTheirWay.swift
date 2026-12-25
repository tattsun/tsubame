// Whether a key has been pressed that has not come to the input method
// yet: the application then has it, or is about to, and a question put to
// the application now would be answered while it handles that key
// (CandidateWindow.swift).
//
// All that is read of keys that have not come is when the last one went
// down, as the system says it to any program (`KeyTime`): not which key,
// and nothing that needs the user's permission. Where that time cannot be
// read or cannot be right, or the key it told of did not come, nothing is
// waited for.

import Foundation

/// Times are in seconds of the system's uptime (the clock of
/// `NSEvent.timestamp`).
struct KeysOnTheirWay {
    /// The longest a question is held back, however many keys come.
    static let longest: TimeInterval = 0.25
    /// The time in a key's event is not quite the system's: it can be when
    /// the application passed the key on, a millisecond or two after it went
    /// down, or a little before. Two times closer than this are the same
    /// key's: keys follow each other more slowly.
    static let sameKey: TimeInterval = 0.02
    /// The system's time of one key, read twice, is the same to this.
    static let sameTime: TimeInterval = 0.002

    /// When the last key that came was pressed: the later of the two times.
    private var last: TimeInterval = 0
    /// Since when a question has been held back.
    private(set) var held: TimeInterval?
    /// A key has come since then.
    private var came = false
    /// Whether the system's time is used: not after it told of a key that
    /// did not come, until the next activation.
    private(set) var trusted = true

    /// An application was activated: the system's time is used again.
    mutating func activated() {
        trusted = true
        held = nil
    }

    /// A key came at `now` that was pressed at `pressed`, as its event
    /// says; `system` is when a key last went down, as the system says.
    mutating func keyCame(pressed: TimeInterval, system: TimeInterval?, now: TimeInterval) {
        came = true
        let event = pressed <= now && now - pressed < KeysOnTheirWay.longest ? pressed : now
        if let system = system, system > event, system - event < KeysOnTheirWay.sameKey {
            last = system
        } else {
            last = event
        }
    }

    /// The question is due at `now`: whether it has to be held back for a
    /// key that has not come.
    mutating func hold(system: TimeInterval?, now: TimeInterval) -> Bool {
        let expected: Bool
        if trusted, let system = system, system <= now {
            expected = system > last + KeysOnTheirWay.sameTime && now - system < KeysOnTheirWay.longest
        } else {
            expected = false
        }
        if held == nil {
            guard expected else { return false }
            held = now
            came = false
            return true
        }
        if expected, let since = held, now - since < KeysOnTheirWay.longest {
            return true
        }
        if !came {
            trusted = false
        }
        held = nil
        return false
    }

    /// There is nothing to ask about any more.
    mutating func forget() {
        held = nil
    }
}
