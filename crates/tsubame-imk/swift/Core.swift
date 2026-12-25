// The Rust core (src/ffi.rs) as Swift sees it: each call returns a Reply
// (Reply.swift), or nil if the core is not started or has stopped.

import Foundation

enum Core {
    /// Decodes and frees a reply.
    private static func take(_ raw: UnsafeMutablePointer<CChar>?) -> Reply? {
        decode(Reply.self, raw)
    }

    /// Decodes and frees the JSON the core gave.
    private static func decode<T: Decodable>(_ type: T.Type, _ raw: UnsafeMutablePointer<CChar>?) -> T? {
        guard let raw = raw else { return nil }
        defer { tsubame_free(raw) }
        let data = Data(bytes: raw, count: strlen(raw))
        return try? JSONDecoder().decode(type, from: data)
    }

    /// Calls `body` with `text` as a C string, or with NULL if it is nil.
    private static func withText<R>(_ text: String?, _ body: (UnsafePointer<CChar>?) -> R) -> R {
        guard let text = text else { return body(nil) }
        return text.withCString { body($0) }
    }

    static func start(service: String, hostCode: String?) -> Bool {
        guard let hostCode = hostCode else { return tsubame_start(service, nil) }
        return tsubame_start(service, hostCode)
    }

    /// `again`: the client was typed into already; `app`: the bundle
    /// identifier its application gives.
    static func activate(again: Bool, mode: String?, secure: Bool, app: String?) -> Reply? {
        withText(mode) { mode in
            withText(app) { app in take(tsubame_activate(again, mode, secure, app)) }
        }
    }

    /// The input method's items of the input menu, in the application
    /// whose bundle identifier is `app`.
    static func menu(app: String?) -> MenuItems? {
        withText(app) { decode(MenuItems.self, tsubame_menu($0)) }
    }

    /// The item `id` of the input menu was chosen (and a question it asks
    /// answered yes) in the application whose bundle identifier is `app`.
    static func menuChoose(_ id: String, app: String?) -> Reply? {
        withText(app) { app in take(tsubame_menu_choose(id, app)) }
    }

    static func finish() -> Reply? { take(tsubame_finish()) }

    static func terminated() -> Reply? { take(tsubame_terminated()) }

    static func key(code: UInt16, modifiers: UInt64, chars: String, jis: Bool, secure: Bool) -> Reply? {
        take(tsubame_key(code, modifiers, chars, jis, secure))
    }

    static func afterKey() -> Reply? { take(tsubame_after_key()) }

    static func poll() -> Reply? { take(tsubame_poll()) }

    static func choose(_ index: Int) -> Reply? {
        guard let index = UInt32(exactly: index) else { return nil }
        return take(tsubame_choose(index))
    }

    static func selectMode(_ mode: String) -> Reply? { take(tsubame_select_mode(mode)) }

    /// How the core stands with the engine host, in words for the log.
    static func host() -> String { String(cString: tsubame_host()) }

    static func reconvert(_ text: String, start: Int, end: Int) -> Reply? {
        guard let start = UInt32(exactly: start), let end = UInt32(exactly: end) else { return nil }
        return take(tsubame_reconvert(text, start, end))
    }
}
