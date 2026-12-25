// Whose composition the core has: the client typed into, told from the ones
// left before it. The core has one composition for the whole process, and
// the applications tell the input method each on its own that they are
// typed into or left. So the one that was left can say so late, when
// another is typed into already: it must neither end what is composed there
// nor get it. And what was still composed in the one that was left is
// finished when the other begins, and waits here until the one it was typed
// into says that it was left, as if that had come in time. Only where macOS
// connected the same application anew does it go on in the new client.

import Foundation

/// `Client`: InputMethodKit's object for a client, the same one in every
/// call from it. Only whether two are the same object is asked.
struct ClientInUse<Client> {
    /// The most texts that wait: those of applications that ended before
    /// they said that they were left are never asked for.
    static var most: Int { 8 }

    /// The client typed into; nil: none is.
    private(set) var current: Client?
    /// What clients left before are still to get. Each is kept, so that no
    /// other object can take its place in memory and be given its text.
    private var waiting: [(client: Client, text: String)] = []

    private static func same(_ a: Client, _ b: Client) -> Bool {
        (a as AnyObject) === (b as AnyObject)
    }

    func isCurrent(_ client: Client) -> Bool {
        guard let current = current else { return false }
        return Self.same(current, client)
    }

    /// `client` is typed into from now on.
    mutating func use(_ client: Client) { current = client }

    /// A key came from a client that was not activated, while another is
    /// typed into: whether what is composed goes on in it. macOS can close
    /// an application's connection in the middle of a word and make a new
    /// one, with a new client; the old one may never say that it was left,
    /// and what waited for that would be lost. `app`, `before`: the bundle
    /// identifiers of the new client and of the one in use, nil where one
    /// is not known. Only surely the same application gets it, and never
    /// with secure input on.
    static func goesOn(in app: String?, before: String?, secure: Bool) -> Bool {
        guard !secure, let app = app, !app.isEmpty, let before = before else { return false }
        return app == before
    }

    /// The client typed into was left.
    mutating func leave() { current = nil }

    /// Another client is about to be typed into, and the one in use has not
    /// said that it was left: `text` was composed there and waits for that.
    mutating func keep(_ text: String) {
        guard let current = current else { return }
        waiting.append((current, text))
        if waiting.count > Self.most {
            waiting.removeFirst()
        }
    }

    /// What `client` is still to get, which it gets now.
    mutating func due(_ client: Client) -> String? {
        let texts = waiting.filter { Self.same($0.client, client) }.map { $0.text }
        guard !texts.isEmpty else { return nil }
        waiting.removeAll { Self.same($0.client, client) }
        return texts.joined()
    }
}
