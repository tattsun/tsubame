# Romaji input: the table, and runs of one key

Romaji keys become kana by a table of rules
([`romaji_default.tsv`](../crates/tsubame-core/src/romaji_default.tsv), or
the user's own, [user-data.md](user-data.md#the-romaji-table)), applied by
the composer ([`tsubame_core::romaji`](../crates/tsubame-core/src/romaji.rs))
one key at a time. Keys that are no kana yet are *pending* and shown as
typed (`きょk`); a rule may put keys back to be typed again, which is how a
doubled consonant makes a small tsu: `kk → っ` puts `k` back, so `kitte` is
`きって`. Each rule is `input → output (+ keys put back)`. The rest of this
page is about a rule of the composer's own, beyond the table: how a run of
one key ends. (Its other rule, a sound mark of kana input joining the kana
before it, is in the module's documentation.)

The rule below was chosen, and this page written, by an AI model (TSU-112).
Its cases are checked by the tests named at the end, not yet by people
typing with it.

## Runs of one key: laughter

A doubling rule makes a small tsu for every key of a run but the last. On
its own, the table would make `www` (laughter, 笑) `っっw`, and `ww` at the
end of a reading `っw`. Japanese has neither: a small tsu doubles the
consonant of the kana that follows it, so it needs one after it. The
composer therefore decides a run of a key the table doubles by the key
after the run:

* **A kana follows** (a key that makes a kana with the run's last key: a
  vowel, or `y`, `h`, `s` where the table continues the consonant): the run
  is what the table makes of it, as it always was. `wwa` is `っわ`, `kitte`
  `きって`, `matcha` `まっちゃ`, and `sugggoi` `すっっごい` (written that
  way for emphasis).
* **Nothing does** (the reading ends, or punctuation, a symbol, a digit, a
  space or a consonant that cannot follow): the run is letters, as typed.
  `www` is `www`, `ww。` is `ww。`.

Until the key after it decides, the run is pending and shown as typed.

`w` is the letter of laughter, the one consonant that Japanese text writes
on its own, and it goes a little further:

* A run of `w` is held from its second key, so `ww` shows `ww`, never
  `っw`.
* Three or more `w` are letters even before a kana; only the last begins
  the kana: `wwwa` is `wwわ`, `kusawwwwakaru` `草wwwわかる`. Two are still
  a doubled consonant (`wwa` → `っわ`): that is how `わっわ` and `うっわ`
  are typed.

For every other key a pair is doubled at once, as before: `kitt` shows
`きっt`, and Backspace then leaves `きっ` (a way to type a small tsu on
its own). A third key of the run takes that small tsu back and the run is
held: `kkk` shows `kkk` and gives `kkk`, and so do `zzz` and `xxx`. A pair
at the end of a reading stays as the table makes it (`hmm` gives `hっm`).

| Typed | Shown while typing | Gives |
|---|---|---|
| `ww` | `w`, `ww` | `ww` |
| `www`, `wwwwww` | `w`, `ww`, `www`, … | `www`, `wwwwww` |
| `kusawww` | …, `くさw`, `くさww`, `くさwww` | `草www` (converted) |
| `ww.` | `w`, `ww`, `ww。` | `ww。` |
| `wwkusa` | …, `wwk`, `wwく`, … | `wwくさ` |
| `wwa` | `w`, `ww`, `っわ` | `っわ` |
| `wawwa` | `w`, `わ`, `わw`, `わww`, `わっわ` | `わっわ` |
| `wwwa` | `w`, `ww`, `www`, `wwわ` | `wwわ` |
| `kitte` | `k`, `き`, `きt`, `きっt`, `きって` | `きって` |
| `att`, Backspace | `あ`, `あt`, `あっt`, `あっ` | `あっ` |
| `kkk`, `zzz` | `k`, `っk`, `kkk` | `kkk`, `zzz` |
| `sugggoi` | …, `すっg`, `すggg`, `すっっご`, … | `すっっごい` |
| `ittta` | …, `いっt`, `いttt`, `いっった` | `いっった`, as before |
| `hmm` | `h`, `hm`, `hっm` | `hっm`, as before |

### Width, and the other forms

The letters are as typed, half-width, the width every letter has in a
composition: a Latin word (`Windows`) and a key no rule takes are kept so
too. (Digits are shown full-width only outside a stretch with a letter in
it; symbols are full-width.) There is no setting for the width of letters;
if one is added, laughter should follow it.

F9 writes the keys typed full-width (`ｗｗｗ`, then `ＷＷＷ`, `Ｗｗｗ`), F10
half-width (`www`, `WWW`, `Www`), as for any keys. F6 to F8 write the
reading as kana, and letters have no kana: they stay `www`. A small tsu on
its own is typed `xtu` or `ltu` (or a pair and Backspace), so `っっw` is
`xtuxtuw`.

### Conversion, live conversion, learning

Letters in a reading pass through the conversion as they are, and the
words around them convert as without them: `kusawww` Space offers `草www`.

In live conversion a run that is still pending is shown after the
converted text, as typed (`草www`), and Enter commits it so, whichever
Enter the user chose: the policy converts the kana, and the pending keys
are committed as they are shown. The neural lane is given the kana before
them, as for any pending keys
([In the engine host](live-conversion.md#in-the-engine-host)); once the run
has ended it is part of the reading, and the model reads the letters with
the rest. A commit with laughter in it teaches what the same commit without
it teaches; the letters themselves are no word to learn.

### A user's own table

The rule applies to every key a table doubles: a rule for the key typed
twice whose output is a small tsu (`っ`, or `ッ` in a katakana table) and
which puts back that one key, as `kk → っ` + `k`. A key the table does not
double that way is left to the table, whatever its rules for the pair
(`ww → ｗ`, or no rule at all). What makes `w` different (held from the
second key, three or more letters before a kana) applies to the key `w`
in any table that doubles it.

The table's own rules come first: a run that is a rule's input, or the
start of one, is that rule's. A table with `www → w` putting `ww` back, say,
gives `www` for laughter by itself, and `wwwwa` is then `wwっわ`. Whether a
kana follows a run is read from the table too: the key after the run makes
one with the run's last key if the two are a rule or the start of one.

A run is held for at most 15 keys (one fewer than a rule's input may
have, so the pending keys stay as short as any table can make them); the
keys before those are letters before the run is decided.

## Where it is tested

* `crates/tsubame-core/src/romaji.rs`: every case above, Backspace inside
  a run, long runs, and users' tables (`laughter_is_letters`,
  `a_doubled_w_before_a_kana_is_still_a_small_tsu`,
  `other_runs_are_letters_unless_a_kana_follows`,
  `backspace_inside_a_run`, `a_long_run_stays_within_the_bound`,
  `runs_with_a_users_table`,
  `every_doubled_consonant_before_a_kana_is_as_before`).
* `crates/tsubame-core/src/convert/tests.rs`
  (`typed_laughter_converts_as_letters`) and `tests_user.rs`
  (`laughter_teaches_what_the_words_before_it_teach`).
* `crates/tsubame-core/src/live/tests.rs`
  (`laughter_is_shown_as_letters_while_it_is_typed`): the display policy,
  key by key as the host gives it.
* `crates/tsubame-frontend/tests/keys.rs`
  (`laughter_is_letters_and_f9_f10_write_it_out`) and `tests/live.rs`
  (`laughter_is_shown_and_committed_as_letters`): through the state
  machine and a real host, typing, F6 to F10, Space and every Enter.
