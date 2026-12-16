// Whether the application typed into runs in App Sandbox, asked of the
// kernel for its process (tsubame_sandboxed, which calls sandbox_check).
// Such an application gets what a program in an AppContainer gets on
// Windows: nothing typed in it is kept, and nothing typed elsewhere is
// suggested in it (docs/macos-frontend.md, "Sandboxed applications").
// When the answer cannot be had, the application counts as sandboxed.

import Cocoa
import InputMethodKit

enum ClientSandbox {
    /// Answers by process: a process does not leave its sandbox, nor
    /// enter one, while it runs.
    private static var known: [pid_t: Bool] = [:]
    /// The bundle identifiers already written to the log, with what was
    /// found for them.
    private static var logged: Set<String> = []

    /// Whether `client`'s application runs in App Sandbox, or cannot be
    /// told not to.
    static func sandboxed(_ client: IMKTextInput) -> Bool {
        let id = client.bundleIdentifier() ?? ""
        let processes = candidates(id)
        var answer = processes.isEmpty
        for pid in processes {
            if let sandboxed = known[pid] {
                answer = answer || sandboxed
                continue
            }
            switch tsubame_sandboxed(pid) {
            case 0:
                known[pid] = false
            case 1:
                known[pid] = true
                answer = true
            default:
                // Not kept: the next activation asks again.
                answer = true
            }
        }
        if logged.insert("\(id) \(answer)").inserted {
            let pids = processes.map { String($0) }.joined(separator: " ")
            NSLog("tsubame: %@ (process %@): %@", id.isEmpty ? "(no bundle identifier)" : id,
                  pids.isEmpty ? "not found" : pids,
                  answer ? "sandboxed, or not known: nothing kept, nothing suggested" : "not sandboxed")
        }
        return answer
    }

    /// The processes the client may be: the active application if it has
    /// the client's bundle identifier (the one typed into, as a rule), and
    /// otherwise every running one that has it.
    private static func candidates(_ id: String) -> [pid_t] {
        guard !id.isEmpty else { return [] }
        if let front = NSWorkspace.shared.frontmostApplication, front.bundleIdentifier == id {
            return [front.processIdentifier]
        }
        return NSRunningApplication.runningApplications(withBundleIdentifier: id).map(\.processIdentifier)
    }
}
