// The Accessibility API, for CI's typing test:
//
//     ax text [<bundle id>]          the text of the focused text field or
//                                    text area of an app (default: the
//                                    active one)
//     ax press <bundle id> <title>   press the button with that title in a
//                                    window of the app, waiting up to 10 s
//                                    for it to appear
//     ax dump <bundle id>            the texts and buttons of the app's
//                                    dialogs and sheets
//
// macOS asks the user before it enables an input method that is not its
// own, in a dialog of System Settings; `ax press com.apple.systempreferences
// Allow` answers it on a runner, where nobody else would.
//
// Needs the Accessibility permission for the program that runs it; exit
// status 3 if it does not have it, 1 if the app, element or button is not
// found.

import AppKit
import ApplicationServices

func fail(_ message: String, _ status: Int32 = 1) -> Never {
    FileHandle.standardError.write("ax: \(message)\n".data(using: .utf8)!)
    exit(status)
}

func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    var value: CFTypeRef?
    guard AXUIElementCopyAttributeValue(element, name as CFString, &value) == .success else {
        return nil
    }
    return value
}

func string(_ element: AXUIElement, _ name: String) -> String? {
    attribute(element, name) as? String
}

func children(_ element: AXUIElement) -> [AXUIElement] {
    attribute(element, kAXChildrenAttribute) as? [AXUIElement] ?? []
}

/// Every element under `root`, depth first, to `depth` levels.
func walk(_ root: AXUIElement, depth: Int = 14, _ visit: (AXUIElement) -> Bool) -> Bool {
    if visit(root) { return true }
    guard depth > 0 else { return false }
    for child in children(root) where walk(child, depth: depth - 1, visit) {
        return true
    }
    return false
}

func app(_ bundleID: String?) -> AXUIElement {
    let found: NSRunningApplication?
    if let bundleID {
        found = NSRunningApplication.runningApplications(withBundleIdentifier: bundleID).first
    } else {
        found = NSWorkspace.shared.frontmostApplication
    }
    guard let running = found else { fail("\(bundleID ?? "no active app") is not running") }
    return AXUIElementCreateApplication(running.processIdentifier)
}

if !AXIsProcessTrusted() {
    fail("no Accessibility permission", 3)
}
let arguments = Array(CommandLine.arguments.dropFirst())
switch (arguments.first ?? "", arguments.count) {
case ("text", 1), ("text", 2):
    let root = app(arguments.count == 2 ? arguments[1] : nil)
    guard let raw = attribute(root, kAXFocusedUIElementAttribute),
        CFGetTypeID(raw) == AXUIElementGetTypeID()
    else { fail("no focused element") }
    let element = raw as! AXUIElement
    guard let text = string(element, kAXValueAttribute) else {
        fail("the focused \(string(element, kAXRoleAttribute) ?? "element") has no text")
    }
    print(text)
case ("press", 3):
    let root = app(arguments[1])
    let title = arguments[2]
    for _ in 0..<100 {
        var button: AXUIElement?
        _ = walk(root) { element in
            guard string(element, kAXRoleAttribute) == kAXButtonRole,
                string(element, kAXTitleAttribute) == title
                    || string(element, kAXDescriptionAttribute) == title
            else { return false }
            button = element
            return true
        }
        if let button {
            let result = AXUIElementPerformAction(button, kAXPressAction as CFString)
            guard result == .success else { fail("pressing \(title): AXError \(result.rawValue)") }
            print("ax: pressed \(title)")
            exit(0)
        }
        usleep(100_000)
    }
    fail("no button \(title) in \(arguments[1])")
case ("dump", 2):
    // Only what is in dialogs and sheets: System Settings' own window
    // holds hundreds of texts.
    var lines: [String] = []
    func dump(_ element: AXUIElement, depth: Int, inDialog: Bool) {
        guard depth > 0, lines.count < 100 else { return }
        let role = string(element, kAXRoleAttribute) ?? ""
        let subrole = string(element, kAXSubroleAttribute) ?? ""
        var dialog = inDialog
        if role == kAXSheetRole || (role == kAXWindowRole && subrole != kAXStandardWindowSubrole) {
            dialog = true
            lines.append("\(role) \(subrole): \(string(element, kAXTitleAttribute) ?? "")")
        }
        if dialog, role == kAXStaticTextRole, let value = string(element, kAXValueAttribute) {
            lines.append("  text: \(value)")
        }
        if dialog, role == kAXButtonRole {
            lines.append("  button: \(string(element, kAXTitleAttribute) ?? "")")
        }
        for child in children(element) {
            dump(child, depth: depth - 1, inDialog: dialog)
        }
    }
    dump(app(arguments[1]), depth: 14, inDialog: false)
    print(lines.isEmpty ? "ax: no dialog" : lines.joined(separator: "\n"))
default:
    fail("usage: see the comment at the top of ax.swift", 2)
}
