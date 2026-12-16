// The Rust core (src/ffi.rs) as Swift sees it: each call returns a Reply,
// or nil if the core is not started or has stopped.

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
}

enum Core {
    /// Decodes and frees a reply.
    private static func take(_ raw: UnsafeMutablePointer<CChar>?) -> Reply? {
        guard let raw = raw else { return nil }
        defer { tsubame_free(raw) }
        let data = Data(bytes: raw, count: strlen(raw))
        return try? JSONDecoder().decode(Reply.self, from: data)
    }

    static func start(service: String, hostCode: String?) -> Bool {
        guard let hostCode = hostCode else { return tsubame_start(service, nil) }
        return tsubame_start(service, hostCode)
    }

    static func activate(mode: String?, secure: Bool, sandboxed: Bool) -> Reply? {
        guard let mode = mode else { return take(tsubame_activate(nil, secure, sandboxed)) }
        return mode.withCString { take(tsubame_activate($0, secure, sandboxed)) }
    }

    static func finish() -> Reply? { take(tsubame_finish()) }

    static func terminated() -> Reply? { take(tsubame_terminated()) }

    static func key(
        code: UInt16, modifiers: UInt64, chars: String, jis: Bool, secure: Bool, sandboxed: Bool
    ) -> Reply? {
        take(tsubame_key(code, modifiers, chars, jis, secure, sandboxed))
    }

    static func afterKey() -> Reply? { take(tsubame_after_key()) }

    static func poll() -> Reply? { take(tsubame_poll()) }

    static func choose(_ index: Int) -> Reply? {
        guard let index = UInt32(exactly: index) else { return nil }
        return take(tsubame_choose(index))
    }

    static func selectMode(_ mode: String) -> Reply? { take(tsubame_select_mode(mode)) }

    static func reconvert(_ text: String, start: Int, end: Int) -> Reply? {
        guard let start = UInt32(exactly: start), let end = UInt32(exactly: end) else { return nil }
        return take(tsubame_reconvert(text, start, end))
    }
}
