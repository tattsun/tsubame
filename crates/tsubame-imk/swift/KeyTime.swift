// When a key last went down anywhere in the system: the time alone, which
// macOS tells any program, in App Sandbox too, without a permission. Which
// key it was is not asked, and there is no call here that could say.

import CoreGraphics
import Foundation

enum KeyTime {
    /// In seconds of the system's uptime; nil if the system's answer
    /// cannot be one.
    static func last(now: TimeInterval) -> TimeInterval? {
        time(ago: CGEventSource.secondsSinceLastEventType(.hidSystemState, eventType: .keyDown), now: now)
    }

    /// `ago` seconds before `now`, if there was such a time.
    static func time(ago: TimeInterval, now: TimeInterval) -> TimeInterval? {
        // Not so for an answer that is no number either.
        guard ago >= 0, ago <= now else { return nil }
        return now - ago
    }
}
