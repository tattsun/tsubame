// The updater's preferences, domain io.github.tattsun.tsubame.update
// (TSUBAME_UPDATE_DOMAIN in packaging/macos/ids.sh), in the user's
// ~/Library/Preferences:
//
//   AutomaticChecks  Boolean  the user's switch (the settings app's 更新
//                             page); absent: on. A configuration profile
//                             that sets it (managed preferences) decides
//                             instead, for every user it applies to; a
//                             value it forces that is not a Boolean is off.
//   LastCheck        String   what the last check found, in the lines of
//                             the Windows updater's status.txt (checked,
//                             outcome, version, result), which the
//                             settings app shows. Nothing decides by it.
//
// Both programs are in App Sandbox and reach this one domain in
// ~/Library/Preferences through the same exception of their entitlements
// (com.apple.security.temporary-exception.shared-preference.read-write in
// tsubame-update.entitlements and tsubame-settings.entitlements); it is
// not the updater's own identifier, whose preferences App Sandbox keeps in
// its container. What the updater decides by (the sequence number, the
// statement's serial) is in its state file in its container, never here.

import Foundation

enum Preferences {
    static let domain = "io.github.tattsun.tsubame.update" as CFString
    static let automatic = "AutomaticChecks" as CFString
    static let lastCheck = "LastCheck" as CFString

    enum DecidedBy {
        case user
        case organisation
    }

    /// Whether automatic updates are on, and who decided: an
    /// organisation's value that is not a Boolean (a number or a string
    /// included) means off; the user's that is none, the default, on.
    static func automaticChecks() -> (Bool, DecidedBy) {
        let value = boolean(CFPreferencesCopyAppValue(automatic, domain))
        if CFPreferencesAppValueIsForced(automatic, domain) {
            return (value ?? false, .organisation)
        }
        return (value ?? true, .user)
    }

    /// A Boolean's value; nil for anything else, a number among them
    /// (which Swift would otherwise read as one).
    static func boolean(_ value: CFPropertyList?) -> Bool? {
        guard let value, CFGetTypeID(value) == CFBooleanGetTypeID() else { return nil }
        return CFBooleanGetValue(unsafeBitCast(value, to: CFBoolean.self))
    }

    /// Keeps what the last check found, for the settings app.
    static func keep(lastCheck text: String) {
        CFPreferencesSetAppValue(lastCheck, text as CFString, domain)
        CFPreferencesAppSynchronize(domain)
    }
}
