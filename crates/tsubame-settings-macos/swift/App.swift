// tsubame's settings app: one window with the pages of the Windows
// settings program, drawn by SwiftUI from what the Rust core describes,
// and changed through the engine host, which it reaches through the
// launchd agent's Mach service. See docs/macos-frontend.md, "The settings
// app".

import AppKit
import SwiftUI

/// What the command line may choose, as user defaults (`-TsubamePage 3`):
/// CI opens each page this way for its pictures.
enum Launch {
    /// The page to open first, 1 being 全般; nil: the first.
    static var page: Int? {
        let page = UserDefaults.standard.integer(forKey: "TsubamePage")
        return page > 0 ? page - 1 : nil
    }

    /// `light` or `dark` whatever the system's appearance is; otherwise
    /// the system's.
    static var colorScheme: ColorScheme? {
        switch UserDefaults.standard.string(forKey: "TsubameAppearance") ?? "" {
        case "dark": return .dark
        case "light": return .light
        default: return nil
        }
    }
}

// No application delegate: conforming to NSApplicationDelegate would put
// the names of all its methods into the program, among them
// application:openURLs: and one about CloudKit, which the import check
// refuses in any program of tsubame. The app quits when its window
// closes because that window is its first scene (SwiftUI's Window), and
// it watches for coming to the front with a notification.
@main
struct SettingsApp: App {
    @State private var model = Model()

    var body: some Scene {
        Window(model.screen.title, id: "settings") {
            SettingsView()
                .environment(model)
                .preferredColorScheme(Launch.colorScheme)
                .frame(minWidth: 680, minHeight: 460)
                .onAppear {
                    NSApp.activate()
                    model.watchActivation()
                    model.refresh()
                }
        }
        .defaultSize(width: 800, height: 600)
        .windowResizability(.contentMinSize)
        .commands {
            // One window of each, and nothing to make.
            CommandGroup(replacing: .newItem) {}
        }

        // The windows the pages open (ListViews.swift, ImportView.swift).
        Window(model.dictionary?.title ?? "", id: "dictionary") {
            DictionaryWindow()
                .environment(model)
                .preferredColorScheme(Launch.colorScheme)
        }
        .defaultSize(width: 720, height: 480)
        Window(model.dictionary?.form.addTitle ?? "", id: "word") {
            WordWindow()
                .environment(model)
                .preferredColorScheme(Launch.colorScheme)
        }
        .windowResizability(.contentSize)
        Window(model.learned?.title ?? "", id: "learned") {
            LearnedWindow()
                .environment(model)
                .preferredColorScheme(Launch.colorScheme)
        }
        .defaultSize(width: 620, height: 480)
        Window(model.importing?.title ?? "", id: "import") {
            ImportWindow()
                .environment(model)
                .preferredColorScheme(Launch.colorScheme)
        }
        .defaultSize(width: 620, height: 560)
    }
}
