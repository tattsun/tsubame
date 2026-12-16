// The Accessibility API, for CI's typing test:
//
//     ax text [<bundle id>]          the text of the focused text field or
//                                    text area of an app (default: the
//                                    active one)
//     ax front                       the bundle id of the active app
//     ax press <bundle id> <title>   press the button with that title in a
//                                    window of the app, waiting up to 10 s
//                                    for it to appear; prints the texts
//                                    around it first (what a dialog says)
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
case ("front", 1):
    print(NSWorkspace.shared.frontmostApplication?.bundleIdentifier ?? "")
case ("text", 1), ("text", 2):
    let root = app(arguments.count == 2 ? arguments[1] : nil)
    // Chromium-based apps build their accessibility tree only when asked,
    // and not at once: up to 3 s.
    AXUIElementSetAttributeValue(root, "AXManualAccessibility" as CFString, kCFBooleanTrue)
    var why = "no focused element"
    for _ in 0..<30 {
        if let raw = attribute(root, kAXFocusedUIElementAttribute),
            CFGetTypeID(raw) == AXUIElementGetTypeID()
        {
            let element = raw as! AXUIElement
            if let text = string(element, kAXValueAttribute) {
                print(text)
                exit(0)
            }
            why = "the focused \(string(element, kAXRoleAttribute) ?? "element") has no text"
        }
        usleep(100_000)
    }
    fail(why)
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
        guard let target = button else {
            usleep(100_000)
            continue
        }
        // What the dialog says: the texts under the button's parent, or
        // under its parent's parent.
        var around = target
        for _ in 0..<3 {
            guard let raw = attribute(around, kAXParentAttribute),
                CFGetTypeID(raw) == AXUIElementGetTypeID()
            else { break }
            around = raw as! AXUIElement
            var texts: [String] = []
            _ = walk(around, depth: 6) { element in
                if string(element, kAXRoleAttribute) == kAXStaticTextRole,
                    let value = string(element, kAXValueAttribute), !value.isEmpty
                {
                    texts.append(value)
                }
                return texts.count >= 10
            }
            if !texts.isEmpty {
                print("ax: the dialog says: " + texts.joined(separator: " | "))
                break
            }
        }
        let result = AXUIElementPerformAction(target, kAXPressAction as CFString)
        if result == .success {
            print("ax: pressed \(title)")
            exit(0)
        }
        // System Settings' dialog answers -25205 (action unsupported) and
        // goes away all the same: then the button is gone.
        usleep(500_000)
        let gone = !walk(root) { element in
            string(element, kAXRoleAttribute) == kAXButtonRole
                && string(element, kAXTitleAttribute) == title
        }
        if gone {
            print("ax: pressed \(title) (AXPress said \(result.rawValue), and the button is gone)")
            exit(0)
        }
        // A button some dialogs do not let be pressed this way: a click
        // in its middle instead.
        guard let position = attribute(target, kAXPositionAttribute),
            let size = attribute(target, kAXSizeAttribute)
        else { fail("pressing \(title): AXError \(result.rawValue), and it has no frame") }
        var origin = CGPoint.zero
        var extent = CGSize.zero
        AXValueGetValue(position as! AXValue, .cgPoint, &origin)
        AXValueGetValue(size as! AXValue, .cgSize, &extent)
        let middle = CGPoint(x: origin.x + extent.width / 2, y: origin.y + extent.height / 2)
        let source = CGEventSource(stateID: .hidSystemState)
        for type in [CGEventType.leftMouseDown, .leftMouseUp] {
            CGEvent(mouseEventSource: source, mouseType: type, mouseCursorPosition: middle,
                mouseButton: .left)?.post(tap: .cghidEventTap)
            usleep(50_000)
        }
        print("ax: AXPress said \(result.rawValue); clicked \(title) at \(Int(middle.x)), \(Int(middle.y))")
        exit(0)
    }
    fail("no button \(title) in \(arguments[1])")
default:
    fail("usage: see the comment at the top of ax.swift", 2)
}
