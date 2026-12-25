// Types keys into whatever has the keyboard focus, as a person would, for
// CI's end-to-end test:
//
//     type-keys <word>...
//
// Each word is typed letter by letter (a-z and -, on an ANSI keyboard's
// places), except the names space, return, escape, backspace, tab, eisu,
// kana, up and down, which press that key, and a key with modifiers before
// it, joined by + (ctrl, shift, alt, cmd: ctrl+shift+r). Keys are 50 ms
// apart, or as many as TYPE_KEYS_GAP_MS says (at least 20). Posting keys
// needs the Accessibility permission for the program that runs this.

import CoreGraphics
import Foundation

let letters: [Character: CGKeyCode] = [
    "a": 0x00, "s": 0x01, "d": 0x02, "f": 0x03, "h": 0x04, "g": 0x05, "z": 0x06,
    "x": 0x07, "c": 0x08, "v": 0x09, "b": 0x0B, "q": 0x0C, "w": 0x0D, "e": 0x0E,
    "r": 0x0F, "y": 0x10, "t": 0x11, "o": 0x1F, "u": 0x20, "i": 0x22, "p": 0x23,
    "l": 0x25, "j": 0x26, "k": 0x28, "n": 0x2D, "m": 0x2E, "-": 0x1B,
]
let named: [String: CGKeyCode] = [
    "space": 0x31, "return": 0x24, "escape": 0x35, "backspace": 0x33,
    "tab": 0x30, "eisu": 0x66, "kana": 0x68, "up": 0x7E, "down": 0x7D,
]

/// The time from one key's press to the next one's, in microseconds; each
/// key is held for 10 ms of it.
let gap = useconds_t(max(20, Int(ProcessInfo.processInfo.environment["TYPE_KEYS_GAP_MS"] ?? "") ?? 50)) * 1000

/// The modifier keys, with their places on the keyboard and their flags.
let modifiers: [String: (code: CGKeyCode, flag: CGEventFlags)] = [
    "ctrl": (0x3B, .maskControl), "shift": (0x38, .maskShift),
    "alt": (0x3A, .maskAlternate), "cmd": (0x37, .maskCommand),
]

func fail(_ message: String) -> Never {
    FileHandle.standardError.write("type-keys: \(message)\n".data(using: .utf8)!)
    exit(2)
}

/// Posts one key going down or up, then waits 10 ms. `flags` are the
/// modifiers held with it, when there are any.
func post(_ code: CGKeyCode, down: Bool, flags: CGEventFlags? = nil) {
    let source = CGEventSource(stateID: .hidSystemState)
    guard let event = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: down) else {
        fail("no event")
    }
    if let flags {
        event.flags = flags
    }
    event.post(tap: .cghidEventTap)
    usleep(10_000)
}

/// Presses `code` with the modifier keys `held`, as a person would: each
/// modifier key goes down before it and comes up after it. A key event
/// that only carries the flags leaves them held for every key after it,
/// in every application, until a modifier key comes up.
func press(_ code: CGKeyCode, with held: [(code: CGKeyCode, flag: CGEventFlags)] = []) {
    var flags: CGEventFlags = []
    for modifier in held {
        flags.insert(modifier.flag)
        post(modifier.code, down: true, flags: flags)
    }
    post(code, down: true, flags: held.isEmpty ? nil : flags)
    post(code, down: false, flags: held.isEmpty ? nil : flags)
    for modifier in held.reversed() {
        flags.remove(modifier.flag)
        post(modifier.code, down: false, flags: flags)
    }
    usleep(gap - 20_000)
}

if !CGPreflightPostEventAccess() {
    print("type-keys: this program may not post events (Accessibility); trying anyway")
}

for word in CommandLine.arguments.dropFirst() {
    if let code = named[word] {
        press(code)
        continue
    }
    if word.contains("+") {
        var parts = word.split(separator: "+").map(String.init)
        let key = parts.removeLast()
        let held = parts.map { part in
            guard let modifier = modifiers[part] else { fail("no modifier \(part)") }
            return modifier
        }
        guard let code = named[key] ?? (key.count == 1 ? letters[Character(key)] : nil) else {
            fail("no key \(key)")
        }
        press(code, with: held)
        continue
    }
    for letter in word {
        guard let code = letters[letter] else { fail("no key for \(letter)") }
        press(code)
    }
}

// The system's record of what is held follows the events a moment later.
usleep(100_000)
let stillHeld = CGEventSource.flagsState(.hidSystemState)
    .intersection([.maskControl, .maskShift, .maskAlternate, .maskCommand])
if !stillHeld.isEmpty {
    FileHandle.standardError.write(
        "type-keys: modifier keys are still held after typing (flags \(String(stillHeld.rawValue, radix: 16)))\n"
            .data(using: .utf8)!)
}
