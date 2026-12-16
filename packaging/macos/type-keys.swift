// Types keys into whatever has the keyboard focus, as a person would, for
// CI's end-to-end test:
//
//     type-keys <word>...
//
// Each word is typed letter by letter (a-z and -, on an ANSI keyboard's
// places), except the names space, return, escape, backspace, eisu and
// kana, which press that key, and a key with modifiers before it, joined
// by + (ctrl, shift, alt, cmd: ctrl+shift+r). Keys are 50 ms apart, or as many as
// TYPE_KEYS_GAP_MS says (at least 20). Posting keys needs the Accessibility
// permission for the program that runs this.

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
    "eisu": 0x66, "kana": 0x68,
]

/// The time from one key's press to the next one's, in microseconds; each
/// key is held for 10 ms of it.
let gap = useconds_t(max(20, Int(ProcessInfo.processInfo.environment["TYPE_KEYS_GAP_MS"] ?? "") ?? 50)) * 1000

let modifiers: [String: CGEventFlags] = [
    "ctrl": .maskControl, "shift": .maskShift, "alt": .maskAlternate, "cmd": .maskCommand,
]

func press(_ code: CGKeyCode, flags: CGEventFlags = []) {
    let source = CGEventSource(stateID: .hidSystemState)
    for down in [true, false] {
        guard let event = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: down) else {
            FileHandle.standardError.write("type-keys: no event\n".data(using: .utf8)!)
            exit(1)
        }
        if !flags.isEmpty {
            event.flags = flags
        }
        event.post(tap: .cghidEventTap)
        usleep(10_000)
    }
    usleep(gap - 20_000)
}

if !CGPreflightPostEventAccess() {
    print("type-keys: this program may not post events (Accessibility); trying anyway")
}
func fail(_ message: String) -> Never {
    FileHandle.standardError.write("type-keys: \(message)\n".data(using: .utf8)!)
    exit(2)
}

for word in CommandLine.arguments.dropFirst() {
    if let code = named[word] {
        press(code)
        continue
    }
    if word.contains("+") {
        var parts = word.split(separator: "+").map(String.init)
        let key = parts.removeLast()
        var flags: CGEventFlags = []
        for part in parts {
            guard let flag = modifiers[part] else { fail("no modifier \(part)") }
            flags.insert(flag)
        }
        guard let code = named[key] ?? (key.count == 1 ? letters[Character(key)] : nil) else {
            fail("no key \(key)")
        }
        press(code, flags: flags)
        continue
    }
    for letter in word {
        guard let code = letters[letter] else {
            FileHandle.standardError.write("type-keys: no key for \(letter)\n".data(using: .utf8)!)
            exit(2)
        }
        press(code)
    }
}
