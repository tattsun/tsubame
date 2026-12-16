// A window with one text view, for CI's typing test: writes what the view
// holds to a file whenever that changes, so that the test can read it
// without Apple events or the Accessibility permission (which a runner may
// not grant).
//
//     text-probe <output file> [slow | hostile | secure | secure-later | self]
//
// Built into a small app bundle by ci-typing.sh and started with open(1),
// so that it becomes the active app as a person's app would. The file has
// one line each:
//
//     text=<everything in the view, the marked text included>
//     marked=<the marked text, or nothing>
//     source=<the input source the view's input context has selected>
//     key=<whether the window is the key window>
//     candidate=<x y width height of the first window the input method
//                shows, in screen points, or nothing>
//     caret=<x y width height of the marked text's first character>
//     asked=<how often the input method asked where the text is while
//            the view was handling a key> <how often at other times>
//            <how often something else in the process asked, while the
//            view was handling a key>
//     hostile=<how many selections and how many line rectangles that
//              cannot be were given to the input method>
//     secure=<whether secure input is on>
//     marks=<how many times the view has had marked text>
//     fed=<how the probe last handed on keys of its own>:<for each key,
//         with handleEvent: 1 if the input context took it, 0 if not;
//         otherwise + once it was handed on>
//
// The input method's question is told from others by the frame that
// serves it in this process (InputMethodKit's attributesForCharacterIndex);
// one call stack of each kind goes to <output file>.stacks.
//
// With `slow`, the input method's question, when it comes while the view
// is handling a key, is answered after a second, and at once otherwise:
// what Terminal seemed to do when it lost keys (docs/macos-frontend.md).
//
// With `hostile`, the view answers as an application that wants to end
// the input method would: a line rectangle that cannot be one (not
// finite, inverted, as tall as nothing on any screen) to every question
// of where the text is, and a selection that cannot be one (an overflow,
// a negative location, a negative length) to its questions of the
// selection while a key with Control held is handled (Kotoeri's
// reconversion key, Control-Shift-R).
//
// With `secure`, secure input is turned on before the window opens, as a
// password field does, and SIGUSR1 turns it off and on again. With
// `secure-later`, it is off when the window opens, and SIGUSR1 turns it on
// and off: as when a password field takes the focus while something is
// being typed.
//
// With `self`, SIGUSR2 has the probe make key events of its own (s, a, k,
// a, n, a, w, o, Tab) and hand them on, as an application could that
// wants the input method to convert, or to suggest, what it chooses. How
// is read from <output file>.method at each signal: `handleEvent` gives
// them to the view's input context (NSTextInputContext.handleEvent),
// `postEvent` puts them in the application's own event queue
// (NSApp.postEvent), `sendEvent` gives them to the window
// (NSWindow.sendEvent), `postToPid` posts them to the probe's own process
// as Quartz events (CGEventPostToPid(getpid())). None of them may reach
// the input method.
//
// The window is placed at a known place, so that a screenshot shows it.

import Carbon
import Cocoa

/// The selections a hostile view gives, one after another: the end
/// overflows; a negative location (an NSUInteger above Int.max); a
/// negative length.
let hostileSelections = [
    NSRange(location: 1 << 62, length: 1 << 62),
    NSRange(location: -5, length: 0),
    NSRange(location: 2, length: -10),
]

/// The line rectangles a hostile view gives, one after another.
let hostileLines = [
    NSRect(x: CGFloat.nan, y: CGFloat.nan, width: 2, height: 20),
    NSRect(x: 300, y: CGFloat.infinity, width: 2, height: 20),
    NSRect(x: 300, y: 300, width: 2, height: 1e300),
    NSRect(x: 300, y: 300, width: -1e9, height: -1e9),
]

/// Has `selectedRange` of `ProbeView` give the hostile selections: added
/// through the Objective-C runtime, over NSTextView's, which Swift names
/// both as a property and as a method.
func answerSelections() {
    let selector = NSSelectorFromString("selectedRange")
    guard let method = class_getInstanceMethod(NSTextView.self, selector) else { return }
    typealias Getter = @convention(c) (AnyObject, Selector) -> NSRange
    let original = unsafeBitCast(method_getImplementation(method), to: Getter.self)
    let replacement: @convention(block) (AnyObject) -> NSRange = { object in
        if let view = object as? ProbeView, let range = view.hostileSelection() {
            return range
        }
        return original(object, selector)
    }
    _ = class_addMethod(
        ProbeView.self, selector, imp_implementationWithBlock(replacement),
        method_getTypeEncoding(method))
}

/// The text view, which counts the input method's questions of where the
/// text is (`firstRect`, which InputMethodKit's question of a character's
/// line comes to), and can be slow to answer them while handling a key.
final class ProbeView: NSTextView {
    var slow = false
    var hostile = false
    /// A key with Control held is being handled.
    private var controlKey = false
    private(set) var selectionsGiven = 0
    private(set) var linesGiven = 0
    /// Where one call stack of each kind of question is written.
    var stacks: URL?
    /// The probe's own questions, which are not counted.
    var asking = false
    private var inKey = false
    private var written = Set<String>()
    private(set) var askedInKey = 0
    private(set) var askedOtherwise = 0
    private(set) var othersInKey = 0

    override func keyDown(with event: NSEvent) {
        inKey = true
        controlKey = event.modifierFlags.contains(.control)
        defer {
            inKey = false
            controlKey = false
        }
        super.keyDown(with: event)
    }

    /// The next hostile selection, for the input method's question of the
    /// selection while a key with Control held is handled; nil for any
    /// other question. That question is told by InputMethodKit's frame that
    /// serves it (imkxpc_selectedRange...); one call stack of each other
    /// question through InputMethodKit in such a key is written down.
    func hostileSelection() -> NSRange? {
        guard hostile, controlKey, !asking else { return nil }
        let symbols = Thread.callStackSymbols
        guard symbols.contains(where: { $0.contains("imkxpc_selectedRange") }) else {
            if symbols.contains(where: { $0.contains("IMKInputSession") }) {
                write(symbols, as: "a question of the selection through InputMethodKit, not answered")
            }
            return nil
        }
        write(symbols, as: "the input method's question of the selection, answered with one that cannot be")
        let range = hostileSelections[selectionsGiven % hostileSelections.count]
        selectionsGiven += 1
        return range
    }

    override func firstRect(forCharacterRange range: NSRange, actualRange: NSRangePointer?) -> NSRect {
        if !asking {
            let symbols = Thread.callStackSymbols
            let fromInputMethod = symbols.contains { $0.contains("attributesForCharacterIndex") }
            if hostile && fromInputMethod {
                write(symbols, as: "the input method, answered with a rectangle that cannot be")
                let line = hostileLines[linesGiven % hostileLines.count]
                linesGiven += 1
                return line
            }
            switch (fromInputMethod, inKey) {
            case (true, true):
                askedInKey += 1
                write(symbols, as: "the input method, while handling a key")
                if slow {
                    Thread.sleep(forTimeInterval: 1)
                }
            case (true, false):
                askedOtherwise += 1
                write(symbols, as: "the input method, at another time")
            case (false, true):
                othersInKey += 1
                write(symbols, as: "something else, while handling a key")
            case (false, false):
                write(symbols, as: "something else, at another time")
            }
        }
        return super.firstRect(forCharacterRange: range, actualRange: actualRange)
    }

    private func write(_ symbols: [String], as kind: String) {
        guard let stacks = stacks, written.insert(kind).inserted else { return }
        let text = "--- \(kind)\n" + symbols.joined(separator: "\n") + "\n"
        guard let data = text.data(using: .utf8) else { return }
        if let handle = try? FileHandle(forWritingTo: stacks) {
            handle.seekToEndOfFile()
            handle.write(data)
            try? handle.close()
        } else {
            try? data.write(to: stacks)
        }
    }
}

final class Probe: NSObject, NSApplicationDelegate {
    let output: URL
    let mode: String
    var window: NSWindow!
    var view: ProbeView!
    var last = ""
    /// Times the view had marked text, and whether it had at the last look.
    var marks = 0
    var marked = false
    /// SIGUSR1, in the `secure` modes.
    var toggle: DispatchSourceSignal?
    /// SIGUSR2, in `self` mode, and how the keys were last handed on (the
    /// `fed=` line).
    var feed: DispatchSourceSignal?
    var fed = ""

    init(output: URL, mode: String) {
        self.output = output
        self.mode = mode
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        if mode.hasPrefix("secure") {
            if mode == "secure" {
                // Before the window opens, as a password field that has
                // the focus when its window does.
                EnableSecureEventInput()
            }
            signal(SIGUSR1, SIG_IGN)
            let source = DispatchSource.makeSignalSource(signal: SIGUSR1, queue: .main)
            source.setEventHandler {
                if IsSecureEventInputEnabled() {
                    DisableSecureEventInput()
                } else {
                    EnableSecureEventInput()
                }
            }
            source.resume()
            toggle = source
        }
        if mode == "hostile" {
            answerSelections()
        }
        if mode == "self" {
            signal(SIGUSR2, SIG_IGN)
            let source = DispatchSource.makeSignalSource(signal: SIGUSR2, queue: .main)
            source.setEventHandler { [weak self] in self?.feedKeys() }
            source.resume()
            feed = source
        }
        let y: CGFloat = mode == "" ? 360 : 100
        window = NSWindow(
            contentRect: NSRect(x: 120, y: y, width: 520, height: 200),
            styleMask: [.titled], backing: .buffered, defer: false)
        window.title = mode == "" ? "text-probe" : "text-probe (\(mode))"
        let scroll = NSScrollView(frame: window.contentView!.bounds)
        scroll.autoresizingMask = [.width, .height]
        view = ProbeView(frame: scroll.bounds)
        view.slow = mode == "slow"
        view.hostile = mode == "hostile"
        view.stacks = URL(fileURLWithPath: output.path + ".stacks")
        view.autoresizingMask = [.width]
        view.font = .systemFont(ofSize: 20)
        view.isAutomaticSpellingCorrectionEnabled = false
        view.isAutomaticTextReplacementEnabled = false
        view.isAutomaticQuoteSubstitutionEnabled = false
        view.isAutomaticTextCompletionEnabled = false
        view.isContinuousSpellCheckingEnabled = false
        scroll.documentView = view
        window.contentView = scroll
        window.makeKeyAndOrderFront(nil)
        window.makeFirstResponder(view)
        NSApp.activate(ignoringOtherApps: true)
        Timer.scheduledTimer(withTimeInterval: 0.05, repeats: true) { [weak self] _ in
            self?.write()
        }
    }

    func write() {
        let string = view.string as NSString
        let markedRange = view.markedRange()
        let marked = view.hasMarkedText() ? string.substring(with: markedRange) : ""
        if view.hasMarkedText() && !self.marked {
            marks += 1
        }
        self.marked = view.hasMarkedText()
        var caret = ""
        if view.hasMarkedText() {
            var actual = NSRange()
            view.asking = true
            let rect = view.firstRect(
                forCharacterRange: NSRange(location: markedRange.location, length: 1),
                actualRange: &actual)
            view.asking = false
            caret = "\(Int(rect.minX)) \(Int(rect.minY)) \(Int(rect.width)) \(Int(rect.height))"
        }
        let state = """
            text=\(view.string)
            marked=\(marked)
            source=\(view.inputContext?.selectedKeyboardInputSource ?? "")
            key=\(window.isKeyWindow)
            candidate=\(candidateWindow())
            caret=\(caret)
            asked=\(view.askedInKey) \(view.askedOtherwise) \(view.othersInKey)
            hostile=\(view.selectionsGiven) \(view.linesGiven)
            secure=\(IsSecureEventInputEnabled())
            marks=\(marks)
            fed=\(fed)

            """
        guard state != last else { return }
        last = state
        try? state.write(to: output, atomically: true, encoding: .utf8)
    }

    /// The keys of `self` mode, one every 150 ms: a key's press, then its
    /// release, as from the keyboard, handed on the way <output>.method
    /// names (`handleEvent` if it names none).
    func feedKeys() {
        let keys: [(UInt16, String)] = [
            (0x01, "s"), (0x00, "a"), (0x28, "k"), (0x00, "a"), (0x2D, "n"), (0x00, "a"),
            (0x0D, "w"), (0x1F, "o"), (0x30, "\t"),
        ]
        let named = (try? String(contentsOf: URL(fileURLWithPath: output.path + ".method"), encoding: .utf8))?
            .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let how = ["handleEvent", "postEvent", "sendEvent", "postToPid"].contains(named) ? named : "handleEvent"
        fed = "\(how):"
        write()
        for (at, key) in keys.enumerated() {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.15 * Double(at)) { [weak self] in
                guard let self = self else { return }
                if how == "postToPid" {
                    // As the window server would deliver them, but from
                    // the probe itself, to itself.
                    let source = CGEventSource(stateID: .hidSystemState)
                    var units = Array(key.1.utf16)
                    for down in [true, false] {
                        guard let event = CGEvent(keyboardEventSource: source, virtualKey: key.0, keyDown: down)
                        else { continue }
                        event.keyboardSetUnicodeString(stringLength: units.count, unicodeString: &units)
                        event.postToPid(getpid())
                    }
                    self.fed += "+"
                    return
                }
                for type in [NSEvent.EventType.keyDown, .keyUp] {
                    guard let event = NSEvent.keyEvent(
                        with: type, location: .zero, modifierFlags: [],
                        timestamp: ProcessInfo.processInfo.systemUptime,
                        windowNumber: self.window.windowNumber, context: nil,
                        characters: key.1, charactersIgnoringModifiers: key.1,
                        isARepeat: false, keyCode: key.0)
                    else { continue }
                    switch how {
                    case "postEvent":
                        NSApp.postEvent(event, atStart: false)
                        if type == .keyDown { self.fed += "+" }
                    case "sendEvent":
                        self.window.sendEvent(event)
                        if type == .keyDown { self.fed += "+" }
                    default:
                        let taken = self.view.inputContext?.handleEvent(event) ?? false
                        if type == .keyDown { self.fed += taken ? "1" : "0" }
                    }
                }
            }
        }
    }

    /// The bounds of the input method's first on-screen window, in the
    /// coordinates AppKit uses (origin at the bottom left of the main
    /// screen). The window list gives owners and bounds without the
    /// Screen Recording permission; only titles need it.
    func candidateWindow() -> String {
        let options: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
        guard let list = CGWindowListCopyWindowInfo(options, kCGNullWindowID) as? [[String: Any]]
        else { return "" }
        for info in list where info[kCGWindowOwnerName as String] as? String == "tsubame" {
            guard let bounds = info[kCGWindowBounds as String] as? NSDictionary,
                let rect = CGRect(dictionaryRepresentation: bounds)
            else { continue }
            let height = NSScreen.screens.first?.frame.height ?? 0
            return "\(Int(rect.minX)) \(Int(height - rect.maxY)) \(Int(rect.width)) \(Int(rect.height))"
        }
        return ""
    }
}

let arguments = CommandLine.arguments
let modes = ["slow", "hostile", "secure", "secure-later", "self"]
guard arguments.count == 2 || (arguments.count == 3 && modes.contains(arguments[2])) else {
    FileHandle.standardError.write(
        "usage: text-probe <output file> [slow | hostile | secure | secure-later | self]\n".data(using: .utf8)!)
    exit(2)
}
let probe = Probe(output: URL(fileURLWithPath: arguments[1]), mode: arguments.count == 3 ? arguments[2] : "")
let app = NSApplication.shared
app.setActivationPolicy(.regular)
app.delegate = probe
withExtendedLifetime(probe) { app.run() }
