// Prints the text of the focused text field or text area of the active
// app, through the Accessibility API, for CI's typing test in apps other
// than text-probe (TextEdit, Safari, Terminal):
//
//     ax-text
//
// Needs the Accessibility permission for the program that runs it; says so
// on standard error, with exit status 3, if it does not have it.

import ApplicationServices
import Foundation

func fail(_ message: String, _ status: Int32) -> Never {
    FileHandle.standardError.write("ax-text: \(message)\n".data(using: .utf8)!)
    exit(status)
}

if !AXIsProcessTrusted() {
    fail("no Accessibility permission", 3)
}
let system = AXUIElementCreateSystemWide()
var focusedValue: CFTypeRef?
let found = AXUIElementCopyAttributeValue(
    system, kAXFocusedUIElementAttribute as CFString, &focusedValue)
guard found == .success, let focused = focusedValue,
    CFGetTypeID(focused) == AXUIElementGetTypeID()
else {
    fail("no focused element (AXError \(found.rawValue))", 1)
}
let element = focused as! AXUIElement
var role: CFTypeRef?
AXUIElementCopyAttributeValue(element, kAXRoleAttribute as CFString, &role)
var value: CFTypeRef?
let read = AXUIElementCopyAttributeValue(element, kAXValueAttribute as CFString, &value)
guard read == .success, let text = value as? String else {
    fail("the focused \(role as? String ?? "element") has no text (AXError \(read.rawValue))", 1)
}
FileHandle.standardError.write("ax-text: \(role as? String ?? "?")\n".data(using: .utf8)!)
print(text)
