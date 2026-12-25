// The Rust core (src/ffi.rs) as Swift sees it: each call returns the whole
// window (src/app.rs), or nil if the core has stopped. Every text in it is
// the core's.

import Foundation

/// The window: its pages, and what the engine host reported.
struct Screen: Decodable, Sendable {
    let title: String
    /// Nothing has been asked yet.
    let connecting: Bool
    /// Why nothing is known; every control but the updater's switch is
    /// disabled then.
    let error: String?
    /// What the last change came to, if it failed.
    let message: String?
    let connectingText: String
    let retry: String
    let pages: [Page]

    /// Before the core answers at all.
    static let empty = Screen(
        title: "tsubame", connecting: true, error: nil, message: nil, connectingText: "",
        retry: "", pages: [])
}

struct Page: Decodable, Sendable, Identifiable {
    let key: String
    let title: String
    let groups: [PageGroup]
    var id: String { key }
}

struct PageGroup: Decodable, Sendable, Identifiable {
    let title: String
    let items: [PageItem]
    var id: String { title }
}

/// One line of a group. `kind` is "toggle", "choice", "button", "text" or
/// "card".
struct PageItem: Decodable, Sendable, Identifiable {
    let id: String
    let kind: String
    let label: String
    let help: String?
    let enabled: Bool
    let on: Bool?
    let choices: [String]
    let selected: Int?
    let text: String
}

enum Core {
    /// Decodes and frees a window.
    static func take<T: Decodable>(_ raw: UnsafeMutablePointer<CChar>?) -> T? {
        guard let raw = raw else { return nil }
        defer { tsubame_settings_free(raw) }
        let data = Data(bytes: raw, count: strlen(raw))
        return try? JSONDecoder().decode(T.self, from: data)
    }

    static func withText<R>(_ text: String?, _ body: (UnsafePointer<CChar>?) -> R) -> R {
        guard let text = text else { return body(nil) }
        return text.withCString { body($0) }
    }

    /// Does no I/O. Whether the host can be asked at all.
    static func start(service: String?, hostCode: String?, home: String?) -> Bool {
        withText(service) { service in
            withText(hostCode) { hostCode in
                withText(home) { home in
                    tsubame_settings_start(service, hostCode, home)
                }
            }
        }
    }

    static func view(ask: Bool) -> Screen? { take(tsubame_settings_view(ask)) }

    static func toggle(_ id: String, _ on: Bool) -> Screen? {
        take(tsubame_settings_toggle(id, on))
    }

    /// The updater's switch and last result, as read from its preferences.
    static func updates(_ state: UpdaterPreferences.State) -> Screen? {
        withText(state.last) { take(tsubame_settings_updates(state.on, state.forced, $0)) }
    }

    static func choose(_ id: String, _ index: Int) -> Screen? {
        guard let index = UInt32(exactly: index) else { return nil }
        return take(tsubame_settings_choose(id, index))
    }
}
