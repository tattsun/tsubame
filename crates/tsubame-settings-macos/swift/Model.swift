// What the windows show, kept on the main actor. Every call to the core
// runs off it, one at a time and in order: a request to the engine host
// may wait for it.

import AppKit
import Foundation
import Observation

@MainActor
@Observable
final class Model {
    /// The settings window as the core last described it.
    private(set) var screen: Screen
    /// The page shown, by its place in the list.
    var page: Int?
    /// The dictionary tool, once a window asked for it.
    private(set) var dictionary: DictionaryScreen?
    /// The list of what was learned that its window shows, and which one.
    private(set) var learned: LearnedScreen?
    private(set) var learnedList = 0
    /// The import window, while it is open.
    private(set) var importing: ImportScreen?
    @ObservationIgnored private var importOpen = false
    /// The last call to the core; the next one waits for it.
    @ObservationIgnored private var last: Task<Void, Never>?
    /// The observer of the app coming to the front, once watched.
    @ObservationIgnored private var activation: NSObjectProtocol?

    init() {
        let info = Bundle.main.infoDictionary ?? [:]
        // The host's Mach service, and the hash of the host's code that
        // sign-bundle.sh wrote when it signed the bundle: the app accepts
        // no other program as the host.
        _ = Core.start(
            service: info["TsubameHostService"] as? String,
            hostCode: info["TsubameHostCodeHash"] as? String,
            home: Model.homeDirectory())
        _ = Core.updates(UpdaterPreferences.read())
        screen = Core.view(ask: false) ?? Screen.empty
        page = Launch.page
    }

    /// The account's home folder, in which the core names the folder of
    /// the user's data as the engine host has it (a release's is its app
    /// group's container). In App Sandbox the home directory Foundation
    /// names is the app's container; the account's own is in the user
    /// database.
    private static func homeDirectory() -> String? {
        guard let entry = getpwuid(getuid()), let home = entry.pointee.pw_dir else { return nil }
        return String(cString: home)
    }

    /// The page shown.
    var shown: Page? {
        let pages = screen.pages
        guard !pages.isEmpty else { return nil }
        guard let page = page, pages.indices.contains(page) else { return pages[0] }
        return pages[page]
    }

    /// Runs `call` after the calls before it, off the main actor.
    private func perform<T: Sendable>(_ call: @escaping @Sendable () -> T?) async -> T? {
        let previous = last
        let task = Task { () -> T? in
            await previous?.value
            return await Task.detached { call() }.value
        }
        last = Task { _ = await task.value }
        return await task.value
    }

    /// Asks the core for the settings window again, without asking the
    /// host: what a change in another window changed on the pages.
    private func reread() async {
        if let screen = await perform({ Core.updates(UpdaterPreferences.read()) }) {
            self.screen = screen
        }
    }

    /// What the host has may have changed meanwhile (the command-line
    /// tool, another window): asked again whenever the app comes to the
    /// front.
    func watchActivation() {
        guard activation == nil else { return }
        activation = NotificationCenter.default.addObserver(
            forName: NSApplication.didBecomeActiveNotification, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.refresh() }
        }
    }

    /// The host asked again, and the updater's preferences read again
    /// (what its last check found may have changed meanwhile).
    func refresh() {
        Task {
            let screen = await perform { () -> Screen? in
                _ = Core.updates(UpdaterPreferences.read())
                return Core.view(ask: true)
            }
            if let screen { self.screen = screen }
        }
    }

    /// A switch: the host's settings through the core; the updater's
    /// (`updates`), its own preference, written here.
    func toggle(_ id: String, _ on: Bool) {
        Task {
            let screen = await perform { () -> Screen? in
                guard id == "updates" else { return Core.toggle(id, on) }
                UpdaterPreferences.set(on)
                return Core.updates(UpdaterPreferences.read())
            }
            if let screen { self.screen = screen }
        }
    }

    func choose(_ id: String, _ index: Int) {
        Task {
            if let screen = await perform({ Core.choose(id, index) }) { self.screen = screen }
        }
    }

    // The dictionary tool.

    func openDictionary() {
        Task {
            if let dictionary = await perform({ Core.dictionary(query: nil, reload: true) }) {
                self.dictionary = dictionary
            }
        }
    }

    func searchDictionary(_ query: String) {
        Task {
            if let dictionary = await perform({ Core.dictionary(query: query, reload: false) }) {
                self.dictionary = dictionary
            }
        }
    }

    /// Adds the word, or changes the one in row `row`; what it came to.
    func saveWord(_ fields: WordFields, row: Int?) async -> DictionaryScreen? {
        let dictionary = await perform { () -> DictionaryScreen? in
            if let row { return Core.editWord(row: row, fields) }
            return Core.addWord(fields)
        }
        if let dictionary { self.dictionary = dictionary }
        await reread()
        return dictionary
    }

    func deleteWords(_ rows: [Int]) {
        Task {
            if let dictionary = await perform({ Core.deleteWords(rows) }) {
                self.dictionary = dictionary
            }
            await reread()
        }
    }

    // The lists of what was learned.

    func openLearned(_ list: Int) {
        learnedList = list
        Task {
            if let learned = await perform({ Core.learned(list: list, search: nil, reload: true) }) {
                self.learned = learned
            }
        }
    }

    func searchLearned(_ search: String) {
        let list = learnedList
        Task {
            if let learned = await perform({ Core.learned(list: list, search: search, reload: false) }) {
                self.learned = learned
            }
        }
    }

    func forget(_ rows: [Int]) {
        let list = learnedList
        Task {
            if let learned = await perform({ Core.forget(list: list, rows: rows) }) {
                self.learned = learned
            }
            await reread()
        }
    }

    // The import window.

    func openImport() {
        importOpen = true
        Task {
            let screen = await perform { Core.importView() }
            show(screen)
        }
    }

    /// What the core said, while the window is open.
    private func show(_ screen: ImportScreen?) {
        if importOpen, let screen { importing = screen }
    }

    /// Reads the file the user chose in the open panel. App Sandbox lets
    /// the app read it while the panel's grant is held.
    func openImportFile(_ url: URL) {
        let path = url.path(percentEncoded: false)
        let name = url.lastPathComponent
        let granted = url.startAccessingSecurityScopedResource()
        Task {
            let screen = await perform { Core.importOpen(path: path, name: name) }
            if granted { url.stopAccessingSecurityScopedResource() }
            show(screen)
        }
    }

    /// Adds the file's entries a step at a time, each its own call, so
    /// that the stop button and the other windows get their turn between
    /// them. Then the pages and the dictionary tool are read again.
    func startImport() {
        Task {
            var screen = await perform { Core.importStart() }
            while let now = screen, now.running {
                show(now)
                screen = await perform { Core.importStep() }
            }
            show(screen)
            await reread()
            if dictionary != nil,
                let dictionary = await perform({ Core.dictionary(query: nil, reload: true) })
            {
                self.dictionary = dictionary
            }
        }
    }

    func stopImport() {
        Task {
            let screen = await perform { Core.importStop() }
            show(screen)
        }
    }

    /// The import window closed: a running import stops, and the core
    /// forgets the file's entries.
    func closeImport() {
        importOpen = false
        importing = nil
        Task {
            _ = await perform { () -> Bool? in
                Core.closeImport()
                return true
            }
            await reread()
        }
    }

    /// The list's window closed: neither the core nor the window keeps it.
    func closeLearned() {
        learned = nil
        Task {
            _ = await perform { () -> Bool? in
                Core.closeLearned()
                return true
            }
        }
    }
}
