// What the input method does with the core's replies: insert and mark
// text in the client, switch its input mode, poll when asked. One session
// for the whole process (InputMethodKit makes a controller per client and
// keeps them all); it remembers the client typed into at the moment.

import Carbon
import Cocoa
import InputMethodKit

final class Session {
    static let shared = Session()

    /// The client typed into, whose composition the core has, and what the
    /// ones left before are still to get (ClientInUse.swift).
    private var clients = ClientInUse<IMKTextInput>()
    private var client: IMKTextInput? { clients.current }
    /// The controller of the client typed into.
    private weak var controller: IMKInputController?
    /// The mode the client was last told, or told us.
    private var mode: String?
    /// The bundle identifier the client activated last gave, and that
    /// client.
    private var app: (client: ObjectIdentifier, id: String?)?
    private var pollTimer: Timer?

    /// The last activation, until the first key after it, which writes a
    /// line about it in the system log (`noteFirstKey`): when it began,
    /// in seconds of the system's uptime (the clock of `NSEvent.timestamp`),
    /// how long it took, and its client.
    private var activation: Activation?

    private struct Activation {
        let at: TimeInterval
        let took: TimeInterval
        let client: ObjectIdentifier
    }

    /// What says which keys that go back to the application get a line in
    /// the system log.
    private var givenBack = KeysGivenBack()

    /// The mode of direct input (src/modes.rs).
    private static let directMode = "com.apple.inputmethod.Roman"

    private static let notFound = NSRange(location: NSNotFound, length: NSNotFound)

    // MARK: Calls from the controllers

    func activate(client: IMKTextInput, controller: IMKInputController) {
        let began = ProcessInfo.processInfo.systemUptime
        CandidateWindow.shared.activated()
        // macOS can activate the client typed into again without having
        // left it: what is composed in it goes on.
        let again = clients.isCurrent(client)
        turn(to: client, controller: controller)
        mode = Session.currentModeID()
        let id: String? = client.bundleIdentifier()
        app = (ObjectIdentifier(client as AnyObject), id)
        let reply = Core.activate(
            again: again, mode: mode, secure: IsSecureEventInputEnabled(), app: id)
        apply(reply, client: client, controller: controller)
        activation = Activation(
            at: began, took: ProcessInfo.processInfo.systemUptime - began,
            client: ObjectIdentifier(client as AnyObject))
    }

    func deactivate(client: IMKTextInput, controller: IMKInputController) {
        guard clients.isCurrent(client) else {
            // Another client is typed into already: an application can say
            // late that it was left. What is composed is not its own.
            giveDue(to: client)
            return
        }
        // What is shown stays in the client that is left, and the polling
        // for it ends. A poll the core asks for after that is for a host on
        // its way, which is no client's (Core.poll), and goes on.
        pollTimer?.invalidate()
        pollTimer = nil
        activation = nil
        apply(Core.finish(), client: client, controller: controller)
        CandidateWindow.shared.hide()
        clients.leave()
        if app?.client == ObjectIdentifier(client as AnyObject) {
            app = nil
        }
    }

    func finish(client: IMKTextInput, controller: IMKInputController) {
        guard clients.isCurrent(client) else {
            giveDue(to: client)
            return
        }
        apply(Core.finish(), client: client, controller: controller)
    }

    /// `client` is typed into from now on. If another was until now, which
    /// has not said that it was left, what is composed there is finished,
    /// and goes into it once it says so (`giveDue`): it is not asked for
    /// anything before that, since it may be too busy to answer. `goesOn`:
    /// what is composed there goes on in `client` instead.
    private func turn(to client: IMKTextInput, controller: IMKInputController, goesOn: Bool = false) {
        if self.client != nil && !clients.isCurrent(client) && !goesOn {
            if let text = Core.finish()?.commit {
                clients.keep(text)
            }
            givenBack.shown(composition: false)
            CandidateWindow.shared.hide()
        }
        giveDue(to: client)
        clients.use(client)
        self.controller = controller
    }

    /// A key came from `client`, which was not activated: whether what is
    /// composed goes on in it (`ClientInUse.goesOn`). Only then is a client
    /// asked for its application at a key, and once: the one in use, whose
    /// connection may be closed, never is.
    private func isSameApplication(_ client: IMKTextInput, secure: Bool) -> Bool {
        guard let current = self.client, !secure else { return false }
        let known = app
        let id: String? = client.bundleIdentifier()
        app = (ObjectIdentifier(client as AnyObject), id)
        guard let before = known, before.client == ObjectIdentifier(current as AnyObject) else {
            return false
        }
        return ClientInUse<IMKTextInput>.goesOn(in: id, before: before.id, secure: secure)
    }

    /// Puts into `client` what was composed there when another client was
    /// typed into, if there is something.
    private func giveDue(to client: IMKTextInput) {
        guard let text = clients.due(client) else { return }
        client.insertText(text, replacementRange: Session.notFound)
    }

    /// A key goes back to the application.
    func gaveBack(_ reason: KeysGivenBack.Reason) {
        if let line = givenBack.line(reason) {
            Log.note(line)
        }
    }

    func key(_ event: NSEvent, client: IMKTextInput, controller: IMKInputController) -> Bool {
        let arrived = ProcessInfo.processInfo.systemUptime
        CandidateWindow.shared.keyCame(pressed: event.timestamp)
        let first = activation
        activation = nil
        // Asked for every key: a terminal turns it on at a password
        // prompt, with no new activation.
        let secure = IsSecureEventInputEnabled()
        let goesOn = !clients.isCurrent(client) && isSameApplication(client, secure: secure)
        if first == nil && !clients.isCurrent(client) {
            let other = goesOn ? "another one of the same application was" : "another one was"
            Log.note("a key came from a client that was not activated (\(self.client == nil ? "none was" : other))")
        }
        turn(to: client, controller: controller, goesOn: goesOn)
        let chars = event.characters(byApplyingModifiers: event.modifierFlags.intersection([.shift, .capsLock]))
            ?? event.characters ?? ""
        guard let reply = Core.key(
            code: event.keyCode,
            modifiers: UInt64(event.modifierFlags.rawValue),
            chars: chars,
            jis: Session.isJIS(event),
            secure: secure
        ) else {
            gaveBack(.noCore)
            if let first = first {
                Session.noteFirstKey(
                    after: first, pressed: event.timestamp, arrived: arrived, client: client,
                    outcome: "went to the application: the core is not started or has stopped",
                    secure: secure)
            }
            return false
        }
        apply(reply, client: client, controller: controller)
        if !reply.eaten {
            gaveBack(chars.isEmpty ? .noCharacter : .notTaken)
        }
        if let first = first {
            let outcome: String
            if reply.eaten {
                outcome = "composed"
            } else if secure {
                outcome = "went to the application: secure input is on"
            } else if reply.direct == true {
                outcome = "went to the application: direct input in this application (the input menu)"
            } else if reply.mode == Session.directMode {
                outcome = "went to the application: Japanese input is off"
            } else {
                outcome = "went to the application: not a key the input method takes"
            }
            Session.noteFirstKey(
                after: first, pressed: event.timestamp, arrived: arrived, client: client,
                outcome: outcome, secure: secure)
        }
        // What a key's release does elsewhere, once the client has had it.
        DispatchQueue.main.async { [weak self] in
            self?.afterKey()
        }
        return reply.eaten
    }

    func selectMode(_ mode: String, client: IMKTextInput, controller: IMKInputController) {
        self.mode = mode
        // What direct input commits goes where it was composed, whichever
        // client says that the mode was chosen.
        apply(
            Core.selectMode(mode), client: self.client ?? client,
            controller: self.controller ?? controller)
    }

    /// A click on entry `index` of the candidate window.
    func choose(_ index: Int) {
        guard let client = client, let controller = controller else { return }
        apply(Core.choose(index), client: client, controller: controller)
    }

    // MARK: The input menu

    /// The items of the input menu as it was last opened, with the
    /// questions they ask and the buttons that answer.
    private var menu: MenuItems?

    /// The input method's items of the input menu, opened in `client`.
    /// InputMethodKit asks for them after every change of the marked text
    /// too, so this is cheap: the core asks the host at most once a second,
    /// and the client typed into is not asked for its identifier again.
    func menuItems(client: IMKTextInput?) -> MenuItems? {
        menu = Core.menu(app: identifier(of: client))
        return menu
    }

    /// The bundle identifier `client` gives.
    private func identifier(of client: IMKTextInput?) -> String? {
        guard let client = client else { return nil }
        if let app = app, app.client == ObjectIdentifier(client as AnyObject) { return app.id }
        return client.bundleIdentifier()
    }

    /// The item `id` of the input menu was chosen in `client`: asks first
    /// if the item asks, then says what came of it if there is something
    /// to say.
    func menuChose(_ id: String, client: IMKTextInput?, controller: IMKInputController) {
        guard let menu = menu else { return }
        let app = identifier(of: client)
        let carryOut: () -> Void = { [weak self] in
            guard let self = self else { return }
            let reply = Core.menuChoose(id, app: app)
            // Direct input switched in the application typed into commits
            // what is composed there: in the client the core composes in.
            if let typedInto = self.client, let itsController = self.controller {
                self.apply(reply, client: typedInto, controller: itsController)
            } else if let client = client {
                self.apply(reply, client: client, controller: controller)
            }
            if let said = reply?.said {
                Question.tell(said, ok: menu.buttons.ok)
            }
        }
        if let question = menu.entries.first(where: { $0.id == id })?.question {
            Question.ask(question, yes: menu.buttons.yes, no: menu.buttons.no) { yes in
                if yes { carryOut() }
            }
        } else {
            carryOut()
        }
    }

    private func afterKey() {
        guard let client = client, let controller = controller else { return }
        apply(Core.afterKey(), client: client, controller: controller)
    }

    private func poll() {
        pollTimer = nil
        guard let client = client, let controller = controller else {
            // No client, so nothing composed to show: the core may still be
            // looking for a host on its way, whose answer the host gives up
            // on if it is not taken within two seconds (core.rs).
            schedulePoll(Core.poll()?.poll)
            return
        }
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
            givenBack.shown(composition: reply.marked != nil)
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

    /// Writes how the first key after an activation fared, in the system
    /// log: when it was pressed and when it reached the input method,
    /// counted from the start of the activation, what became of it, and
    /// how the input method stood with the host. Nothing typed: which key
    /// it was is not written. Keys typed right after an application opens
    /// can reach it unconverted, never having reached the input method
    /// (docs/macos-frontend.md, "Keys typed right after an application
    /// opens"); this line says whether the input method had them.
    private static func noteFirstKey(
        after first: Activation, pressed: TimeInterval, arrived: TimeInterval,
        client: IMKTextInput, outcome: String, secure: Bool
    ) {
        func ms(_ seconds: TimeInterval) -> Int { Int((seconds * 1000).rounded()) }
        let pressedAt = ms(pressed - first.at)
        let when = pressedAt >= 0 ? "\(pressedAt) ms after" : "\(-pressedAt) ms before"
        let other = first.client == ObjectIdentifier(client as AnyObject) ? "" : ", from another client than the one activated"
        Log.note(
            "the first key after an activation was pressed \(when) it began and reached the input method "
                + "\(ms(arrived - first.at)) ms after it (the activation took \(ms(first.took)) ms\(other)): "
                + "\(outcome); secure input \(secure ? "on" : "off"); the host: \(Core.host())")
    }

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
