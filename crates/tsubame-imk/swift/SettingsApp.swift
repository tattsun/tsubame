// The one program the input method may open: the settings app inside its
// own bundle, for 設定を開く… in the input menu (InputMenu.swift). See
// docs/macos-frontend.md, "The input menu".

import Cocoa

enum SettingsApp {
    /// Where the settings app is in `bundle`, from that bundle's own
    /// Info.plist (`info`): TsubameSettingsApp and TsubameSettingsID,
    /// which build-bundle.sh writes from ids.sh. Nil, and why, unless it
    /// names one app directly inside Contents/Helpers, reached through no
    /// link, whose identifier is the one named. Nothing from outside the
    /// bundle decides which program opens; the bundle's signature seals
    /// the Info.plist and the settings app with it.
    static func location(info: [String: Any], bundle: URL) -> (URL?, String) {
        guard let relative = info["TsubameSettingsApp"] as? String,
              let identifier = info["TsubameSettingsID"] as? String
        else { return (nil, "Info.plist names no settings app") }
        let helpers = "Contents/Helpers/"
        let name = String(relative.dropFirst(helpers.count))
        guard relative.hasPrefix(helpers), name.hasSuffix(".app"), !name.hasPrefix("."),
              !name.contains("/")
        else { return (nil, "TsubameSettingsApp is not one app in Contents/Helpers") }
        let root = bundle.resolvingSymlinksInPath()
        let url = root.appendingPathComponent(relative, isDirectory: true)
        guard url.resolvingSymlinksInPath().path == url.path else {
            return (nil, "\(relative) is a link")
        }
        guard let app = Bundle(url: url), app.bundleIdentifier == identifier else {
            return (nil, "\(relative) is not \(identifier)")
        }
        return (url, "")
    }

    /// Opens the settings app of this bundle through Launch Services,
    /// which starts it as an application of its own, in App Sandbox with
    /// its own entitlements (not as the input method's child, in the input
    /// method's sandbox), or brings it to the front if it runs already.
    static func open() {
        let (found, why) = location(info: Bundle.main.infoDictionary ?? [:], bundle: Bundle.main.bundleURL)
        guard let url = found else {
            Log.note("the settings app was not opened: \(why)")
            return
        }
        NSWorkspace.shared.openApplication(at: url, configuration: NSWorkspace.OpenConfiguration()) { _, error in
            if let error {
                Log.note("the settings app did not open: \(error.localizedDescription)")
            }
        }
    }
}
