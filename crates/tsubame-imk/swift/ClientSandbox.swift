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

    /// Kinds of key origin already written to the log.
    private static var origins: Set<String> = []

    /// Writes to the log, once for each application and kind, which
    /// process made a key it was given, as the event says: the client
    /// itself (a key it made and gave its own input context), no process,
    /// or another one. Only for the record: whether an application's own
    /// keys could be told from a person's (docs/macos-frontend.md).
    static func noteOrigin(_ event: NSEvent, client id: String) {
        guard origins.count < 64 else { return }
        let source = event.cgEvent.map { pid_t(truncatingIfNeeded: $0.getIntegerValueField(.eventSourceUnixProcessID)) }
        let kind: String
        switch source {
        case nil: kind = "no window-server event"
        case 0?: kind = "no process"
        case let pid? where candidates(id).contains(pid): kind = "the application itself"
        case _?: kind = "another process"
        }
        if origins.insert("\(id) \(kind)").inserted {
            NSLog("tsubame: keys for %@ made by %@ (process %@)", id.isEmpty ? "(no bundle identifier)" : id,
                  kind, source.map { String($0) } ?? "none")
        }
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
