// The C interface of the settings app's Rust core
// (crates/tsubame-settings-macos, src/ffi.rs), for the Swift layer, which
// imports it as its bridging header. Written by hand; src/ffi.rs is the
// authority, and the bundle build fails if the two disagree on a
// function's name.
//
// Call these from one serial queue, never the main thread: a request to
// the engine host may wait for it. Each returns the whole window as a
// JSON string (src/app.rs) to be freed with tsubame_settings_free, or NULL
// if the core has stopped.

#ifndef TSUBAME_SETTINGS_H
#define TSUBAME_SETTINGS_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// Starts the core, which reaches the engine host through the launchd
// agent's Mach service `service`, whose program must have the code
// directory hash `host_code` (NULL: any build signed as the host, which
// only a release build accepts). `home`: the user's home folder, in which
// the window names the folder of the user's data as this build's host
// keeps it (NULL: not known). Does no I/O. Whether the host can be asked.
bool tsubame_settings_start(const char *service, const char *host_code, const char *home);

// The window; with `ask`, after asking the host again.
char *tsubame_settings_view(bool ask);

// The user switched the switch `id` on or off.
char *tsubame_settings_toggle(const char *id, bool on);

// The user chose value `index` of the choice `id`.
char *tsubame_settings_choose(const char *id, uint32_t index);

// The updater's switch (item `updates`) and what it last found, as read
// from its preferences: `on`, whether a configuration profile decides
// (`forced`), and the lines of LastCheck (NULL: none). The window, without
// asking the host. The switch itself is written by the Swift layer.
char *tsubame_settings_updates(bool on, bool forced, const char *last);

// The windows the pages open (src/lists.rs), each as JSON to free with
// tsubame_settings_free, or NULL if the core has stopped. A row is named by
// its place in the window's `rows`.

// The dictionary tool, searched for `query` (NULL: as it was); with
// `reload`, read from the host first.
char *tsubame_settings_dictionary(const char *query, bool reload);

// Adds a word; changes the word in row `row`; deletes the words in the
// `count` rows at `rows`. Each returns the dictionary tool after it.
char *tsubame_settings_add_word(const char *word, const char *reading, const char *pos,
                                const char *comment);
char *tsubame_settings_edit_word(uint32_t row, const char *word, const char *reading,
                                 const char *pos, const char *comment);
char *tsubame_settings_delete_words(const uint32_t *rows, size_t count);

// List `list` of what was learned (0: what conversions taught, 1: the words
// learned, 2: the input history, 3: what was taken off the suggestions),
// searched for `search` (NULL: as it was); with `reload`, read from the host
// first. NULL for another number.
char *tsubame_settings_learned(uint32_t list, const char *search, bool reload);

// Forgets the `count` rows at `rows` of list `list`, the one open (list 3:
// puts them back among the suggestions).
char *tsubame_settings_forget(uint32_t list, const uint32_t *rows, size_t count);

// The list's window closed: the core keeps nothing of it.
void tsubame_settings_close_learned(void);

// The import window as it is (opened if it was not).
char *tsubame_settings_import(void);

// Reads the dictionary file at `path`, which the user chose (hold the open
// panel's grant during the call), called `name` in the window.
char *tsubame_settings_import_open(const char *path, const char *name);

// Starts adding the file's entries; then call tsubame_settings_import_step
// until `running` is false.
char *tsubame_settings_import_start(void);
char *tsubame_settings_import_step(void);

// Stops a running import; what was added stays.
char *tsubame_settings_import_stop(void);

// The import window closed: a running import stops, and the core forgets
// the file's entries.
void tsubame_settings_close_import(void);

// The question before deleting `n` words (`what` 0) or forgetting `n` rows
// of a list (1), as plain text to free with tsubame_settings_free. Asks
// nothing of the host: it may be called from the main thread.
char *tsubame_settings_question(uint32_t what, uint32_t n);

// Frees a string one of these functions returned.
void tsubame_settings_free(char *text);

#endif
