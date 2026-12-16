// A window with one text view, for CI's typing test: writes what the view
// holds to a file whenever that changes, so that the test can read it
// without Apple events or the Accessibility permission (which a runner may
// not grant).
//
//     text-probe <output file> [slow]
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
//
// The input method's question is told from others by the frame that
// serves it in this process (InputMethodKit's attributesForCharacterIndex);
// one call stack of each kind goes to <output file>.stacks.
//
// With `slow`, the input method's question, when it comes while the view
// is handling a key, is answered after a second, and at once otherwise:
// what Terminal seemed to do when it lost keys (docs/macos-frontend.md).
//
// The window is placed at a known place, so that a screenshot shows it.

import Cocoa

/// The text view, which counts the input method's questions of where the
/// text is (`firstRect`, which InputMethodKit's question of a character's
/// line comes to), and can be slow to answer them while handling a key.
final class ProbeView: NSTextView {
    var slow = false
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
        defer { inKey = false }
        super.keyDown(with: event)
    }

    override func firstRect(forCharacterRange range: NSRange, actualRange: NSRangePointer?) -> NSRect {
        if !asking {
            let symbols = Thread.callStackSymbols
            let fromInputMethod = symbols.contains { $0.contains("attributesForCharacterIndex") }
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
    let slow: Bool
    var window: NSWindow!
    var view: ProbeView!
    var last = ""

    init(output: URL, slow: Bool) {
        self.output = output
        self.slow = slow
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        window = NSWindow(
            contentRect: NSRect(x: 120, y: slow ? 100 : 360, width: 520, height: 200),
            styleMask: [.titled], backing: .buffered, defer: false)
        window.title = slow ? "text-probe (slow)" : "text-probe"
        let scroll = NSScrollView(frame: window.contentView!.bounds)
        scroll.autoresizingMask = [.width, .height]
        view = ProbeView(frame: scroll.bounds)
        view.slow = slow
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

            """
        guard state != last else { return }
        last = state
        try? state.write(to: output, atomically: true, encoding: .utf8)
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
guard arguments.count == 2 || (arguments.count == 3 && arguments[2] == "slow") else {
    FileHandle.standardError.write("usage: text-probe <output file> [slow]\n".data(using: .utf8)!)
    exit(2)
}
let probe = Probe(output: URL(fileURLWithPath: arguments[1]), slow: arguments.count == 3)
let app = NSApplication.shared
app.setActivationPolicy(.regular)
app.delegate = probe
withExtendedLifetime(probe) { app.run() }
