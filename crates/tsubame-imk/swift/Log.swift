import Foundation
import os

/// The input method's lines in the system log. macOS 26 shows the text of
/// NSLog's messages as `<private>` in `log show`, so these go through
/// `Logger` with the text marked public. None of them holds anything
/// typed: which application, how long it took to answer, which value it
/// gave that cannot be, whether the core started.
enum Log {
    private static let logger = Logger(
        subsystem: Bundle.main.bundleIdentifier ?? "tsubame", category: "input method")

    /// Writes `message` to the system log, after "tsubame: ", as before
    /// (docs/macos-testing.md and ci-typing.sh look for it).
    static func note(_ message: String) {
        logger.notice("tsubame: \(message, privacy: .public)")
    }
}
