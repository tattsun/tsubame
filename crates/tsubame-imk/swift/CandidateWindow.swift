// The candidate window, and the list of suggestions under the composition,
// drawn by tsubame: a panel that never takes the focus, under the phrase
// being converted, on the screen that phrase is on. The system's colours,
// so that it follows light and dark mode and the accent colour; VoiceOver
// is told the selected candidate. A click chooses an entry. An entry of the
// block of character forms at the bottom of every list has the name of its
// form at the right of its row, in the secondary colour
// (docs/candidate-list.md).
//
// The list of suggestions has a line at the bottom, smaller and paler than
// they are, that says which key picks from it, and which takes the selected
// suggestion off it (`tab 選択`, `⇧delete 削除`): what the core made of the
// user's key table (docs/suggestions.md). That line, and the column of the
// numbers, which come once an entry is selected, have their room from the
// start: nothing moves when the user enters the list or leaves it.
//
// Where the phrase is, only the application knows, and it can say
// anything: a rectangle that cannot be one is not used
// (ClientValues.swift). Asking is a round trip to the application, for
// which InputMethodKit has no time limit. The application must never be
// asked while a key is handled: it can take as long as a second to answer
// then, and the keys typed meanwhile do not reach the input method. So the
// window goes where the application last said the composition is, and the
// question is put once the keys have paused for a moment, and not while a
// key that has been pressed is still on its way (KeysOnTheirWay.swift). A
// new composition's window waits for that answer.

import Cocoa
import InputMethodKit

final class CandidateWindow {
    static let shared = CandidateWindow()

    private let panel: NSPanel
    private let list = ListView()
    /// What VoiceOver was last told, so that it is told each change once.
    private var announced: String?

    /// How long the keys must pause before the application is asked where
    /// the phrase is. Shorter than the time between two keys of a person
    /// typing fast; longer than between keys that arrive together. No
    /// length of it rules out a key that comes just as it is over, hence
    /// `keys`.
    static let askAfter: TimeInterval = 0.05
    /// The same for a question that was due while a key was on its way, once
    /// that key has come: time for the application to be done with it.
    static let askOverdueAfter: TimeInterval = 0.02
    /// An answer slower than this is written to the system log.
    static let slowAnswer: TimeInterval = 0.02
    /// What the application last said: the line of character `index` of
    /// the composition, in `client`.
    private var known: (client: ObjectIdentifier, index: Int, line: NSRect)?
    /// The question to put once the keys have paused.
    private var question: DispatchWorkItem?
    /// What says that a key is on its way when the question is due.
    private var keys = KeysOnTheirWay()
    /// The window has rows to show; it is visible once its place is known.
    private var wanted = false

    private init() {
        panel = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 200, height: 100),
            styleMask: [.nonactivatingPanel, .borderless],
            backing: .buffered, defer: true)
        panel.isFloatingPanel = true
        panel.level = .popUpMenu
        panel.hidesOnDeactivate = false
        panel.becomesKeyOnlyIfNeeded = true
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient]

        let background = NSVisualEffectView()
        background.material = .menu
        background.state = .active
        background.blendingMode = .behindWindow
        background.wantsLayer = true
        background.layer?.cornerRadius = 8
        background.layer?.masksToBounds = true
        list.frame = background.bounds
        list.autoresizingMask = [.width, .height]
        background.addSubview(list)
        panel.contentView = background
        panel.setAccessibilityRole(.list)
        panel.setAccessibilityLabel("変換候補")
        list.onChoose = { index in Session.shared.choose(index) }
    }

    /// Shows the candidates, or else the suggestions, under the focused
    /// phrase of `marked`; hides the window when there is neither.
    func show(
        _ candidates: Reply.Candidates?, suggestions: Reply.Suggestions?, marked: Reply.Marked?,
        client: IMKTextInput
    ) {
        let rows: [String]
        var labels: [String?] = []
        let selected: Int?
        var footer: String?
        var hints: [String] = []
        var numbered = true
        var spoken: String?
        if let candidates = candidates, !candidates.items.isEmpty {
            rows = candidates.items
            labels = candidates.rowLabels
            selected = candidates.selected
            footer = "\(candidates.position)/\(candidates.total)\(candidates.more ? "+" : "")"
            spoken = candidates.spoken
        } else if let suggestions = suggestions, !suggestions.items.isEmpty, marked != nil {
            rows = suggestions.items
            selected = suggestions.selected
            numbered = suggestions.selected != nil
            footer = suggestions.hint
            hints = suggestions.hints
            if let selected = selected, rows.indices.contains(selected) {
                spoken = Reply.spoken(rows[selected], label: nil, place: selected + 1)
            }
        } else if marked == nil {
            // The composition has ended: the next one is somewhere else.
            hide()
            return
        } else {
            wanted = false
            keys.forget()
            panel.orderOut(nil)
            announced = nil
            return
        }
        list.set(
            rows: rows, labels: labels, selected: selected, numbered: numbered, footer: footer, hints: hints)
        wanted = true
        let index = marked?.focus.first ?? 0
        let id = ObjectIdentifier(client as AnyObject)
        if let known = known, known.client == id {
            // Where it last said; for another phrase of the composition, a
            // place on the same line until it says again.
            place(under: known.line)
        }
        ask(
            client, about: index, id: id,
            after: keys.held != nil ? CandidateWindow.askOverdueAfter : CandidateWindow.askAfter)
        if let spoken = spoken {
            announce(spoken)
        }
    }

    /// An application was activated.
    func activated() {
        keys.activated()
    }

    /// A key came to the input method that was pressed at `pressed`, in
    /// seconds of the system's uptime.
    func keyCame(pressed: TimeInterval) {
        let now = ProcessInfo.processInfo.systemUptime
        keys.keyCame(pressed: pressed, system: KeyTime.last(now: now), now: now)
    }

    /// Hides the window and forgets where the composition was.
    func hide() {
        wanted = false
        question?.cancel()
        question = nil
        keys.forget()
        known = nil
        panel.orderOut(nil)
        announced = nil
    }

    private func place(under line: NSRect) {
        guard wanted else { return }
        let screens = NSScreen.screens.map { ClientValues.Screen(frame: $0.frame, visible: $0.visibleFrame) }
        panel.setFrame(ClientValues.place(list.fittingSize, under: line, screens: screens), display: true)
        if !panel.isVisible {
            panel.orderFrontRegardless()
        }
    }

    /// Asks `client` where character `index` is once no key has come for
    /// `wait`: each call puts the question off again, and so does a key that
    /// has been pressed and has not come yet.
    private func ask(
        _ client: IMKTextInput, about index: Int, id: ObjectIdentifier, after wait: TimeInterval
    ) {
        question?.cancel()
        let item = DispatchWorkItem { [weak self] in
            guard let self = self, self.wanted else { return }
            self.question = nil
            let now = ProcessInfo.processInfo.systemUptime
            if self.keys.hold(system: KeyTime.last(now: now), now: now) {
                self.ask(client, about: index, id: id, after: CandidateWindow.askAfter)
                return
            }
            let line = CandidateWindow.line(of: index, in: client)
            self.known = (id, index, line)
            self.place(under: line)
        }
        question = item
        DispatchQueue.main.asyncAfter(deadline: .now() + wait, execute: item)
    }

    private func announce(_ text: String) {
        guard text != announced else { return }
        announced = text
        NSAccessibility.post(
            element: panel, notification: .announcementRequested,
            userInfo: [
                .announcement: text,
                .priority: NSAccessibilityPriorityLevel.high.rawValue,
            ])
    }

    /// Where character `index` of the composition is on the screen: the
    /// rectangle of its line, as the client reports it (screen
    /// coordinates), or under the mouse for a client that does not say or
    /// says something that cannot be. A slow answer is logged with how
    /// long it took.
    private static func line(of index: Int, in client: IMKTextInput) -> NSRect {
        var line = NSRect.zero
        let asked = Date()
        _ = client.attributes(forCharacterIndex: index, lineHeightRectangle: &line)
        let took = Date().timeIntervalSince(asked)
        if took > slowAnswer {
            Log.note("the application took \(Int(took * 1000)) ms to say where the text is")
        }
        let screens = NSScreen.screens.map { $0.frame }
        if line != .zero && !ClientValues.usable(line, screens: screens) {
            ClientValues.refused("that its text is at \(line)")
        }
        return ClientValues.line(line, mouse: NSEvent.mouseLocation, screens: screens)
    }
}

/// The rows of the window, drawn with the system's fonts and colours.
final class ListView: NSView {
    var onChoose: ((Int) -> Void)?

    private var rows: [String] = []
    /// The name of each row's form, for an entry of the block; nil else.
    private var labels: [String?] = []
    private var selected: Int?
    /// Whether the rows have their numbers. There is room for them in any
    /// case.
    private var numbered = true
    /// The line under the rows: the place in the candidates, at the right,
    /// or what `hints` can say, at the left.
    private var footer: String?
    /// Everything the line under the suggestions can say; empty for the
    /// candidates, and for suggestions without such a line.
    private var hints: [String] = []

    private let font = NSFont.systemFont(ofSize: 16)
    private let numberFont = NSFont.monospacedDigitSystemFont(ofSize: 12, weight: .regular)
    private let labelFont = NSFont.systemFont(ofSize: 12)
    private let footerFont = NSFont.monospacedDigitSystemFont(ofSize: 11, weight: .regular)
    private let hintFont = NSFont.systemFont(ofSize: 11)
    private let inset: CGFloat = 6
    private let numberWidth: CGFloat = 18
    /// Room between a row's text and its label.
    private let labelGap: CGFloat = 16

    private var rowHeight: CGFloat { ceil(font.ascender - font.descender + font.leading) + 6 }
    private var footerHeight: CGFloat { footer == nil && hints.isEmpty ? 0 : 18 }

    override var isFlipped: Bool { true }

    func set(
        rows: [String], labels: [String?], selected: Int?, numbered: Bool, footer: String?, hints: [String]
    ) {
        self.rows = rows
        self.labels = rows.indices.map { labels.indices.contains($0) ? labels[$0] : nil }
        self.selected = selected
        self.numbered = numbered
        self.footer = footer
        self.hints = hints
        needsDisplay = true
        setAccessibilityLabel(Reply.listed(rows, labels: self.labels))
    }

    /// The width of the widest label, and the room before it; 0 for a page
    /// without labels.
    private var labelRoom: CGFloat {
        let attributes: [NSAttributedString.Key: Any] = [.font: labelFont]
        let widest = labels.compactMap { $0 }.map { ($0 as NSString).size(withAttributes: attributes).width }.max()
        return widest.map { labelGap + ceil($0) } ?? 0
    }

    override var fittingSize: NSSize {
        let attributes: [NSAttributedString.Key: Any] = [.font: font]
        let widest = rows.map { ($0 as NSString).size(withAttributes: attributes).width }.max() ?? 0
        let ofHint: [NSAttributedString.Key: Any] = [.font: hintFont]
        let hint = hints.map { ($0 as NSString).size(withAttributes: ofHint).width }.max() ?? 0
        let width = max(80, max(ceil(widest) + labelRoom, ceil(hint)) + inset * 2 + numberWidth + 8)
        let height = rowHeight * CGFloat(rows.count) + inset * 2 + footerHeight
        return NSSize(width: min(width, 600), height: height)
    }

    /// Paler than the rows, and still read easily at its size. The secondary
    /// colour is too close to the list's own for that, in the light and in
    /// the dark: 3.3 and 3.1 to 1, this one 4.6 and 5.1.
    private var hintColor: NSColor {
        let more = NSWorkspace.shared.accessibilityDisplayShouldIncreaseContrast
        return more ? .labelColor : .labelColor.withAlphaComponent(0.55)
    }

    override func draw(_ dirtyRect: NSRect) {
        for (index, row) in rows.enumerated() {
            let frame = NSRect(
                x: inset, y: inset + rowHeight * CGFloat(index),
                width: bounds.width - inset * 2, height: rowHeight)
            let isSelected = index == selected
            if isSelected {
                NSColor.selectedContentBackgroundColor.setFill()
                NSBezierPath(roundedRect: frame, xRadius: 5, yRadius: 5).fill()
            }
            let text: NSColor = isSelected ? .alternateSelectedControlTextColor : .labelColor
            let secondary: NSColor = isSelected ? .alternateSelectedControlTextColor : .secondaryLabelColor
            var x = frame.minX + 4
            if numbered && index < 9 {
                let number = "\(index + 1)" as NSString
                let attributes: [NSAttributedString.Key: Any] = [.font: numberFont, .foregroundColor: secondary]
                let size = number.size(withAttributes: attributes)
                number.draw(at: NSPoint(x: x, y: frame.midY - size.height / 2), withAttributes: attributes)
            }
            x += numberWidth
            var right = frame.maxX - 4
            if index < labels.count, let label = labels[index] {
                let attributes: [NSAttributedString.Key: Any] = [.font: labelFont, .foregroundColor: secondary]
                let size = (label as NSString).size(withAttributes: attributes)
                right -= ceil(size.width)
                (label as NSString).draw(at: NSPoint(x: right, y: frame.midY - size.height / 2), withAttributes: attributes)
                right -= labelGap
            }
            let attributes: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: text]
            let size = (row as NSString).size(withAttributes: attributes)
            (row as NSString).draw(
                in: NSRect(x: x, y: frame.midY - size.height / 2, width: max(0, right - x), height: size.height),
                withAttributes: attributes)
        }
        if let footer = footer {
            let attributes: [NSAttributedString.Key: Any] = [
                .font: hints.isEmpty ? footerFont : hintFont,
                .foregroundColor: hints.isEmpty ? NSColor.secondaryLabelColor : hintColor,
            ]
            let size = (footer as NSString).size(withAttributes: attributes)
            // The hint starts where the rows' text does: the window grows
            // and shrinks with the suggestions at its right.
            let x = hints.isEmpty ? bounds.width - inset - 4 - size.width : inset + 4 + numberWidth
            (footer as NSString).draw(
                at: NSPoint(x: x, y: bounds.height - inset - footerHeight + 2), withAttributes: attributes)
        }
    }

    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func mouseDown(with event: NSEvent) {
        let point = convert(event.locationInWindow, from: nil)
        let index = Int((point.y - inset) / rowHeight)
        if point.y >= inset, index >= 0, index < rows.count {
            onChoose?(index)
        }
    }
}
