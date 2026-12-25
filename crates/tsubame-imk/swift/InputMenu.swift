// The input method's items in the input menu, under the modes macOS lists
// itself. See docs/macos-frontend.md, "The input menu".

import Cocoa

/// The items. InputMethodKit asks the controller for them each time the
/// menu opens, and after every change of the marked text, and sends a
/// chosen item's action to the controller. The core lists them, with the
/// host's settings as it last read them, at most a second ago
/// (src/menu.rs, core.rs); without a core, only 設定を開く… is there.
enum InputMenu {
    static let openSettings = "設定を開く…"

    static func make(_ items: MenuItems?) -> NSMenu {
        let menu = NSMenu()
        // An item the core says cannot be chosen now (a switch whose
        // setting the host did not give, clearing without a host) is
        // shown dimmed: the menu's own enabling would enable every item
        // whose action the controller has.
        menu.autoenablesItems = false
        guard let items = items else {
            menu.addItem(NSMenuItem(
                title: openSettings,
                action: #selector(TsubameInputController.showSettings(_:)),
                keyEquivalent: ""))
            return menu
        }
        for entry in items.entries {
            if entry.isSeparator {
                menu.addItem(NSMenuItem.separator())
                continue
            }
            guard let title = entry.title, let action = action(entry.id) else { continue }
            let item = NSMenuItem(title: title, action: action, keyEquivalent: "")
            item.state = entry.checked == true ? .on : .off
            item.isEnabled = entry.enabled ?? true
            menu.addItem(item)
        }
        return menu
    }

    /// The controller's action for the item called `id`: one for each, as
    /// what InputMethodKit sends with an action is not the item itself.
    private static func action(_ id: String) -> Selector? {
        switch id {
        case "private": return #selector(TsubameInputController.switchPrivateMode(_:))
        case "presenting": return #selector(TsubameInputController.switchPresenting(_:))
        case "direct": return #selector(TsubameInputController.switchDirectInput(_:))
        case "clear-history": return #selector(TsubameInputController.clearHistory(_:))
        case "clear-learning": return #selector(TsubameInputController.clearLearning(_:))
        case "settings": return #selector(TsubameInputController.showSettings(_:))
        default: return nil
        }
    }
}
