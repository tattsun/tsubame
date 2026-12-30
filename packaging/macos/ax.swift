// The Accessibility API, for CI's typing test and the settings app's
// (ci-settings.sh):
//
//     ax text [<bundle id>]          the text of the focused text field or
//                                    text area of an app (default: the
//                                    active one)
//     ax front                       the bundle id of the active app
//     ax windows                     the active app, and whose windows are on
//                                    the screen, front to back (not the menu
//                                    bar and the Dock). A question of
//                                    macOS's own can get the keys while
//                                    another app is the active one
//     ax focus [<bundle id>]         the role of the element that has the
//                                    keyboard focus in an app, and its
//                                    subrole and description if it has them
//     ax press <bundle id> <title>   press the button with that title in a
//                                    window of the app, waiting up to 10 s
//                                    for it to appear; prints the texts
//                                    around it first (what a dialog says)
//     ax title <bundle id>           the title of the app's focused window
//     ax click <bundle id> <role>    click the middle of the first element
//                                    with that role (AXTextArea, ...),
//                                    waiting up to 10 s for it to appear
//     ax window <bundle id>          the number of the app's front window,
//                                    for `screencapture -l`, waiting up to
//                                    10 s for the app and the window
//     ax texts <bundle id>           what the app's focused window says:
//                                    each text, button, switch and menu
//                                    in it, one a line, with its role
//     ax switch <bundle id> <id>     press the switch (a check box) whose
//                                    accessibility identifier is <id>,
//                                    waiting up to 10 s for it to appear,
//                                    and print its value after (0 or 1)
//     ax extras                      the menu extras (the items on the right
//                                    of the menu bar) of every running app:
//                                    its bundle id, then each extra's
//                                    identifier, description and title
//     ax menuextra <bundle id> [<text>]
//                                    open the menu of the app's menu extra
//                                    (the first, or the first whose
//                                    identifier, description or title holds
//                                    <text>), waiting up to 5 s for it, and
//                                    print the menu's items, one a line
//                                    ("item: <title>", then " (checked)"
//                                    if it has a check mark and
//                                    " (disabled)" if it cannot be chosen)
//     ax menuitem <bundle id> <title>
//                                    press the item with that title in the
//                                    open menu of the app's menu extra,
//                                    waiting up to 10 s for it to appear;
//                                    says which item was highlighted
//     ax appearance dark|light       the system's appearance, as the switch in
//                                    System Settings changes it: for
//                                    pictures. A private call, as there is no
//                                    other without Apple events; status 1
//                                    where macOS does not have it
//
// macOS asks the user before it enables an input method that is not its
// own, in a dialog of System Settings; `ax press com.apple.systempreferences
// Allow` answers it on a runner, where nobody else would.
//
// Needs the Accessibility permission for the program that runs it; exit
// status 3 if it does not have it, 1 if the app, element or button is not
// found. Gives up after 20 s whatever it is doing (40 s for press): an app
// that does not answer would otherwise hold CI's test until the job's
// time limit. Waits at most 2 s for each answer.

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
    let element = AXUIElementCreateApplication(running.processIdentifier)
    AXUIElementSetMessagingTimeout(element, 2)
    return element
}

/// The app's focused window, or its main one, waiting up to 3 s for it.
func window(_ root: AXUIElement) -> AXUIElement? {
    for _ in 0..<30 {
        if let raw = attribute(root, kAXFocusedWindowAttribute) ?? attribute(root, kAXMainWindowAttribute),
            CFGetTypeID(raw) == AXUIElementGetTypeID()
        {
            return (raw as! AXUIElement)
        }
        usleep(100_000)
    }
    return nil
}

/// The element that has the keyboard focus in the app, asking it to build
/// its accessibility tree first: Chromium-based apps build theirs only
/// when asked, and not at once (up to 3 s).
func focused(_ root: AXUIElement) -> AXUIElement? {
    AXUIElementSetAttributeValue(root, "AXManualAccessibility" as CFString, kCFBooleanTrue)
    for _ in 0..<30 {
        if let raw = attribute(root, kAXFocusedUIElementAttribute),
            CFGetTypeID(raw) == AXUIElementGetTypeID()
        {
            return (raw as! AXUIElement)
        }
        usleep(100_000)
    }
    return nil
}

let arguments = Array(CommandLine.arguments.dropFirst())
/// Clicks the middle of `element` with the mouse; where, or nil if it has
/// no frame.
func click(_ element: AXUIElement) -> CGPoint? {
    guard let position = attribute(element, kAXPositionAttribute),
        let size = attribute(element, kAXSizeAttribute)
    else { return nil }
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
    return middle
}

// SIGALRM's default action ends the program. Pressing waits 10 s for the
// button to appear, then 0.5 s to see it gone.
alarm(["press", "click", "menuextra", "menuitem", "extras"].contains(arguments.first ?? "") ? 40 : 20)
setvbuf(stdout, nil, _IOLBF, 0)

/// The app's menu extras: the items it has on the right of the menu bar.
func extras(_ root: AXUIElement) -> [AXUIElement] {
    guard let raw = attribute(root, "AXExtrasMenuBar"), CFGetTypeID(raw) == AXUIElementGetTypeID() else {
        return []
    }
    return children(raw as! AXUIElement)
}

func describe(_ element: AXUIElement) -> String {
    [kAXIdentifierAttribute, kAXDescriptionAttribute, kAXTitleAttribute]
        .map { string(element, $0) ?? "" }.joined(separator: " | ")
}

/// The items of the menu open under `extra`, or nil if none is open.
func menuItems(_ extra: AXUIElement) -> [AXUIElement]? {
    var items: [AXUIElement] = []
    _ = walk(extra, depth: 3) { element in
        if string(element, kAXRoleAttribute) == kAXMenuItemRole { items.append(element) }
        return false
    }
    return items.isEmpty ? nil : items
}

/// `find` until it gives something, `times` times 0.1 s apart.
func poll<T>(_ times: Int, _ find: () -> T?) -> T? {
    for _ in 0..<times {
        if let found = find() { return found }
        usleep(100_000)
    }
    return nil
}

if !AXIsProcessTrusted() {
    fail("no Accessibility permission", 3)
}
switch (arguments.first ?? "", arguments.count) {
case ("front", 1):
    print(NSWorkspace.shared.frontmostApplication?.bundleIdentifier ?? "")
case ("appearance", 2) where ["dark", "light"].contains(arguments[1]):
    let skyLight = "/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight"
    guard let library = dlopen(skyLight, RTLD_LAZY),
        let symbol = dlsym(library, "SLSSetAppearanceThemeLegacy")
    else { fail("macOS has no call to set the appearance") }
    typealias SetDark = @convention(c) (Bool) -> Void
    unsafeBitCast(symbol, to: SetDark.self)(arguments[1] == "dark")
case ("windows", 1):
    // The owners' names and the layers need no permission.
    let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
        as? [[String: Any]] ?? []
    var owners: [String] = []
    for info in list {
        guard let layer = info[kCGWindowLayer as String] as? Int, (0..<20).contains(layer),
            let owner = info[kCGWindowOwnerName as String] as? String
        else { continue }
        if owners.last != owner { owners.append(owner) }
    }
    print("the active application is \(NSWorkspace.shared.frontmostApplication?.bundleIdentifier ?? "none"); "
        + "the windows, front to back, are of \(owners.isEmpty ? "none" : owners.joined(separator: ", "))")
case ("focus", 1), ("focus", 2):
    guard let element = focused(app(arguments.count == 2 ? arguments[1] : nil)) else {
        fail("no focused element")
    }
    print([kAXRoleAttribute, kAXSubroleAttribute, kAXDescriptionAttribute]
        .compactMap { string(element, $0) }.filter { !$0.isEmpty }.joined(separator: " "))
case ("title", 2):
    // A window's title is the app's own, there even while a browser has not
    // built the accessibility tree of the page in it.
    let root = app(arguments[1])
    for _ in 0..<30 {
        if let raw = attribute(root, kAXFocusedWindowAttribute) ?? attribute(root, kAXMainWindowAttribute),
            CFGetTypeID(raw) == AXUIElementGetTypeID(),
            let title = string(raw as! AXUIElement, kAXTitleAttribute)
        {
            print(title)
            exit(0)
        }
        usleep(100_000)
    }
    fail("no window with a title in \(arguments[1])")
case ("text", 1), ("text", 2):
    let root = app(arguments.count == 2 ? arguments[1] : nil)
    var why = "no focused element"
    for _ in 0..<3 {
        if let element = focused(root) {
            if let text = string(element, kAXValueAttribute) {
                print(text)
                exit(0)
            }
            why = "the focused \(string(element, kAXRoleAttribute) ?? "element") has no text"
        }
        usleep(300_000)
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
        guard let middle = click(target) else {
            fail("pressing \(title): AXError \(result.rawValue), and it has no frame")
        }
        print("ax: AXPress said \(result.rawValue); clicked \(title) at \(Int(middle.x)), \(Int(middle.y))")
        exit(0)
    }
    fail("no button \(title) in \(arguments[1])")
case ("click", 3):
    let root = app(arguments[1])
    let role = arguments[2]
    for _ in 0..<100 {
        var found: AXUIElement?
        _ = walk(root) { element in
            guard string(element, kAXRoleAttribute) == role else { return false }
            found = element
            return true
        }
        if let target = found, let middle = click(target) {
            print("ax: clicked the \(role) at \(Int(middle.x)), \(Int(middle.y))")
            exit(0)
        }
        usleep(100_000)
    }
    fail("no \(role) in \(arguments[1])")
case ("window", 2):
    // The window list's numbers and owners need no permission (the
    // windows' names would need Screen Recording).
    for _ in 0..<100 {
        if let running = NSRunningApplication.runningApplications(withBundleIdentifier: arguments[1]).first,
            let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
                as? [[String: Any]]
        {
            // Front to back: the first of the app's in the normal layer
            // that is more than a sliver.
            let found = list.first { info in
                guard (info[kCGWindowOwnerPID as String] as? pid_t) == running.processIdentifier,
                    (info[kCGWindowLayer as String] as? Int) == 0,
                    let bounds = info[kCGWindowBounds as String] as? [String: Any],
                    let height = bounds["Height"] as? Double, height > 100
                else { return false }
                return true
            }
            if let number = found?[kCGWindowNumber as String] as? Int {
                print(number)
                exit(0)
            }
        }
        usleep(100_000)
    }
    fail("no window of \(arguments[1]) on screen")
case ("texts", 2):
    guard let front = window(app(arguments[1])) else { fail("no window in \(arguments[1])") }
    _ = walk(front, depth: 40) { element in
        let role = string(element, kAXRoleAttribute) ?? ""
        let words: [String?]
        switch role {
        case kAXStaticTextRole, kAXTextFieldRole, kAXTextAreaRole:
            words = [string(element, kAXValueAttribute)]
        case kAXButtonRole, kAXPopUpButtonRole, kAXCheckBoxRole, kAXRadioButtonRole, kAXMenuButtonRole:
            let value = attribute(element, kAXValueAttribute).map { "\($0)" }
            words = [string(element, kAXTitleAttribute), string(element, kAXDescriptionAttribute), value]
        default:
            words = []
        }
        let text = words.compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " | ")
        if !text.isEmpty {
            print("\(role): \(text.replacingOccurrences(of: "\n", with: " / "))")
        }
        return false
    }
case ("switch", 3):
    let root = app(arguments[1])
    let identifier = arguments[2]
    for _ in 0..<100 {
        var found: AXUIElement?
        _ = walk(root, depth: 40) { element in
            guard string(element, kAXRoleAttribute) == kAXCheckBoxRole,
                string(element, kAXIdentifierAttribute) == identifier
            else { return false }
            found = element
            return true
        }
        guard let target = found else {
            usleep(100_000)
            continue
        }
        let result = AXUIElementPerformAction(target, kAXPressAction as CFString)
        guard result == .success else { fail("pressing \(identifier): AXError \(result.rawValue)") }
        usleep(300_000)
        print(attribute(target, kAXValueAttribute).map { "\($0)" } ?? "")
        exit(0)
    }
    fail("no switch \(identifier) in \(arguments[1])")
case ("extras", 1):
    for running in NSWorkspace.shared.runningApplications {
        let root = AXUIElementCreateApplication(running.processIdentifier)
        AXUIElementSetMessagingTimeout(root, 0.5)
        for extra in extras(root) {
            print("\(running.bundleIdentifier ?? "pid \(running.processIdentifier)"): \(describe(extra))")
        }
    }
case ("menuextra", 2), ("menuextra", 3):
    let root = app(arguments[1])
    let text = arguments.count == 3 ? arguments[2] : nil
    let found = poll(50) { () -> AXUIElement? in
        let all = extras(root)
        guard let text else { return all.first }
        return all.first { describe($0).localizedCaseInsensitiveContains(text) }
    }
    guard let extra = found else { fail("no menu extra\(text.map { " with \($0)" } ?? "") in \(arguments[1])") }
    print("extra: \(describe(extra))")
    // Pressing may not return until the menu closes again: the messaging
    // time-out (2 s) ends the wait, and the menu stays open.
    let result = AXUIElementPerformAction(extra, kAXPressAction as CFString)
    var opened = poll(30) { menuItems(extra) }
    if opened == nil {
        print("ax: AXPress said \(result.rawValue), and no menu opened: a click instead")
        _ = click(extra)
        opened = poll(20) { menuItems(extra) }
    }
    guard let items = opened else { fail("the menu of \(arguments[1])'s menu extra did not open") }
    for item in items {
        let checked = (string(item, kAXMenuItemMarkCharAttribute) ?? "").isEmpty ? "" : " (checked)"
        let disabled = (attribute(item, kAXEnabledAttribute) as? Bool) == false ? " (disabled)" : ""
        print("item: \(string(item, kAXTitleAttribute) ?? "")\(checked)\(disabled)")
    }
case ("menuitem", 3):
    let root = app(arguments[1])
    let title = arguments[2]
    let found = poll(100) { () -> AXUIElement? in
        for extra in extras(root) {
            if let item = menuItems(extra)?.first(where: { string($0, kAXTitleAttribute) == title }) {
                return item
            }
        }
        return nil
    }
    guard let item = found else { fail("no item \(title) in an open menu of \(arguments[1])") }
    if let menu = attribute(item, kAXParentAttribute), CFGetTypeID(menu) == AXUIElementGetTypeID() {
        let highlighted = children(menu as! AXUIElement).first { (attribute($0, kAXSelectedAttribute) as? Bool) == true }
        print("ax: the highlighted item: \(highlighted.flatMap { string($0, kAXTitleAttribute) } ?? "none")")
    }
    let result = AXUIElementPerformAction(item, kAXPressAction as CFString)
    print("ax: pressed \(title) (AXPress said \(result.rawValue))")
default:
    fail("usage: see the comment at the top of ax.swift", 2)
}
