// The windows the pages open, as the Rust core describes them
// (src/lists.rs): the dictionary tool with the word form, and the lists of
// what was learned. A row is named by its place in `rows`.

import Foundation

struct DictionaryScreen: Decodable, Sendable {
    let title: String
    let search: String
    let query: String
    let columns: [String]
    let rows: [WordRow]
    let count: String
    /// What the window says while the dictionary is empty; "" otherwise.
    let empty: String
    let message: String?
    let failed: Bool
    let add: String
    let edit: String
    let delete: String
    let importLabel: String
    let close: String
    let cancel: String
    let form: FormTexts
}

struct WordRow: Decodable, Sendable, Hashable {
    let reading: String
    let word: String
    let pos: String
    let comment: String
}

struct FormTexts: Decodable, Sendable {
    let addTitle: String
    let editTitle: String
    let word: String
    let reading: String
    let pos: String
    let comment: String
    let readingHint: String
    let register: String
    let change: String
    let posChoices: [String]
    let defaultPos: String
}

struct LearnedScreen: Decodable, Sendable {
    let title: String
    let note: String
    let search: String
    let columns: [String]
    let rows: [LearnedRow]
    let count: String
    let empty: String
    let message: String?
    let failed: Bool
    /// The button that takes rows off the list, and whether to ask first:
    /// what goes back to the suggestions is not lost.
    let delete: String
    let asks: Bool
    let close: String
    let cancel: String
}

struct LearnedRow: Decodable, Sendable, Hashable {
    let reading: String
    let text: String
    let mark: String
}

/// A row of a table, by its place in the core's rows.
struct Placed<Row: Hashable>: Identifiable, Hashable {
    let id: Int
    let row: Row

    static func all(_ rows: [Row]) -> [Placed<Row>] {
        rows.enumerated().map { Placed(id: $0.offset, row: $0.element) }
    }
}

/// What the word form holds.
struct WordFields: Sendable {
    var word = ""
    var reading = ""
    var pos = ""
    var comment = ""
}

extension Core {
    private static func withRows<R>(_ rows: [Int], _ body: (UnsafePointer<UInt32>?, Int) -> R) -> R {
        let numbers = rows.compactMap { UInt32(exactly: $0) }
        return numbers.withUnsafeBufferPointer { body($0.baseAddress, $0.count) }
    }

    private static func withFields<R>(
        _ fields: WordFields,
        _ body: (UnsafePointer<CChar>?, UnsafePointer<CChar>?, UnsafePointer<CChar>?, UnsafePointer<CChar>?) -> R
    ) -> R {
        withText(fields.word) { word in
            withText(fields.reading) { reading in
                withText(fields.pos) { pos in
                    withText(fields.comment) { comment in body(word, reading, pos, comment) }
                }
            }
        }
    }

    static func dictionary(query: String?, reload: Bool) -> DictionaryScreen? {
        withText(query) { take(tsubame_settings_dictionary($0, reload)) }
    }

    static func addWord(_ fields: WordFields) -> DictionaryScreen? {
        withFields(fields) { take(tsubame_settings_add_word($0, $1, $2, $3)) }
    }

    static func editWord(row: Int, _ fields: WordFields) -> DictionaryScreen? {
        guard let row = UInt32(exactly: row) else { return nil }
        return withFields(fields) { take(tsubame_settings_edit_word(row, $0, $1, $2, $3)) }
    }

    static func deleteWords(_ rows: [Int]) -> DictionaryScreen? {
        withRows(rows) { take(tsubame_settings_delete_words($0, $1)) }
    }

    static func learned(list: Int, search: String?, reload: Bool) -> LearnedScreen? {
        guard let list = UInt32(exactly: list) else { return nil }
        return withText(search) { take(tsubame_settings_learned(list, $0, reload)) }
    }

    static func forget(list: Int, rows: [Int]) -> LearnedScreen? {
        guard let list = UInt32(exactly: list) else { return nil }
        return withRows(rows) { take(tsubame_settings_forget(list, $0, $1)) }
    }

    static func closeLearned() { tsubame_settings_close_learned() }

    /// What to ask before deleting `n` words (`what` 0) or forgetting `n`
    /// rows (1). Asks nothing of the host.
    static func question(_ what: Int, _ n: Int) -> String {
        guard let what = UInt32(exactly: what), let n = UInt32(exactly: n),
            let raw = tsubame_settings_question(what, n)
        else { return "" }
        defer { tsubame_settings_free(raw) }
        return String(cString: raw)
    }
}
