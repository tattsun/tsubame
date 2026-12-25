// The updater's preferences (domain io.github.tattsun.tsubame.update,
// TSUBAME_UPDATE_DOMAIN in packaging/macos/ids.sh; docs/updater.md, "macOS"):
//
// * AutomaticChecks, the switch. Absent: on. A configuration profile that
//   sets it decides instead; a value it forces that is not a Boolean is
//   off, as the updater reads it.
// * LastCheck, what the updater last found, which the core puts in
//   sentences of its own.
//
// This app reads both and writes the switch, through the one exception its
// App Sandbox has for them
// (com.apple.security.temporary-exception.shared-preference.read-write in
// tsubame-settings.entitlements). It uses no preferences but these and its
// own.

import Foundation

enum UpdaterPreferences {
    static let domain = "io.github.tattsun.tsubame.update" as CFString
    static let automatic = "AutomaticChecks" as CFString
    static let lastCheck = "LastCheck" as CFString

    struct State: Sendable {
        let on: Bool
        let forced: Bool
        let last: String?
    }

    /// The switch and the last result, as the updater reads and left them.
    static func read() -> State {
        CFPreferencesAppSynchronize(domain)
        let value = boolean(CFPreferencesCopyAppValue(automatic, domain))
        let forced = CFPreferencesAppValueIsForced(automatic, domain)
        let on = value ?? !forced
        let last = CFPreferencesCopyAppValue(lastCheck, domain) as? String
        return State(on: on, forced: forced, last: last)
    }

    /// A Boolean's value; nil for anything else, a number among them
    /// (which Swift would otherwise read as one).
    static func boolean(_ value: CFPropertyList?) -> Bool? {
        guard let value, CFGetTypeID(value) == CFBooleanGetTypeID() else { return nil }
        return CFBooleanGetValue(unsafeBitCast(value, to: CFBoolean.self))
    }

    /// The user's switch.
    static func set(_ on: Bool) {
        CFPreferencesSetAppValue(automatic, on ? kCFBooleanTrue : kCFBooleanFalse, domain)
        CFPreferencesAppSynchronize(domain)
    }
}
