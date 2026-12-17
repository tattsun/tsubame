// The InputMethodKit controller: one per client, made and kept by
// IMKServer. It only passes what it is told on to the session, which holds
// the state (Session.swift).

import Carbon
import Cocoa
import InputMethodKit

@objc(TsubameInputController)
final class TsubameInputController: IMKInputController {
    override func recognizedEvents(_ sender: Any!) -> Int {
        Int(NSEvent.EventTypeMask.keyDown.rawValue)
    }

    override func handle(_ event: NSEvent!, client sender: Any!) -> Bool {
        guard let event = event, event.type == .keyDown,
              let client = sender as? IMKTextInput
        else { return false }
        return Session.shared.key(event, client: client, controller: self)
    }

    override func activateServer(_ sender: Any!) {
        super.activateServer(sender)
        if let client = sender as? IMKTextInput {
            Session.shared.activate(client: client, controller: self)
        }
    }

    override func deactivateServer(_ sender: Any!) {
        if let client = sender as? IMKTextInput {
            Session.shared.deactivate(client: client, controller: self)
        }
        super.deactivateServer(sender)
    }

    override func commitComposition(_ sender: Any!) {
        if let client = sender as? IMKTextInput {
            Session.shared.finish(client: client, controller: self)
        }
    }

    override func setValue(_ value: Any!, forTag tag: Int, client sender: Any!) {
        guard tag == Int(kTextServiceInputModePropertyTag),
              let mode = value as? String,
              let client = sender as? IMKTextInput
        else {
            super.setValue(value, forTag: tag, client: sender)
            return
        }
        Session.shared.selectMode(mode, client: client, controller: self)
    }

    override func menu() -> NSMenu! {
        InputMenu.make()
    }

    /// 設定を開く… in the input menu (InputMenu.swift).
    @objc func showSettings(_ sender: Any?) {
        SettingsApp.open()
    }
}
