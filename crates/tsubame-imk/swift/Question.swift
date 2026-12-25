// The window in which the input menu's items ask before they clear
// something and say what was done (InputMenu.swift): a small panel over
// the application in front. See docs/macos-frontend.md, "The input menu".
//
// Not NSAlert: the input method's process is never the active one
// (LSBackgroundOnly), and a modal run would stop it from taking the keys
// typed meanwhile in every application. The panel does not take the
// keyboard either; its buttons take the first click, and Accessibility
// can press them.

import Cocoa

final class Question: NSObject {
    /// The question or notice shown, if any: one at a time.
    private static var shown: Question?

    private let panel: NSPanel
    private var answer: ((Bool) -> Void)?

    /// Asks `text`, with the buttons `yes` and `no`; `then` is told the
    /// answer. A question still open is answered no first.
    static func ask(_ text: String, yes: String, no: String, then: @escaping (Bool) -> Void) {
        show(Question(text, buttons: [no, yes], answer: then))
    }

    /// Says `text`, with the button `ok`.
    static func tell(_ text: String, ok: String) {
        show(Question(text, buttons: [ok], answer: nil))
    }

    private static func show(_ question: Question) {
        shown?.close(false)
        shown = question
        question.panel.center()
        question.panel.orderFrontRegardless()
    }

    /// `buttons` from left to right: the last answers yes.
    private init(_ text: String, buttons: [String], answer: ((Bool) -> Void)?) {
        panel = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 400, height: 120),
            styleMask: [.titled, .nonactivatingPanel],
            backing: .buffered, defer: true)
        self.answer = answer
        super.init()
        panel.title = "tsubame"
        panel.isFloatingPanel = true
        panel.level = .modalPanel
        panel.hidesOnDeactivate = false
        panel.becomesKeyOnlyIfNeeded = true
        panel.isReleasedWhenClosed = false
        // Over the application in front, in its full screen too.
        panel.collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary]

        let label = NSTextField(wrappingLabelWithString: text)
        label.preferredMaxLayoutWidth = 360
        let row = NSStackView(views: buttons.enumerated().map { (index, title) -> NSView in
            let button = FirstClickButton(title: title, target: self, action: #selector(pressed(_:)))
            button.tag = index == buttons.count - 1 ? 1 : 0
            return button
        })
        row.orientation = .horizontal
        row.spacing = 12
        let content = NSView()
        for view in [label, row] as [NSView] {
            view.translatesAutoresizingMaskIntoConstraints = false
            content.addSubview(view)
        }
        NSLayoutConstraint.activate([
            label.topAnchor.constraint(equalTo: content.topAnchor, constant: 20),
            label.leadingAnchor.constraint(equalTo: content.leadingAnchor, constant: 20),
            label.trailingAnchor.constraint(equalTo: content.trailingAnchor, constant: -20),
            label.widthAnchor.constraint(equalToConstant: 360),
            row.topAnchor.constraint(equalTo: label.bottomAnchor, constant: 18),
            row.trailingAnchor.constraint(equalTo: content.trailingAnchor, constant: -20),
            row.bottomAnchor.constraint(equalTo: content.bottomAnchor, constant: -16),
        ])
        panel.contentView = content
        panel.setContentSize(content.fittingSize)
    }

    @objc private func pressed(_ sender: NSButton) {
        close(sender.tag == 1)
    }

    private func close(_ yes: Bool) {
        panel.orderOut(nil)
        if Question.shown === self {
            Question.shown = nil
        }
        let answer = self.answer
        self.answer = nil
        answer?(yes)
    }
}

/// A button that takes the click that brings its window forward, as the
/// panel's window is never the key one.
private final class FirstClickButton: NSButton {
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
}
