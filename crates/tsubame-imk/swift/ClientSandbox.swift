// Whether the application typed into runs in App Sandbox, asked of the
// kernel for its process (tsubame_sandboxed, which calls sandbox_check).
// Such an application gets what a program in an AppContainer gets on
// Windows: nothing typed in it is kept, and nothing typed elsewhere is
// suggested in it (docs/macos-frontend.md, "Applications in App
// Sandbox"). When the answer cannot be had, the application counts as
// sandboxed.

import Cocoa
import InputMethodKit

enum ClientSandbox {
    /// Answers by process: a process does not leave its sandbox, nor
    /// enter one, while it runs.
    private static var answers: [pid_t: Bool] = [:]
    /// The bundle identifiers already written to the log, with what was
    /// found for them.
    private static var logged: Set<String> = []

    /// Whether `client`'s application runs in App Sandbox, or cannot be
    /// told not to.
    static func sandboxed(_ client: IMKTextInput) -> Bool {
        let id = client.bundleIdentifier() ?? ""
        let processes = candidates(id)
        var sandboxed = false
        var unknown = processes.isEmpty
        for pid in processes {
            if let answer = answers[pid] {
                sandboxed = sandboxed || answer
                continue
            }
            switch tsubame_sandboxed(pid) {
            case 0:
                answers[pid] = false
            case 1:
                answers[pid] = true
                sandboxed = true
            default:
                // Not kept: the next activation asks again.
                unknown = true
            }
        }
        let found = sandboxed ? "sandboxed" : unknown ? "not known" : "not sandboxed"
        if logged.insert("\(id) \(found)").inserted {
            let pids = processes.map { String($0) }.joined(separator: " ")
            let name = id.isEmpty ? "(no bundle identifier)" : id
            let cost = sandboxed || unknown ? ", so nothing is kept and nothing suggested" : ""
            Log.note("\(name) (process \(pids.isEmpty ? "not found" : pids)): \(found)\(cost)")
        }
        return sandboxed || unknown
    }

    /// The processes the client may be: of the running applications with
    /// the client's bundle identifier, the active one (the one typed into,
    /// as a rule), and otherwise all of them. (Not NSWorkspace, which can
    /// open URLs: the import check refuses it to the input method.)
    private static func candidates(_ id: String) -> [pid_t] {
        guard !id.isEmpty else { return [] }
        let apps = NSRunningApplication.runningApplications(withBundleIdentifier: id)
        if let active = apps.first(where: { $0.isActive }) {
            return [active.processIdentifier]
        }
        return apps.map(\.processIdentifier)
    }
}
