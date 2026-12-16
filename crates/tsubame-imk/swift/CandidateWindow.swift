// The candidate window, and the list of suggestions under the composition,
// drawn by tsubame: a panel that never takes the focus, under the phrase
// being converted, on the screen that phrase is on. The system's colours,
// so that it follows light and dark mode and the accent colour; VoiceOver
// is told the selected candidate. A click chooses an entry.
//
// Where the phrase is, only the application knows, and asking it is a
// round trip to it that InputMethodKit gives no time limit. Asked while a
// key was being handled, Terminal sometimes took a second to answer, and
// the keys typed meanwhile never reached tsubame. So the application is
// never asked while a key is handled: the window goes where the
// application last said the composition is, and the question is put once
// the keys have paused for a moment. A new composition's window waits for
// that answer.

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
    /// typing fast; longer than between keys that arrive together.
    static let askAfter: TimeInterval = 0.05
    /// An answer slower than this is written to the system log.
    static let slowAnswer: TimeInterval = 0.02
    /// What the application last said: the line of character `index` of
    /// the composition, in `client`.
    private var known: (client: ObjectIdentifier, index: Int, line: NSRect)?
    /// The question to put once the keys have paused.
    private var question: DispatchWorkItem?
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
        let selected: Int?
        var footer: String?
        var numbered = true
        if let candidates = candidates, !candidates.items.isEmpty {
            rows = candidates.items
            selected = candidates.selected
            footer = "\(candidates.position)/\(candidates.total)\(candidates.more ? "+" : "")"
        } else if let suggestions = suggestions, !suggestions.items.isEmpty, marked != nil {
            rows = suggestions.items
            selected = suggestions.selected
            numbered = suggestions.selected != nil
        } else if marked == nil {
            // The composition has ended: the next one is somewhere else.
            hide()
            return
        } else {
            wanted = false
            panel.orderOut(nil)
            announced = nil
            return
        }
        list.set(rows: rows, selected: selected, numbered: numbered, footer: footer)
        wanted = true
        let index = marked?.focus.first ?? 0
        let id = ObjectIdentifier(client as AnyObject)
        if let known = known, known.client == id {
            // Where it last said; for another phrase of the composition, a
            // place on the same line until it says again.
            place(under: known.line)
        }
        ask(client, about: index, id: id)
        if let selected = selected, selected < rows.count {
            announce("\(rows[selected])、\(selected + 1)番目")
        }
    }

    /// Hides the window and forgets where the composition was.
    func hide() {
        wanted = false
        question?.cancel()
        question = nil
        known = nil
        panel.orderOut(nil)
        announced = nil
    }

    private func place(under line: NSRect) {
        guard wanted else { return }
        panel.setFrame(CandidateWindow.place(list.fittingSize, under: line), display: true)
        if !panel.isVisible {
            panel.orderFrontRegardless()
        }
    }

    /// Asks `client` where character `index` is once no key has come for
    /// `askAfter`: each call puts the question off again.
    private func ask(_ client: IMKTextInput, about index: Int, id: ObjectIdentifier) {
        question?.cancel()
        let item = DispatchWorkItem { [weak self] in
            guard let self = self, self.wanted else { return }
            self.question = nil
            let line = CandidateWindow.line(of: index, in: client)
            self.known = (id, index, line)
            self.place(under: line)
        }
        question = item
        DispatchQueue.main.asyncAfter(deadline: .now() + CandidateWindow.askAfter, execute: item)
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
    /// coordinates). A slow answer is logged with how long it took.
    private static func line(of index: Int, in client: IMKTextInput) -> NSRect {
        var line = NSRect.zero
        let asked = Date()
        _ = client.attributes(forCharacterIndex: index, lineHeightRectangle: &line)
        let took = Date().timeIntervalSince(asked)
        if took > slowAnswer {
            NSLog("tsubame: the application took %ld ms to say where the text is", Int(took * 1000))
        }
        if line == .zero {
            // A client that does not say: under the mouse, as a last resort.
            let mouse = NSEvent.mouseLocation
            line = NSRect(x: mouse.x, y: mouse.y, width: 0, height: 0)
        }
        return line
    }

    /// The window's frame: under the line, inside the visible part of the
    /// screen the line is on; above the line if there is no room below.
    static func place(_ size: NSSize, under line: NSRect) -> NSRect {
        let gap: CGFloat = 4
        let screen = NSScreen.screens.first { $0.frame.intersects(line.insetBy(dx: -1, dy: -1)) }
            ?? NSScreen.screens.first { $0.frame.contains(line.origin) }
            ?? NSScreen.main
        let visible = screen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        var frame = NSRect(x: line.minX, y: line.minY - gap - size.height, width: size.width, height: size.height)
        if frame.minY < visible.minY {
            frame.origin.y = line.maxY + gap
        }
        frame.origin.x = min(max(frame.minX, visible.minX), visible.maxX - size.width)
        frame.origin.y = min(max(frame.minY, visible.minY), visible.maxY - size.height)
        return frame
    }
}

/// The rows of the window, drawn with the system's fonts and colours.
final class ListView: NSView {
    var onChoose: ((Int) -> Void)?

    private var rows: [String] = []
    private var selected: Int?
    private var numbered = true
    private var footer: String?

    private let font = NSFont.systemFont(ofSize: 16)
    private let numberFont = NSFont.monospacedDigitSystemFont(ofSize: 12, weight: .regular)
    private let footerFont = NSFont.monospacedDigitSystemFont(ofSize: 11, weight: .regular)
    private let inset: CGFloat = 6
    private let numberWidth: CGFloat = 18

    private var rowHeight: CGFloat { ceil(font.ascender - font.descender + font.leading) + 6 }
    private var footerHeight: CGFloat { footer == nil ? 0 : 18 }

    override var isFlipped: Bool { true }

    func set(rows: [String], selected: Int?, numbered: Bool, footer: String?) {
        self.rows = rows
        self.selected = selected
        self.numbered = numbered
        self.footer = footer
        needsDisplay = true
        setAccessibilityLabel(rows.enumerated().map { "\($0.offset + 1) \($0.element)" }.joined(separator: "、"))
    }

    override var fittingSize: NSSize {
        let attributes: [NSAttributedString.Key: Any] = [.font: font]
        let widest = rows.map { ($0 as NSString).size(withAttributes: attributes).width }.max() ?? 0
        let width = max(80, ceil(widest) + inset * 2 + (numbered ? numberWidth : 0) + 8)
        let height = rowHeight * CGFloat(rows.count) + inset * 2 + footerHeight
        return NSSize(width: min(width, 600), height: height)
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
                x += numberWidth
            }
            let attributes: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: text]
            let size = (row as NSString).size(withAttributes: attributes)
            (row as NSString).draw(
                in: NSRect(x: x, y: frame.midY - size.height / 2, width: frame.maxX - x - 4, height: size.height),
                withAttributes: attributes)
        }
        if let footer = footer {
            let attributes: [NSAttributedString.Key: Any] = [
                .font: footerFont, .foregroundColor: NSColor.secondaryLabelColor,
            ]
            let size = (footer as NSString).size(withAttributes: attributes)
            (footer as NSString).draw(
                at: NSPoint(x: bounds.width - inset - 4 - size.width, y: bounds.height - inset - footerHeight + 2),
                withAttributes: attributes)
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
