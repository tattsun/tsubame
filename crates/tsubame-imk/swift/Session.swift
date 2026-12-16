// What the input method does with the core's replies: insert and mark
// text in the client, switch its input mode, poll when asked. One session
// for the whole process (InputMethodKit makes a controller per client and
// keeps them all); it remembers the client typed into at the moment.

import Carbon
import Cocoa
import InputMethodKit

final class Session {
    static let shared = Session()

    /// The client typed into, and its controller.
    private var client: IMKTextInput?
    private weak var controller: IMKInputController?
    /// Whether the client's application runs in App Sandbox (or that
    /// could not be told), asked when it became the client, and its bundle
    /// identifier.
    private var sandboxed = true
    private var clientID = ""
    /// The mode the client was last told, or told us.
    private var mode: String?
    private var pollTimer: Timer?

    private static let notFound = NSRange(location: NSNotFound, length: NSNotFound)

    private func same(_ a: IMKTextInput?, _ b: IMKTextInput) -> Bool {
        guard let a = a else { return false }
        return (a as AnyObject) === (b as AnyObject)
    }

    // MARK: Calls from the controllers

    func activate(client: IMKTextInput, controller: IMKInputController) {
        self.client = client
        self.controller = controller
        sandboxed = ClientSandbox.sandboxed(client)
        clientID = client.bundleIdentifier() ?? ""
        mode = Session.currentModeID()
        let reply = Core.activate(mode: mode, secure: IsSecureEventInputEnabled(), sandboxed: sandboxed)
        apply(reply, client: client, controller: controller)
    }

    func deactivate(client: IMKTextInput, controller: IMKInputController) {
        // What is shown stays in the client that is left.
        apply(Core.finish(), client: client, controller: controller)
        pollTimer?.invalidate()
        pollTimer = nil
        CandidateWindow.shared.hide()
        if same(self.client, client) {
            self.client = nil
        }
    }

    func finish(client: IMKTextInput, controller: IMKInputController) {
        apply(Core.finish(), client: client, controller: controller)
    }

    func key(_ event: NSEvent, client: IMKTextInput, controller: IMKInputController) -> Bool {
        if !same(self.client, client) {
            // A key with no activation before it, for another client.
            sandboxed = ClientSandbox.sandboxed(client)
            clientID = client.bundleIdentifier() ?? ""
        }
        ClientSandbox.noteOrigin(event, client: clientID)
        self.client = client
        self.controller = controller
        let chars = event.characters(byApplyingModifiers: event.modifierFlags.intersection([.shift, .capsLock]))
            ?? event.characters ?? ""
        guard let reply = Core.key(
            code: event.keyCode,
            modifiers: UInt64(event.modifierFlags.rawValue),
            chars: chars,
            jis: Session.isJIS(event),
            // Asked for every key: a terminal turns it on at a password
            // prompt, with no new activation.
            secure: IsSecureEventInputEnabled(),
            sandboxed: sandboxed
        ) else {
            return false
        }
        apply(reply, client: client, controller: controller)
        // What a key's release does elsewhere, once the client has had it.
        DispatchQueue.main.async { [weak self] in
            self?.afterKey()
        }
        return reply.eaten
    }

    func selectMode(_ mode: String, client: IMKTextInput, controller: IMKInputController) {
        self.mode = mode
        apply(Core.selectMode(mode), client: client, controller: controller)
    }

    /// A click on entry `index` of the candidate window.
    func choose(_ index: Int) {
        guard let client = client, let controller = controller else { return }
        apply(Core.choose(index), client: client, controller: controller)
    }

    private func afterKey() {
        guard let client = client, let controller = controller else { return }
        apply(Core.afterKey(), client: client, controller: controller)
    }

    private func poll() {
        pollTimer = nil
        guard let client = client, let controller = controller else { return }
        apply(Core.poll(), client: client, controller: controller)
    }

    // MARK: Replies

    /// Does what `reply` says to `client`. `base`: where the text given to a
    /// reconversion starts in the client's document.
    private func apply(
        _ reply: Reply?, client: IMKTextInput, controller: IMKInputController, base: Int = 0
    ) {
        guard let reply = reply else { return }
        var replacement = Session.notFound
        if let text = reply.retract {
            // Ctrl+Backspace: the last commit becomes the composition again,
            // if it is still just before the cursor.
            guard let range = Session.textBeforeCursor(text, in: client) else {
                apply(Core.terminated(), client: client, controller: controller)
                return
            }
            replacement = range
        }
        if let range = reply.replace, range.count == 2 {
            replacement = NSRange(location: base + range[0], length: range[1] - range[0])
        }
        if let commit = reply.commit {
            client.insertText(commit, replacementRange: Session.notFound)
        }
        if reply.changed {
            if let marked = reply.marked {
                client.setMarkedText(
                    Session.attributed(marked, controller: controller),
                    selectionRange: NSRange(location: marked.caret, length: 0),
                    replacementRange: replacement
                )
            } else if reply.commit == nil {
                client.setMarkedText(
                    "", selectionRange: NSRange(location: 0, length: 0),
                    replacementRange: Session.notFound)
            }
            CandidateWindow.shared.show(
                reply.candidates, suggestions: reply.suggestions, marked: reply.marked,
                client: client)
        }
        if reply.mode != mode {
            mode = reply.mode
            client.selectMode(reply.mode)
        }
        schedulePoll(reply.poll)
        if let reach = reply.reconvert {
            reconvert(reach, client: client, controller: controller)
        }
    }

    private func schedulePoll(_ ms: Int?) {
        pollTimer?.invalidate()
        pollTimer = nil
        guard let ms = ms else { return }
        let timer = Timer(timeInterval: Double(ms) / 1000, repeats: false) { [weak self] _ in
            self?.poll()
        }
        RunLoop.main.add(timer, forMode: .common)
        pollTimer = timer
    }

    /// Reads the text around the selection for a reconversion. `reach`:
    /// "selection" (only if something is selected) or "caret". What the
    /// client says of its selection and its length is checked first
    /// (ClientValues.swift).
    private func reconvert(_ reach: String, client: IMKTextInput, controller: IMKInputController) {
        let selection = client.selectedRange()
        guard selection.location != NSNotFound else { return }
        if reach == "selection" && selection.length == 0 { return }
        let length = client.length()
        guard let around = ClientValues.around(selection, length: length) else {
            ClientValues.refused(
                "a selection at \(selection.location), \(selection.length) long, in a text \(length) long")
            return
        }
        guard let text = client.attributedSubstring(
            from: NSRange(location: around.start, length: around.end - around.start))?.string
        else { return }
        let reply = Core.reconvert(text, start: around.selectionStart, end: around.selectionEnd)
        apply(reply, client: client, controller: controller, base: around.start)
    }

    // MARK: Helpers

    /// The composition with InputMethodKit's marks: typed text, converted
    /// text, and the phrase being converted.
    private static func attributed(_ marked: Reply.Marked, controller: IMKInputController)
        -> NSAttributedString
    {
        let text = NSMutableAttributedString(string: marked.text)
        for span in marked.spans {
            let range = NSRange(location: span.start, length: span.length)
            let style: Int
            switch span.style {
            case "input": style = Int(kTSMHiliteRawText)
            case "focused": style = Int(kTSMHiliteSelectedConvertedText)
            default: style = Int(kTSMHiliteConvertedText)
            }
            guard let marks = controller.mark(forStyle: style, at: range) else { continue }
            for (key, value) in marks {
                if let name = key as? String {
                    text.addAttribute(NSAttributedString.Key(name), value: value, range: range)
                }
            }
        }
        return text
    }

    /// The range of `text` if it is just before the cursor.
    private static func textBeforeCursor(_ text: String, in client: IMKTextInput) -> NSRange? {
        let selection = client.selectedRange()
        guard selection.location != NSNotFound,
              let range = ClientValues.before(selection, count: (text as NSString).length),
              client.attributedSubstring(from: range)?.string == text
        else { return nil }
        return range
    }

    /// The input mode of the selected input source.
    private static func currentModeID() -> String? {
        guard let source = TISCopyCurrentKeyboardInputSource()?.takeRetainedValue(),
              let raw = TISGetInputSourceProperty(source, kTISPropertyInputModeID)
        else { return nil }
        return Unmanaged<CFString>.fromOpaque(raw).takeUnretainedValue() as String
    }

    /// Whether the key came from a JIS keyboard, where the kana are printed
    /// in their own places.
    private static func isJIS(_ event: NSEvent) -> Bool {
        guard let cgEvent = event.cgEvent else { return false }
        let type = cgEvent.getIntegerValueField(.keyboardEventKeyboardType)
        return Int(KBGetLayoutType(Int16(truncatingIfNeeded: type))) == Int(kKeyboardJIS)
    }
}
