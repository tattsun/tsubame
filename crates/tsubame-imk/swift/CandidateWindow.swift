// The candidate window and the suggestions under the composition, drawn by
// tsubame. Not drawn yet: Space walks the candidates in the composition
// itself until the window comes.

import Cocoa
import InputMethodKit

final class CandidateWindow {
    static let shared = CandidateWindow()

    func show(
        _ candidates: Reply.Candidates?, suggestions: Reply.Suggestions?, marked: Reply.Marked?,
        client: IMKTextInput
    ) {}

    func hide() {}
}
