// What a client application says about its text, made safe to use. Any
// application can answer InputMethodKit's questions with any values, and
// one input method process serves them all: a value that Swift traps on
// (an overflow, a negative count where an unsigned one is wanted) or a
// frame that AppKit refuses would stop conversion in every application.
// Kept apart from AppKit's objects, so that CI can test it alone
// (crates/tsubame-imk/swift-tests/main.swift).

import CoreGraphics
import Foundation

enum ClientValues {
    /// The longest text and the farthest offset taken at their word: the
    /// Rust core is given 32-bit offsets.
    static let longest = Int(Int32.max)

    /// How far the text read for a reconversion reaches on either side of
    /// the selection, in UTF-16 units.
    static let reach = 64

    /// The part of the document a reconversion reads, and the selection in
    /// it: `start..<end` of the document; the selection is
    /// `selectionStart..<selectionEnd` of that part.
    struct Around: Equatable {
        let start: Int
        let end: Int
        let selectionStart: Int
        let selectionEnd: Int
    }

    /// What a reconversion reads around `selection`, in a document of
    /// `length` UTF-16 units. Nil for a selection or a length that cannot
    /// be, and for an empty document.
    static func around(_ selection: NSRange, length: Int) -> Around? {
        guard length >= 0, length <= longest,
              selection.location >= 0, selection.length >= 0,
              selection.location <= length,
              selection.length <= length - selection.location
        else { return nil }
        let start = max(0, selection.location - reach)
        let end = min(length, selection.location + selection.length + reach)
        guard end > start else { return nil }
        return Around(
            start: start, end: end,
            selectionStart: selection.location - start,
            selectionEnd: selection.location + selection.length - start)
    }

    /// The range of the `count` UTF-16 units just before a cursor at
    /// `selection`, if the selection is a cursor that has that many before
    /// it.
    static func before(_ selection: NSRange, count: Int) -> NSRange? {
        guard count >= 0, selection.length == 0,
              selection.location >= count, selection.location <= longest
        else { return nil }
        return NSRange(location: selection.location - count, length: count)
    }

    /// Farther than this from the origin, a rectangle is on no screen
    /// (macOS's screen space reaches a few tens of thousands of points).
    static let farthest: CGFloat = 1_000_000

    /// Whether `line`, the rectangle the client says a line of its text is
    /// in (screen coordinates), can be one: finite, not inverted, not
    /// empty in both directions at the origin (what a client that does not
    /// say gives), no taller than the tallest of `screens`, and not far
    /// away from every screen.
    static func usable(_ line: NSRect, screens: [NSRect]) -> Bool {
        let values = [line.origin.x, line.origin.y, line.size.width, line.size.height]
        guard values.allSatisfy({ $0.isFinite }),
              line.size.width >= 0, line.size.height >= 0,
              line != .zero
        else { return false }
        let tallest = screens.map { $0.height }.max() ?? 10_000
        guard line.size.height <= tallest else { return false }
        return [line.minX, line.maxX, line.minY, line.maxY].allSatisfy { abs($0) <= farthest }
    }

    /// `said` if it is usable, or else a point at `mouse`, as a last
    /// resort.
    static func line(_ said: NSRect, mouse: NSPoint, screens: [NSRect]) -> NSRect {
        if usable(said, screens: screens) {
            return said
        }
        return NSRect(x: mouse.x, y: mouse.y, width: 0, height: 0)
    }

    /// A screen: all of it, and the part windows may use (without the menu
    /// bar and the Dock).
    struct Screen {
        let frame: NSRect
        let visible: NSRect
    }

    /// The candidate window's frame, `size` large: under `line`, inside the
    /// visible part of the screen the line is on (or else the first
    /// screen); above the line if there is no room below.
    static func place(_ size: NSSize, under line: NSRect, screens: [Screen]) -> NSRect {
        let gap: CGFloat = 4
        let screen = screens.first { $0.frame.intersects(line.insetBy(dx: -1, dy: -1)) }
            ?? screens.first { $0.frame.contains(line.origin) }
            ?? screens.first
        let visible = screen?.visible ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        var frame = NSRect(
            x: line.minX, y: line.minY - gap - size.height, width: size.width, height: size.height)
        if frame.minY < visible.minY {
            frame.origin.y = line.maxY + gap
        }
        frame.origin.x = min(max(frame.minX, visible.minX), visible.maxX - size.width)
        frame.origin.y = min(max(frame.minY, visible.minY), visible.maxY - size.height)
        return frame
    }

    /// How many times more a value that cannot be is written to the
    /// system log; a client that gives them gives them over and over.
    private static var logsLeft = 20

    /// Writes to the system log that the client said something that cannot
    /// be (`what`), and what is done instead.
    static func refused(_ what: String) {
        guard logsLeft > 0 else { return }
        logsLeft -= 1
        NSLog("tsubame: the application said %@, which cannot be; it is not used", what)
    }
}
