// What the Rust core says after each call (src/reply.rs), as Swift decodes
// it, and the little that is made of it before it is drawn: the rows of the
// candidate window with their labels, and what VoiceOver is told. Plain
// Foundation, so that the tests (swift-tests/main.swift) build it without
// the core or a window.

import Foundation

/// What the core says after a call (src/reply.rs). Offsets are UTF-16.
struct Reply: Decodable {
    struct Span: Decodable {
        let start: Int
        let length: Int
        /// "input", "converted", "focused" or "unsure".
        let style: String
    }

    struct Marked: Decodable {
        let text: String
        let spans: [Span]
        let caret: Int
        /// Where the focused phrase starts and ends.
        let focus: [Int]
    }

    struct Candidates: Decodable {
        let items: [String]
        let selected: Int
        let position: Int
        let total: Int
        let more: Bool
        /// For each item, the name of its form if it is an entry of the
        /// block of character forms at the bottom of the list
        /// (docs/candidate-list.md), else null. A core that sends none
        /// (nil) has no labels to show.
        let labels: [String?]?

        /// The label beside item `index`, if it has one.
        func label(at index: Int) -> String? {
            guard let labels = labels, labels.indices.contains(index) else { return nil }
            return labels[index]
        }

        /// The labels of every item, nil where there is none: as many as
        /// there are items, whatever the core sent.
        var rowLabels: [String?] { items.indices.map { label(at: $0) } }

        /// What VoiceOver is told of the selected item: its text, the name
        /// of its form if it has one, and its place on the page.
        var spoken: String? {
            guard items.indices.contains(selected) else { return nil }
            return Reply.spoken(items[selected], label: label(at: selected), place: selected + 1)
        }
    }

    struct Suggestions: Decodable {
        let items: [String]
        let selected: Int?
        /// What the line at the bottom of the list says now: the key that
        /// picks from it, or the one that takes the selected item off it.
        /// Null for nothing.
        let hint: String?
        /// Everything that line can say while the list is up. The window
        /// keeps room for the widest, so that it does not change its size
        /// as the user goes through the list. Empty: there is no such line.
        let hints: [String]
    }

    let eaten: Bool
    let commit: String?
    let changed: Bool
    let marked: Marked?
    let candidates: Candidates?
    let suggestions: Suggestions?
    let mode: String
    let poll: Int?
    let retract: String?
    let reconvert: String?
    let replace: [Int]?
    /// Whether the application is one the user chose direct input for in
    /// the input menu (nil: the reply does not say).
    let direct: Bool?
    /// After an item of the input menu: what to tell the user.
    let said: String?

    /// What VoiceOver is told of an entry: `猫、2番目`, or with the name of
    /// its form `neko、すべて小文字、6番目`.
    static func spoken(_ text: String, label: String?, place: Int) -> String {
        if let label = label {
            return "\(text)、\(label)、\(place)番目"
        }
        return "\(text)、\(place)番目"
    }

    /// The list as VoiceOver reads it whole: each entry with its number,
    /// and with the name of its form if it has one.
    static func listed(_ rows: [String], labels: [String?]) -> String {
        rows.enumerated().map { entry -> String in
            let number = entry.offset + 1
            guard labels.indices.contains(entry.offset), let label = labels[entry.offset] else {
                return "\(number) \(entry.element)"
            }
            return "\(number) \(entry.element) \(label)"
        }.joined(separator: "、")
    }
}

/// The input method's items of the input menu, as the core lists them
/// (src/menu.rs), with the words of the window that asks and tells.
struct MenuItems: Decodable {
    struct Entry: Decodable {
        /// The item's name ("private", "clear-history", "settings", ...);
        /// "-" for a separator, which has nothing else.
        let id: String
        let title: String?
        let checked: Bool?
        let enabled: Bool?
        /// What is asked before it is done, if anything.
        let question: String?

        var isSeparator: Bool { id == "-" }
    }

    struct Buttons: Decodable {
        /// The button that does what was asked.
        let yes: String
        let no: String
        /// The button under what is said.
        let ok: String
    }

    let entries: [Entry]
    let buttons: Buttons
}
