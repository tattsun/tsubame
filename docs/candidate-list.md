# The candidate list

What a list of candidates holds and in what order, on Windows and macOS
alike: the state machine both frontends share (`tsubame-frontend`) makes
it, and each frontend only draws it. The list of suggestions while typing
([suggestions.md](suggestions.md)) is another list and has none of this.

A list is two parts:

1. **The candidates**, as the engine host ranks them: the dictionary's
   words, the language model's sentence, what was learned, the special
   conversions ([special-conversions.md](special-conversions.md)). A long
   list comes 64 at a time (protocol 8): moving past the last one there is
   asks for the next 64 ([windows-frontend.md](windows-frontend.md)).
2. **The block of forms** (TSU-123), always last: the phrase written out
   in six fixed ways, each with a short label beside it.

Every list of candidates has the block: a phrase's list in a conversion
(after ← → or Shift+← →, the focused phrase's), the list of a composition
converted as one phrase, and the list of a phrase being reconverted.

## The block of forms

| Label | What it writes | `neko` | `kusawww` | `Windowswo` | `2024nen` | The key that writes the same |
|---|---|---|---|---|---|---|
| すべてひらがな | the reading in hiragana, digits full-width as they were shown while typing | ねこ | くさｗｗｗ | Windowsを | ２０２４ねん | F6 |
| すべてカタカナ | the same in katakana | ネコ | クサｗｗｗ | Windowsヲ | ２０２４ネン | F7 |
| 全角英字 | the keys typed, in full-width letters | ｎｅｋｏ | ｋｕｓａｗｗｗ | Ｗｉｎｄｏｗｓｗｏ | ２０２４ｎｅｎ | F9, first press |
| 半角英字 | the keys as they were typed | neko | kusawww | Windowswo | 2024nen | F10, first press |
| 先頭だけ大文字 | the keys with the first letter a capital and the others small | Neko | Kusawww | Windowswo | 2024Nen | F10's capitalised spelling (`Neko` at its third press) |
| すべて小文字 | the keys in small letters | neko | kusawww | windowswo | 2024nen | none: F10 writes the keys as typed, which is the same unless capitals were typed |

Each form is written by the code the conversion keys use (`kana::Form` in
`tsubame-frontend`, called by `rewritten` for F6, F7, F9 and F10), so the
block and the keys cannot disagree; the state machine's tests choose each
form from the block and press its key on the same phrase and compare
(`tests/forms.rs`).

The letters are **the keys typed**, not the reading spelled back:
laughter typed as `www` is `ｗｗｗ` in the reading since TSU-112
([romaji.md](romaji.md)), and the block's 半角英字 of `kusawww` is still
`kusawww`, as F10's is. Where a phrase of a conversion is only part of
what was typed, its letters are the keys of that phrase.

### When there are no letters

The four forms that spell keys are left out, and the block is すべてひらがな
and すべてカタカナ only, when the keys are not letters typed in romaji:

* **Kana input** (JIS kana): the keys are kana keys, and their letters
  (`at` for ちか) are not something anyone writes from a list. F9 and F10
  still write them, as in Microsoft IME
  ([windows-frontend.md](windows-frontend.md)).
* **Reconversion**: the text was committed earlier and its keys are gone.
* **Keys no longer known**: an edit in the middle of the composition that
  split a syllable (see "The cursor" in windows-frontend.md), or a key
  that is not a printable ASCII character.

### Live conversion

In a live composition the host shows the reading converted after every
key; the state machine now keeps the record of the keys behind it as an
ordinary composition does, for keys typed and deleted at the end. So F9,
F10 and the block's letters write the keys typed there too. (Before
TSU-123 they wrote the kana there, `ねこ` for `neko`, since the keys were
not kept once the host had shown the composition.) An edit elsewhere than
at the end makes the keys unknown, and the block is then the kana only.

### Duplicates

* A form that the host also offers as a candidate (the phrase in katakana
  often is one) is in **both places**: where the host ranked it, and in
  the block. The block keeps its six places, whatever the candidates are,
  so that it always looks the same and is always the same number of ↑
  presses away.
* Two forms with the same text (`neko` as typed and in small letters) both
  stay, for the same reason.
* The frontend no longer adds the reading in hiragana and katakana to the
  candidates itself when the host is away: the block has them.

## Moving to the block

* **↑ from the first candidate** goes round to the last entry of the list,
  the block's すべて小文字, at once. So does ↑ (or Shift+Space) on a
  phrase that was converted but whose list is not open yet: the list opens
  there. ↑ again goes up through the block.
* **↓ from the block's last entry** goes round to the first candidate.
* A list that goes on past what came (the footer says `64/70+`): ↓ or
  PageDown past the last candidate there is asks for the next 64, which go
  in above the block; the block moves down with them. Going to the block
  with ↑ never asks for more. From the block, ↓ goes round to the first candidate; it
  does not ask either.
* The position in the footer and for screen readers counts the block:
  `70/70` is the block's last entry of a list of 64 candidates.
* Digits pick from the page shown, the block's entries too, and a click on
  one takes it, as for any candidate.

## Learning

A form taken from the block is committed as the same form written with its
key would be: as chosen with a key (protocol 12, `Chosen::Key`), not as
chosen from the list ([learning.md](learning.md)). The host learns a
spelling only where it has a path through the reading, so letters for a
kana reading (`neko` for ねこ) teach nothing at all: no lesson, no change
to the history of suggestions, and the next conversion of ねこ is what it
was. Katakana teaches what F7 teaches. This is tested in the engine
(`letters_chosen_for_a_kana_reading_teach_nothing`), the host
(`letters_chosen_with_a_key_teach_nothing`) and the state machine
(`a_choice_from_the_block_is_a_choice_made_with_a_key`).

## The labels on screen

The labels are the frontend's own constants (`kana::Form::label`), plain
Japanese of at most eight characters; nothing about them goes over the
connection to the host.

* **Windows** (the candidate window, `tsubame-tsf/src/window.rs`): at the
  right end of the entry's row, in the colours of the entries' numbers (the
  secondary text colour; the selected entry's text colour on the selected
  row; in high contrast the scheme's window text). A page with a label is
  wider by the widest label and the room before it (`layout.rs`). UI
  Automation gives the label as the entry's `ItemStatus`, as it gives the
  language model's ✦ (`access.rs`); the probe reads it there, and Narrator
  itself has not been tried with it. The
  text service's diagnostics say which rows of the page were drawn with a
  label (`labels=`) and count the pages shown with the block
  (`count.forms_listed`). An application that draws the list itself
  (`ITfCandidateListUIElement`, UI-less mode) gets the block's entries
  without their labels: the interface has no place for them.
* **macOS** (`tsubame-imk/swift/CandidateWindow.swift`): right-aligned in
  the row, in the secondary label colour (the selected row's text colour
  when selected), at 12 points beside the entries' 16. The core sends the
  labels with the page (`labels` in its reply, `null` for a candidate);
  VoiceOver is told `neko、すべて小文字、6番目` for the selected entry, and
  each row of the list with its label.

## Versions

There is no change to the protocol (it stays at 13): the block is made by
the frontend from the reading and the keys it already has. A frontend of an
older version against a newer host has no block, and a newer frontend
against an older host has it, as it does while no host answers.

## Not done

* **Half-width katakana** (F8, 無変換's third step) is not in the block:
  the issue asked for the six forms above. F8 still writes it.
* **The block on a page of its own**: it follows the candidates on the same
  pages, so a short list shows candidates and part of the block together.
* **The suggestions list** has no block: it is not a list of ways to write
  one phrase.

## Tests

* `tsubame-frontend/tests/forms.rs`: the block's place, labels and texts
  for the whole composition and for a phrase, ↑ and ↓ round the list, the
  keys agreeing with the block, laughter, live conversion, kana input and
  reconversion, a form among the candidates, learning, and the block with
  no host.
* `tsubame-frontend/src/kana.rs`: `the_block_of_forms`, every form's text
  and the labels.
* `tsubame-frontend/tests/paging.rs`: lists of several requests with the
  block at the end; ↑ from the first.
* `tsubame-core` and `tsubame-host`: what a choice from the block teaches
  (see Learning).
* `tsubame-tsf/src/layout.rs`: `a_label_has_room_at_the_end_of_its_row`.
* The Windows probe (`tsubame-tsf/src/bin/probe.rs`):
  `richedit/candidate-forms` types `neko`, Space and ↑, and checks the
  composition, the labels UI Automation reads and the rows drawn with a
  label, ↑ to `Neko` and back; `richedit/candidate-forms-commit` that
  Enter commits `neko`. Its pictures `…-richedit-forms-light.bmp`,
  `-forms-dark.bmp` and `-forms-hc.bmp` show the block in light, dark and
  high contrast.
* `tsubame-imk/tests/core.rs`: the labels in the core's reply; the Swift
  tests (`swift-tests/main.swift`): the reply decoded with and without
  labels, and what VoiceOver is told. The macOS typing test in CI
  (`packaging/macos/ci-typing.sh`) opens the block with ↑, photographs it
  (`candidate-forms`, `candidate-forms-capitalized`) and commits `Neko`.
