import Foundation
import os

/// The input method's lines in the system log. macOS 26 shows the text of
/// NSLog's messages as `<private>` in `log show`, so these go through
/// `Logger` with the text marked public. For that reason none of them may
/// hold anything typed, or say which key was pressed. They say how long an
/// application took to answer, which value it gave that cannot be, why a
/// key went back to it, whether the core started, and the like.
enum Log {
    private static let logger = Logger(
        subsystem: Bundle.main.bundleIdentifier ?? "tsubame", category: "input method")

    /// Writes `message` to the system log, after "tsubame: ".
    /// docs/macos-testing.md and ci-typing.sh look for some of these lines
    /// by their words.
    static func note(_ message: String) {
        logger.notice("tsubame: \(message, privacy: .public)")
    }
}
