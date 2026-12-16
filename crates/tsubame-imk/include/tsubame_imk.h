// The C interface of the input method's Rust core (crates/tsubame-imk,
// src/ffi.rs), for the Swift layer, which imports it as its bridging
// header. Written by hand; src/ffi.rs is the authority, and the bundle
// build fails if the two disagree on a function's name.
//
// Every function is called on the main thread. Each returns a reply as a
// JSON string (src/reply.rs) to be freed with tsubame_free, or NULL if the
// core is not started or has stopped: then let keys through and show
// nothing.

#ifndef TSUBAME_IMK_H
#define TSUBAME_IMK_H

#include <stdbool.h>
#include <stdint.h>

// Starts the core, which reaches the engine host through the launchd
// agent's Mach service `service`, whose program must have the code
// directory hash `host_code` (NULL: any build signed as the host, which
// only a release build accepts). Does no I/O. Whether it is started.
bool tsubame_start(const char *service, const char *host_code);

// activateServer: a client is typed into, in input mode `mode` (NULL if
// unknown); `secure`: secure input is on, nothing is composed or sent to
// the host; `sandboxed`: the client runs in App Sandbox, or that could not
// be told, nothing is kept and nothing suggested.
char *tsubame_activate(const char *mode, bool secure, bool sandboxed);

// Whether process `pid` runs in a sandbox, as the kernel says: 1 if it
// does, 0 if not, -1 if that cannot be told.
int32_t tsubame_sandboxed(int32_t pid);

// deactivateServer and commitComposition: commit what is shown.
char *tsubame_finish(void);

// The client ended the composition itself: what is marked stays.
char *tsubame_terminated(void);

// A key press: keyCode, modifierFlags.rawValue, the characters with
// Shift and Caps Lock applied, whether the keyboard is a JIS one, whether
// secure input is on (IsSecureEventInputEnabled, asked for every key);
// `sandboxed` as for tsubame_activate.
char *tsubame_key(uint16_t code, uint64_t modifiers, const char *chars, bool jis, bool secure,
                  bool sandboxed);

// Once the client has had the key (queued after it on the main thread).
char *tsubame_after_key(void);

// The poll a reply asked for.
char *tsubame_poll(void);

// A click on entry `index` of the candidates or suggestions shown.
char *tsubame_choose(uint32_t index);

// The user chose input mode `mode` in the menu bar.
char *tsubame_select_mode(const char *mode);

// For a reconversion a reply asked for: the text around the selection,
// the selection being start..end in UTF-16 units of `text`.
char *tsubame_reconvert(const char *text, uint32_t start, uint32_t end);

// Frees a reply.
void tsubame_free(char *reply);

#endif
