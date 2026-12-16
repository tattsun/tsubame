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

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    let model = Model()

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.activate()
        model.refresh()
    }

    /// What the host has may have changed meanwhile (the command-line
    /// tool, another window): asked again whenever the app comes to the
    /// front.
    func applicationDidBecomeActive(_ notification: Notification) {
        model.refresh()
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }
}

@main
struct SettingsApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate

    var body: some Scene {
        Window(delegate.model.screen.title, id: "settings") {
            SettingsView()
                .environment(delegate.model)
                .preferredColorScheme(Launch.colorScheme)
                .frame(minWidth: 680, minHeight: 460)
        }
        .defaultSize(width: 800, height: 600)
        .windowResizability(.contentMinSize)
        .commands {
            // One window, and nothing to make.
            CommandGroup(replacing: .newItem) {}
        }
    }
}
