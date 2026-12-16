// A window with one text view, for CI's typing test: writes what the view
// holds to a file whenever that changes, so that the test can read it
// without Apple events or the Accessibility permission (which a runner may
// not grant).
//
//     text-probe <output file>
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
//
// The window is placed at a known place, so that a screenshot shows it.

import Cocoa

final class Probe: NSObject, NSApplicationDelegate {
    let output: URL
    var window: NSWindow!
    var view: NSTextView!
    var last = ""

    init(output: URL) {
        self.output = output
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        window = NSWindow(
            contentRect: NSRect(x: 120, y: 360, width: 520, height: 200),
            styleMask: [.titled], backing: .buffered, defer: false)
        window.title = "text-probe"
        let scroll = NSScrollView(frame: window.contentView!.bounds)
        scroll.autoresizingMask = [.width, .height]
        view = NSTextView(frame: scroll.bounds)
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
            let rect = view.firstRect(
                forCharacterRange: NSRange(location: markedRange.location, length: 1),
                actualRange: &actual)
            caret = "\(Int(rect.minX)) \(Int(rect.minY)) \(Int(rect.width)) \(Int(rect.height))"
        }
        let state = """
            text=\(view.string)
            marked=\(marked)
            source=\(view.inputContext?.selectedKeyboardInputSource ?? "")
            key=\(window.isKeyWindow)
            candidate=\(candidateWindow())
            caret=\(caret)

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

guard CommandLine.arguments.count >= 2 else {
    FileHandle.standardError.write("usage: text-probe <output file>\n".data(using: .utf8)!)
    exit(2)
}
let probe = Probe(output: URL(fileURLWithPath: CommandLine.arguments[1]))
let app = NSApplication.shared
app.setActivationPolicy(.regular)
app.delegate = probe
withExtendedLifetime(probe) { app.run() }
