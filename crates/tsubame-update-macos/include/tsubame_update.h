// The C interface of the Mac updater's Rust core
// (crates/tsubame-update-macos, src/ffi.rs), for its Swift program, which
// imports it as its bridging header. Written by hand; src/ffi.rs is the
// authority, and the bundle build fails if the two disagree on a
// function's name.

#ifndef TSUBAME_UPDATE_H
#define TSUBAME_UPDATE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// What the Swift program does for the core. Each returns 0 (done), 1
// (fetch only: not there, 404) or 2 (failed: why goes into `message`,
// NUL-terminated, within `message_size` bytes).
typedef struct {
    void *context;
    // GET `address` (which tsubame_update_allows allows; redirects only to
    // what it allows too, at most five), at most `limit` bytes, into the
    // file `into`, made new or emptied.
    int32_t (*fetch)(void *context, const char *address, uint64_t limit, const char *into,
                     char *message, size_t message_size);
    // Opens the installer package `package` in macOS's Installer, without
    // bringing it to the front.
    int32_t (*open)(void *context, const char *package, char *message, size_t message_size);
} tsubame_update_callbacks;

// Runs the program for its command line (argv[0] is the program), on this
// thread, calling `callbacks`. `home` is the program's home folder, its
// container's in App Sandbox (NSHomeDirectory()). Returns the exit code.
// `*status` gets the lines the settings app shows of the run (free with
// tsubame_update_free), or NULL when they are not to change.
int32_t tsubame_update_run(int32_t argc, const char *const *argv, const char *home,
                           const tsubame_update_callbacks *callbacks, char **status);

// Whether the run in progress may fetch `address`, or follow a redirect
// to it.
bool tsubame_update_allows(const char *address);

// The version of tsubame this updater belongs to (for the User-Agent).
const char *tsubame_update_version(void);

// Frees a string tsubame_update_run returned.
void tsubame_update_free(char *text);

#endif
