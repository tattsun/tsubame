// The system's list of input sources, for installing by hand and for CI:
//
//     tis register <bundle>      tell the system about an input method
//     tis list <bundle id>       its input sources and their state
//     tis enable <source id>     enable one (as System Settings does)
//     tis select <source id>     make it the current one
//     tis disable <source id>
//     tis current                the current keyboard input source
//
// Exit status 1 if the system refused or the source does not exist.

import Carbon
import Foundation

func fail(_ message: String) -> Never {
    FileHandle.standardError.write("tis: \(message)\n".data(using: .utf8)!)
    exit(1)
}

func property<T>(_ source: TISInputSource, _ key: CFString) -> T? {
    guard let raw = TISGetInputSourceProperty(source, key) else { return nil }
    return Unmanaged<AnyObject>.fromOpaque(raw).takeUnretainedValue() as? T
}

func sources(_ key: CFString, _ value: String) -> [TISInputSource] {
    let filter = [key as String: value] as CFDictionary
    guard let list = TISCreateInputSourceList(filter, true)?.takeRetainedValue() as? [TISInputSource]
    else { return [] }
    return list
}

func describe(_ source: TISInputSource) -> String {
    let id: String = property(source, kTISPropertyInputSourceID) ?? "?"
    let mode: String = property(source, kTISPropertyInputModeID) ?? "-"
    let enabled: Bool = property(source, kTISPropertyInputSourceIsEnabled) ?? false
    let selectable: Bool = property(source, kTISPropertyInputSourceIsSelectCapable) ?? false
    let selected: Bool = property(source, kTISPropertyInputSourceIsSelected) ?? false
    let name: String = property(source, kTISPropertyLocalizedName) ?? "-"
    return "\(id) mode=\(mode) enabled=\(enabled) selectable=\(selectable) selected=\(selected)"
        + " name=\(name)"
}

func one(_ id: String) -> TISInputSource {
    guard let source = sources(kTISPropertyInputSourceID, id).first else {
        fail("no input source \(id)")
    }
    return source
}

let arguments = CommandLine.arguments
guard arguments.count >= 2 else { fail("usage: see the comment at the top of tis.swift") }
switch (arguments[1], arguments.count) {
case ("register", 3):
    let status = TISRegisterInputSource(URL(fileURLWithPath: arguments[2]) as CFURL)
    if status != noErr { fail("register: status \(status)") }
case ("list", 3):
    let found = sources(kTISPropertyBundleID, arguments[2])
    if found.isEmpty { fail("no input sources of \(arguments[2])") }
    for source in found { print(describe(source)) }
case ("enable", 3):
    let status = TISEnableInputSource(one(arguments[2]))
    if status != noErr { fail("enable: status \(status)") }
case ("disable", 3):
    let status = TISDisableInputSource(one(arguments[2]))
    if status != noErr { fail("disable: status \(status)") }
case ("select", 3):
    let status = TISSelectInputSource(one(arguments[2]))
    if status != noErr { fail("select: status \(status)") }
case ("current", 2):
    guard let source = TISCopyCurrentKeyboardInputSource()?.takeRetainedValue() else {
        fail("no current input source")
    }
    print(describe(source))
default:
    fail("usage: see the comment at the top of tis.swift")
}
