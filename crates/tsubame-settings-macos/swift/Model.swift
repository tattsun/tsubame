// What the window shows, kept on the main actor. Every call to the core
// runs off it, one at a time and in order: a request to the engine host
// may wait for it.

import Foundation
import Observation

@MainActor
@Observable
final class Model {
    /// The window as the core last described it.
    private(set) var screen: Screen
    /// The page shown, by its place in the list.
    var page: Int?
    /// The last call to the core; the next one waits for it.
    @ObservationIgnored private var last: Task<Void, Never>?

    init() {
        let info = Bundle.main.infoDictionary ?? [:]
        // The host's Mach service, and the hash of the host's code that
        // sign-bundle.sh wrote when it signed the bundle: the app accepts
        // no other program as the host.
        _ = Core.start(
            service: info["TsubameHostService"] as? String,
            hostCode: info["TsubameHostCodeHash"] as? String,
            dataDir: Model.dataDirectory())
        screen = Core.view(ask: false) ?? Screen.empty
        page = Launch.page
    }

    /// The folder of the user's data as the engine host has it. In App
    /// Sandbox the home directory Foundation names is the app's container;
    /// the account's own is in the user database.
    private static func dataDirectory() -> String? {
        guard let entry = getpwuid(getuid()), let home = entry.pointee.pw_dir else { return nil }
        return String(cString: home) + "/Library/Application Support/tsubame"
    }

    /// The page shown.
    var shown: Page? {
        let pages = screen.pages
        guard !pages.isEmpty else { return nil }
        guard let page = page, pages.indices.contains(page) else { return pages[0] }
        return pages[page]
    }

    func refresh() { run { Core.view(ask: true) } }

    func toggle(_ id: String, _ on: Bool) { run { Core.toggle(id, on) } }

    func choose(_ id: String, _ index: Int) { run { Core.choose(id, index) } }

    private func run(_ call: @escaping @Sendable () -> Screen?) {
        let previous = last
        last = Task {
            await previous?.value
            let screen = await Task.detached { call() }.value
            if let screen = screen {
                self.screen = screen
            }
        }
    }
}
