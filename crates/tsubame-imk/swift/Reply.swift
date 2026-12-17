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
