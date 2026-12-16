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
#include <stdint.h>

// Starts the core, which reaches the engine host through the launchd
// agent's Mach service `service`, whose program must have the code
// directory hash `host_code` (NULL: any build signed as the host, which
// only a release build accepts). `data_dir`: the folder of the user's
// data (NULL: not known). Does no I/O. Whether the host can be asked.
bool tsubame_settings_start(const char *service, const char *host_code, const char *data_dir);

// The window; with `ask`, after asking the host again.
char *tsubame_settings_view(bool ask);

// The user switched the switch `id` on or off.
char *tsubame_settings_toggle(const char *id, bool on);

// The user chose value `index` of the choice `id`.
char *tsubame_settings_choose(const char *id, uint32_t index);

// Frees a window.
void tsubame_settings_free(char *text);

#endif
