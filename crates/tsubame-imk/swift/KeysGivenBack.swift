// Keys the input method gives back in the middle of a composition: the
// application puts such a key in its text as it is, beside what is being
// composed. Each kind of reason gets one line in the system log, so that
// a letter found there unconverted can be told from one that never came
// to the input method, for which there is no line. A line has the kind
// of reason and nothing else: not the key, what is typed or where.

import Foundation

struct KeysGivenBack {
    enum Reason: String, CaseIterable {
        case noClient = "it came without its client"
        case noCore = "the core is not started or has stopped"
        case noCharacter = "it came without a character"
        case notTaken = "the input method does not take it"
    }

    private var composing = false
    /// The reasons written during this composition.
    private var written: Set<Reason> = []

    /// What the client was just told to show: a composition, or none.
    mutating func shown(composition: Bool) {
        composing = composition
        if !composition {
            written = []
        }
    }

    /// The line for a key that goes back to the application: nil when
    /// nothing is composed (a shortcut commits the composition first), and
    /// for a reason already written during this composition, so that a key
    /// held down writes one line.
    mutating func line(_ reason: Reason) -> String? {
        guard composing, written.insert(reason).inserted else { return nil }
        return "a key went back to the application in the middle of a composition: \(reason.rawValue)"
    }
}
