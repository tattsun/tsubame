// The input method's items in the input menu, under the modes macOS lists
// itself. See docs/macos-frontend.md, "The input menu".

import Cocoa

/// The items. InputMethodKit asks the controller for them each time the
/// menu opens, and sends a chosen item's action to the controller.
enum InputMenu {
    static let openSettings = "設定を開く…"

    static func make() -> NSMenu {
        let menu = NSMenu()
        // TSU-89 puts private mode and clearing the input history and what
        // was learned here, above this item, with a separator between.
        menu.addItem(NSMenuItem(
            title: openSettings,
            action: #selector(TsubameInputController.showSettings(_:)),
            keyEquivalent: ""))
        return menu
    }
}
