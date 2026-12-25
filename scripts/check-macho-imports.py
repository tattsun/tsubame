#!/usr/bin/env python3
"""Fails if a macOS program of tsubame links a library it has no reason to,
or names a way to reach the network.

    check-macho-imports.py [--self-test] [--cross-check] [--minos X.Y]
                           <file or directory>...

The macOS counterpart of check-pe-imports.py. Reads the load commands of
every file given, or found under a directory given, that starts as a Mach-O
program does, and checks:

- the libraries and frameworks it links (LC_LOAD_DYLIB and the weak,
  re-exported, lazy and upward variants) against ALLOWED and ALLOWED_FOR:
  exact install names, so that a new one is a decision;
- the symbols it imports (the undefined symbols of the symbol table and the
  imports of the chained fixups) against NETWORK_SYMBOLS, and against
  PROCESS_SYMBOLS and LAUNCHERS, the ways to start another program;
- the imports also against LOOKED_UP, names of Apple's that a program looks
  up when it needs them, so that it still starts on a macOS without them;
- its bytes against NETWORK_NAMES: frameworks and libraries that talk to
  other machines, and the classes and functions of Apple's frameworks that
  do. One program is let through for one way: the updater
  (Contents/MacOS/tsubame-update), for URLSession and the call that opens
  Installer, and nothing else (NETWORK_ALLOWED_FOR, which says why). A
  program can open a framework by name at run time (dlopen, NSBundle,
  NSClassFromString) without linking anything, and the load commands alone
  would not show it. This check, like the one against LAUNCHERS, reads
  names in a file: it is a tripwire, not a proof. What enforces the rule
  is the sandbox (App Sandbox without network entitlements for the input
  method, the pure-computation sandbox for the inference process, the
  sandbox that refuses IP networking for the engine host;
  docs/macos-frontend.md). The host uses Unix sockets, so socket() and
  connect() cannot be told apart from TCP here.
- with --minos, that no program needs a newer macOS than X.Y
  (LC_BUILD_VERSION), the version the bundle's Info.plist names.

`--cross-check` (macOS only) also runs Apple's otool -L and nm -u on each
file and fails if they list other libraries or symbols than this script
read, so that a mistake in the parsing below cannot pass unnoticed.

`--self-test` first checks the parsing and the scan against small examples.

The files are read as bytes; nothing in them is run, so this works on any
system. Standard library only.
"""

import os
import re
import struct
import subprocess
import sys

# Libraries every program may link: the C library (libSystem, which on
# macOS also holds pthreads, dispatch, xpc and the Mach calls), and iconv,
# which Rust's standard library links on macOS (through the libc crate).
# Exact install names.
ALLOWED = {
    "/usr/lib/libSystem.B.dylib",
    "/usr/lib/libiconv.2.dylib",
}

# The programs of the bundle, by their place in it: a file of the same name
# anywhere else (the command-line tool is also called tsubame) is none of
# them and gets no allowance.
INPUT_METHOD = "the input method"
HOST = "the engine host"
INFERENCE = "the inference program"
SETTINGS = "the settings app"
UPDATER = "the updater"
ROLES = {
    "Contents/MacOS/tsubame": INPUT_METHOD,
    "Contents/MacOS/tsubame-host": HOST,
    # TSUBAME_UPDATE_ID's program (packaging/macos/ids.sh), the one program
    # of tsubame on macOS that goes on the network (docs/updater.md, macOS).
    "Contents/MacOS/tsubame-update": UPDATER,
    # The XPC service that launchd starts for the host (TSUBAME_INFER_SERVICE).
    "Contents/XPCServices/io.github.tattsun.tsubame.infer.xpc/Contents/MacOS/tsubame-infer": INFERENCE,
    # TSUBAME_SETTINGS_APP in packaging/macos/ids.sh.
    "Contents/Helpers/tsubame Settings.app/Contents/MacOS/tsubame-settings": SETTINGS,
}


def role(path):
    """Which program of the bundle `path` is, or None."""
    path = os.path.normpath(path).replace(os.sep, "/")
    for place, name in ROLES.items():
        if path == place or path.endswith("/" + place):
            return name
    return None


# Libraries only the programs named with them may link. The input method:
# AppKit through Cocoa, InputMethodKit, and Carbon for the Text Input
# Sources and keyboard layout calls. The inference program: llama.cpp's
# C++ library, Accelerate for its CPU backend's arithmetic, and Foundation,
# which ggml links on Apple's systems
# (crates/tsubame-infer/native/CMakeLists.txt). The settings app: SwiftUI,
# which draws its window (docs/macos-frontend.md, "The settings app", says
# why), and what the input method's AppKit layer links too. The engine
# host: Foundation and the Objective-C runtime, for the one call that finds
# its app group's container, where a release keeps the user's data
# (-[NSFileManager containerURLForSecurityApplicationGroupIdentifier:],
# which has the system make the container too, and has no C counterpart
# that Apple publishes; tsubame-ipc's store/macos.rs, docs/user-data.md).
# The updater: Foundation for URLSession, and CFNetwork, the framework
# under it that URLSession's classes and constants are in (the linker
# records it for them); AppKit for NSWorkspace (to open the checked
# package in Installer), CoreFoundation for its preferences, and the
# Security framework, whose RSA verifies the manifest's signature
# (tsubame-update's mac/mod.rs). CFNetwork and Security are the updater's
# alone.
_INPUT_METHOD = {INPUT_METHOD}
_INFERENCE = {INFERENCE}
_SETTINGS = {SETTINGS}
_HOST = {HOST}
_UPDATER = {UPDATER}
_APPS = _INPUT_METHOD | _SETTINGS
ALLOWED_FOR = {
    "/System/Library/Frameworks/Accelerate.framework/Versions/A/Accelerate": _INFERENCE,
    "/usr/lib/libc++.1.dylib": _INFERENCE,
    "/System/Library/Frameworks/AppKit.framework/Versions/C/AppKit": _APPS | _UPDATER,
    "/System/Library/Frameworks/CFNetwork.framework/Versions/A/CFNetwork": _UPDATER,
    "/System/Library/Frameworks/Carbon.framework/Versions/A/Carbon": _INPUT_METHOD,
    "/System/Library/Frameworks/Cocoa.framework/Versions/A/Cocoa": _INPUT_METHOD,
    "/System/Library/Frameworks/CoreFoundation.framework/Versions/A/CoreFoundation": _APPS | _UPDATER,
    "/System/Library/Frameworks/CoreGraphics.framework/Versions/A/CoreGraphics": _APPS,
    "/System/Library/Frameworks/Foundation.framework/Versions/C/Foundation": _APPS | _INFERENCE | _HOST | _UPDATER,
    "/System/Library/Frameworks/InputMethodKit.framework/Versions/A/InputMethodKit": _INPUT_METHOD,
    "/System/Library/Frameworks/Security.framework/Versions/A/Security": _UPDATER,
    "/System/Library/Frameworks/SwiftUI.framework/Versions/A/SwiftUI": _SETTINGS,
    "/usr/lib/libobjc.A.dylib": _APPS | _HOST | _UPDATER,
}

# The Swift runtime and the overlays the compiler links for each module the
# Swift code imports, directly or through another (Darwin's parts, OSLog,
# simd, ...). Which ones depends on the Xcode version, so these are matched
# by pattern, for the programs in Swift only; libswiftNetwork is still
# refused by NETWORK_NAMES.
SWIFT_RUNTIME = re.compile(r"^/usr/lib/swift/libswift[A-Za-z_]+\.dylib$")
SWIFT_PROGRAMS = _APPS | _UPDATER

# Imports that start a program or load code at run time, which the input
# method has no reason for: with them it could reach what its sandbox does
# not refuse through another program, or a library found at run time. The
# host starts the inference program (posix_spawn, and the fork and exec
# that Rust's standard library falls back to), and llama.cpp in the
# inference program can start a debugger to print a stack trace (its
# sandbox refuses both), so these are for the input method and the
# settings app, which has no more reason for them.
PROCESS_SYMBOLS = {
    "_fork",
    "_vfork",
    "_execve",
    "_execv",
    "_execvp",
    "_execvP",
    "_execl",
    "_execlp",
    "_execle",
    "_posix_spawn",
    "_posix_spawnp",
    "_system",
    "_popen",
    "_dlopen",
}
PROCESS_SYMBOLS_FOR = _APPS

# Names no program of tsubame but the updater (NETWORK_ALLOWED_FOR) has a
# reason to contain, compared without case: frameworks and libraries that
# reach other machines (or show web pages, which do, or run scripts, which
# can), and the programs that download or run scripts.
NETWORK_NAMES = (
    "cfnetwork",
    "network.framework",
    "networkextension",
    "libswiftnetwork",
    "webkit",
    "javascriptcore",
    "libcurl",
    "libresolv",
    "systemconfiguration",
    "cloudkit",
    "multipeerconnectivity",
    "gamekit",
    "osakit",
    "/usr/bin/curl",
    "/usr/bin/nscurl",
    "/usr/bin/osascript",
    "/usr/bin/nc",
    "/usr/bin/ssh",
    "/usr/bin/open",
    "nsurlsessiond",
)

# Classes and functions of Apple's frameworks and the C library that reach
# another machine, or resolve its name; matched as whole words and with
# case, in the bytes (an Objective-C class named for NSClassFromString,
# a function for dlsym, a Swift type inside a mangled name) and against the
# imported symbols. URLSession and friends also match NSURLSession and
# the Swift names. Swift's mangling puts a length before a name and a
# capital letter after it (URLSessionC: a class), so a digit is allowed in
# front and a capital after; a small letter after makes another word
# (NSHostingView is not NSHost).
NETWORK_SYMBOLS = re.compile(
    rb"(?<![A-Za-z_])_?("
    rb"(?:NS)?URL(?:Session|Connection|Download)[A-Za-z]*"
    rb"|NSNetService[A-Za-z]*|NetService(?:Browser)?"
    rb"|NSStream|NSHost"
    rb"|NW(?:Connection|Listener|Browser|Endpoint|Parameters|PathMonitor|Path)"
    rb"|nw_[a-z_]+"
    rb"|CFSocket[A-Za-z]*|CFStreamCreatePairWithSocket[A-Za-z]*|CFHost[A-Za-z]*"
    rb"|CFHTTP[A-Za-z]*|CFNetwork[A-Za-z]*|CFReadStreamCreateForHTTPRequest"
    rb"|SCNetwork[A-Za-z]*|DNSService[A-Za-z]*"
    rb"|getaddrinfo|getnameinfo|gethostbyname2?|gethostbyaddr|res_9_[a-z_]+|res_n?query"
    rb"|NSXMLParser|NSXMLDocument|NSSharingService[A-Za-z]*"
    rb"|NSAppleScript|NSUserAppleScriptTask|NSUserUnixTask|NSTask"
    rb")(?![a-z0-9_])"
)

# Foundation's loaders of a URL, which fetch an https: URL as readily as a
# file without naming URLSession: the Objective-C selectors
# (dataWithContentsOfURL:, stringWithContentsOfURL:encoding:error:,
# initWithContentsOfURL:, ...), Swift's initializers whose `contentsOf:`
# takes a URL (Data(contentsOf:), String(contentsOf:encoding:): the label,
# then the URL type, in the mangled name; `contentsOfFile:` is another
# label), and the selector that opens a URL in another program.
URL_LOADERS = re.compile(rb"ContentsOfURL|10contentsOf[A-Za-z0-9_]{0,80}?3URLV|openURLs?:")

# Ways to have another program started or opened, besides the C library's
# (PROCESS_SYMBOLS): NSWorkspace, the Launch Services functions under it
# (LSOpen...), and NSWorkspace's selectors that open, launch or look up an
# application, show files in the Finder or results in Spotlight, or change
# which application opens what (from Apple's list of its methods, the
# deprecated ones included); what a launch could pass on to the program
# (arguments, environment, an Apple event: NSWorkspaceOpenConfiguration's
# setters, also NSTask's); and Apple events, which ask another program to
# do anything it does. Matched in the bytes and against the imported
# symbols, for every program of tsubame, except LAUNCHERS_ALLOWED_FOR.
LAUNCHERS = re.compile(
    rb"(?<![A-Za-z_])_?("
    rb"NSWorkspace|LSOpen[A-Za-z]*|LSApplicationWorkspace"
    rb"|(?:open|launch)(?:File|TempFile|Application|App)[A-Za-z]*:(?:[A-Za-z]+:)*"
    rb"|URLsForApplications[A-Za-z]*:|URLForApplication[A-Za-z]*:"
    rb"|fullPathForApplication:|absolutePathForAppBundleWithIdentifier:"
    rb"|setDefaultApplicationAtURL:(?:[A-Za-z]+:)*"
    rb"|selectFile:inFileViewerRootedAtPath:|activateFileViewerSelectingURLs:"
    rb"|showSearchResultsForQueryString:"
    rb"|setArguments:|setEnvironment:|setAppleEvent:"
    rb"|AESend(?:Message)?|sendEventWithOptions:timeout:error:"
    rb")(?![a-z0-9_])"
)

# The updater's allowance, and the only one for the network: URLSession,
# the one way it fetches (crates/tsubame-update-macos/swift/Fetch.swift),
# by the names NETWORK_SYMBOLS finds for what it uses: the session, its
# configuration, a data task and the task it is, and the delegates it
# conforms to (NSURLSession... in Objective-C; in a Swift mangled name,
# the kind of the type after its name, and the few operators that follow
# it for an optional, a property and its offset: NSURLSessionCSgvpWvd);
# not download, upload, stream or WebSocket tasks or their delegates
# (PROTOCOL_ONLY, TASK_MAKERS). The name of the framework they are in,
# CFNetwork (the framework's own path, which also holds
# "Network.framework", is not counted as a mention of Network.framework,
# which stays refused), and of the daemon that serves URL sessions,
# nsurlsessiond, which Foundation's code compiled into the program names.
# And the one selector with which NSWorkspace opens the checked package in
# Installer (Installer.swift), whole (OPEN_IN_APPLICATION): URL_LOADERS
# finds openURLs: in it, and finds any other use of openURLs:. Not
# CFNetwork's own functions (CFHTTP..., CFNetworkCopy...). Nothing else in
# NETWORK_NAMES, NETWORK_SYMBOLS or URL_LOADERS: no other framework that
# reaches the network, no NSURLConnection, sockets, name lookups, scripts,
# NSTask, or loaders of a URL. Why the updater may (and nothing else of
# tsubame may): checking for a new version needs the network, and it is
# kept to one small program outside the input method and the engine host,
# which see what is typed; that program fetches from GitHub's two hosts
# over https only, with every redirect checked by its Rust core
# (docs/updater.md, "macOS").
NETWORK_ALLOWED_FOR = {
    UPDATER: re.compile(
        r"^_?(?:NS)?URLSession(?:Configuration|DataTask|Task|DataDelegate|TaskDelegate|Delegate)?"
        r"(?:[CPVO](?:Sg|Sq|vp|Wvd|Mn|Mp|Ma|Mf|N|XD)*)?$"
        r"|^CFNetwork$|^cfnetwork$|^nsurlsessiond$"
    ),
}
# What the delegate protocols the updater conforms to bring into it without
# its using them: Swift puts a copy of each Objective-C protocol's
# description into the program, with every method's types, so a method it
# does not implement still names its types (a data task that became a
# download or a stream task, a task's metrics), and NSURLSessionDelegate's
# method for background sessions its selector. Taken out only in those
# forms: a class name as a method's type (@"Name"), the selector whole.
# The name alone (for NSClassFromString, say) is still refused, and so is
# importing those classes.
PROTOCOL_ONLY = re.compile(
    rb'@"NSURLSession(?:DownloadTask|StreamTask|TaskMetrics)"'
    rb"|(?<=\0)URLSessionDidFinishEventsForBackgroundURLSession:(?=\0)"
)
# Making a download, upload, stream or WebSocket task, which the updater
# never does (it makes data tasks): Foundation's selectors, and the Swift
# overlay's download(for:) and upload(for:) in a mangled name.
TASK_MAKERS = re.compile(
    rb"(?:download|upload|stream|webSocket)TaskWith[A-Za-z]*:"
    rb"|[0-9](?:download|upload)[0-9]+(?:for|from)(?![a-z])"
)
# The install name of CFNetwork, which the updater links.
CFNETWORK = b"/system/library/frameworks/cfnetwork.framework/"
# NSWorkspace's selector with which the updater opens a package in
# Installer, the only use of openURLs: it may have: whole, a C string of
# its own (as selectors are kept), never part of a longer name; also as
# the name of the linker's stub that sends it (_objc_msgSend$ and the
# selector, in the symbol table).
OPEN_IN_APPLICATION = re.compile(
    rb"(?<=\0)(?:_objc_msgSend\$)?openURLs:withApplicationAtURL:configuration:completionHandler:(?=\0)"
)

# The exceptions. The input method opens the settings app inside its own
# bundle, for 設定を開く… in the input menu (SettingsApp.swift), with
# NSWorkspace.shared.openApplication(at:configuration:completionHandler:)
# and the configuration as made, and so may name NSWorkspace (which also
# matches NSWorkspaceOpenConfiguration: a capital letter may follow) and
# that one selector. Launch Services starts the app as the user's own,
# in App Sandbox with its own entitlements, not as a child in the input
# method's sandbox. Everything else in LAUNCHERS stays refused to it,
# openURL: (URL_LOADERS) and the C library's ways (PROCESS_SYMBOLS) too,
# and NSTask and scripts (NETWORK_SYMBOLS); where the app is comes from
# the bundle's own Info.plist, never from what the input method is told.
LAUNCHERS_ALLOWED_FOR = {
    INPUT_METHOD: {"NSWorkspace", "openApplicationAtURL:configuration:completionHandler:"},
    # NSWorkspace, for the one call that opens the checked package in
    # Installer (open(_:withApplicationAt:configuration:completionHandler:),
    # whose selector is URL_LOADERS', allowed above), with Installer's
    # place written in the program, not taken from what it fetched.
    UPDATER: {"NSWorkspace"},
}

# Gatekeeper's part of the Security framework, which Apple's published source
# partly calls internal. A program that imports a name does not start on a
# macOS without it; the updater, the only program to ask Gatekeeper, looks
# them up with dlsym instead, and takes a missing one for a check that could
# not be made (crates/tsubame-update/src/mac/mod.rs). For every program.
LOOKED_UP = re.compile(r"^_k?SecAssessment")

LC_SYMTAB = 0x2
LC_LOAD_DYLIB = 0xC
LC_LAZY_LOAD_DYLIB = 0x20
LC_BUILD_VERSION = 0x32
LC_LOAD_WEAK_DYLIB = 0x80000018
LC_REEXPORT_DYLIB = 0x8000001F
LC_LOAD_UPWARD_DYLIB = 0x80000023
LC_DYLD_CHAINED_FIXUPS = 0x80000034
DYLIB_COMMANDS = {
    LC_LOAD_DYLIB,
    LC_LAZY_LOAD_DYLIB,
    LC_LOAD_WEAK_DYLIB,
    LC_REEXPORT_DYLIB,
    LC_LOAD_UPWARD_DYLIB,
}

CPUS = {0x0100000C: "arm64", 0x01000007: "x86_64"}
PLATFORMS = {1: "macOS"}

MH_MAGIC_64 = b"\xcf\xfa\xed\xfe"
FAT_MAGIC = b"\xca\xfe\xba\xbe"
FAT_MAGIC_64 = b"\xca\xfe\xba\xbf"


class NotMachO(Exception):
    pass


class Image:
    """One architecture of a Mach-O file."""

    def __init__(self, cpu):
        self.cpu = cpu
        self.libraries = []
        self.symbols = set()
        # Weak definitions the program has itself (C++ templates and the
        # guards of function-level statics), bound by dyld's weak lookup:
        # in the chained fixups, but not undefined, so not in nm -u. Their
        # names are still checked against NETWORK_SYMBOLS.
        self.weak_definitions = set()
        self.minos = None
        self.platform = None


def version(value):
    """X.Y.Z of a version packed as xxxx.yy.zz."""
    return (value >> 16, (value >> 8) & 0xFF, value & 0xFF)


def show(triple):
    major, minor, patch = triple
    return f"{major}.{minor}" + (f".{patch}" if patch else "")


def images(data):
    """The Images of a thin or universal Mach-O file."""
    try:
        magic = data[:4]
        if magic in (FAT_MAGIC, FAT_MAGIC_64):
            wide = magic == FAT_MAGIC_64
            count = struct.unpack_from(">I", data, 4)[0]
            # A Java class file starts with the same four bytes; its next
            # four are its version, far more than any count of slices.
            if not 0 < count < 16:
                raise NotMachO("universal header with an unlikely number of slices")
            result = []
            for index in range(count):
                if wide:
                    _, _, offset, size, _, _ = struct.unpack_from(">iiQQII", data, 8 + 32 * index)
                else:
                    _, _, offset, size, _ = struct.unpack_from(">iiIII", data, 8 + 20 * index)
                result.append(thin(data[offset : offset + size]))
            return result
        return [thin(data)]
    except (struct.error, ValueError, IndexError, UnicodeDecodeError) as error:
        raise NotMachO(f"truncated or damaged: {error}") from None


def thin(data):
    if data[:4] != MH_MAGIC_64:
        raise NotMachO("not a 64-bit Mach-O image")
    cpu, _, _, ncmds, sizeofcmds = struct.unpack_from("<iiIII", data, 4)
    image = Image(CPUS.get(cpu, f"cpu {cpu:#x}"))
    offset = 32
    end = 32 + sizeofcmds
    for _ in range(ncmds):
        cmd, cmdsize = struct.unpack_from("<II", data, offset)
        if cmdsize < 8 or offset + cmdsize > end:
            raise NotMachO(f"load command {cmd:#x} has size {cmdsize}")
        if cmd in DYLIB_COMMANDS:
            name = struct.unpack_from("<I", data, offset + 8)[0]
            image.libraries.append(c_string(data, offset + name, offset + cmdsize))
        elif cmd == LC_SYMTAB:
            symoff, nsyms, stroff, strsize = struct.unpack_from("<IIII", data, offset + 8)
            for index in range(nsyms):
                strx, kind = struct.unpack_from("<IB", data, symoff + 16 * index)
                # Not a debugging entry (N_STAB), undefined (N_TYPE is
                # N_UNDF) and external (N_EXT): an import.
                if kind & 0xE0 == 0 and kind & 0x0E == 0 and kind & 0x01:
                    image.symbols.add(c_string(data, stroff + strx, stroff + strsize))
        elif cmd == LC_DYLD_CHAINED_FIXUPS:
            dataoff, _ = struct.unpack_from("<II", data, offset + 8)
            for name, weak_lookup in chained_imports(data, dataoff):
                (image.weak_definitions if weak_lookup else image.symbols).add(name)
        elif cmd == LC_BUILD_VERSION:
            platform, minos = struct.unpack_from("<II", data, offset + 8)
            image.platform = PLATFORMS.get(platform, f"platform {platform}")
            image.minos = version(minos)
        offset += cmdsize
    return image


# The library ordinal of an import that dyld looks up among the weak
# definitions of every image (BIND_SPECIAL_DYLIB_WEAK_LOOKUP, -3).
WEAK_LOOKUP = -3


def chained_imports(data, start):
    """The imports in a dyld_chained_fixups_header: each one's name, and
    whether it is a weak lookup rather than an import from a library."""
    _, _, imports, symbols, count, form, compressed = struct.unpack_from("<IIIIIII", data, start)
    if compressed:
        raise NotMachO("compressed symbol names in the chained fixups")
    found = []
    for index in range(count):
        if form in (1, 2):  # DYLD_CHAINED_IMPORT, DYLD_CHAINED_IMPORT_ADDEND
            entry = struct.unpack_from("<I", data, start + imports + (4 if form == 1 else 8) * index)[0]
            ordinal, name = entry & 0xFF, entry >> 9
            ordinal = ordinal - 0x100 if ordinal >= 0xF0 else ordinal
        elif form == 3:  # DYLD_CHAINED_IMPORT_ADDEND64
            entry = struct.unpack_from("<Q", data, start + imports + 16 * index)[0]
            ordinal, name = entry & 0xFFFF, entry >> 32
            ordinal = ordinal - 0x10000 if ordinal >= 0xFFF0 else ordinal
        else:
            raise NotMachO(f"unknown chained import format {form}")
        found.append((c_string(data, start + symbols + name, len(data)), ordinal == WEAK_LOOKUP))
    return found


def c_string(data, start, limit):
    end = data.index(b"\0", start, limit)
    return data[start:end].decode("utf-8")


def network_names(data, program=None):
    """The names of NETWORK_NAMES in `data`, without case, and the classes
    and functions of NETWORK_SYMBOLS, whole and with case, but those
    `program` may name (NETWORK_ALLOWED_FOR)."""
    lowered = data.lower()
    if program == UPDATER:
        lowered = lowered.replace(CFNETWORK, b"")
        data = updater_bytes(data)
    found = {name for name in NETWORK_NAMES if name.encode("ascii") in lowered}
    found |= {match.decode("ascii") for match in NETWORK_SYMBOLS.findall(data)}
    found |= {match.decode("ascii") for match in URL_LOADERS.findall(data)}
    allowed = NETWORK_ALLOWED_FOR.get(program)
    if allowed:
        found = {name for name in found if not allowed.match(name)}
    return sorted(found)


def updater_bytes(data):
    """The updater's bytes without what its allowance takes out whole: the
    one NSWorkspace selector, and the delegate protocols' descriptions."""
    return PROTOCOL_ONLY.sub(b"", OPEN_IN_APPLICATION.sub(b"", data))


def where(data, name):
    """Where `name` first is in `data`, and the bytes around it, for an
    error: which part of the program names it."""
    at = data.find(name.encode("ascii"))
    if at < 0:
        at = data.lower().find(name.lower().encode("ascii"))
    if at < 0:
        return ""
    around = data[max(0, at - 48) : at + len(name) + 48]
    shown = "".join(chr(b) if 32 <= b < 127 else ("|" if b == 0 else ".") for b in around)
    return f" (at {at:#x}: {shown})"


def task_makers(data, program):
    """The ways of making a task other than a data task, in the updater."""
    if program != UPDATER:
        return []
    return sorted({match.decode("ascii") for match in TASK_MAKERS.findall(data)})


def network_symbols(symbols, program=None):
    allowed = NETWORK_ALLOWED_FOR.get(program)
    found = []
    for symbol in symbols:
        names = [m.decode("ascii") for m in NETWORK_SYMBOLS.findall(symbol.encode("utf-8", "replace"))]
        if allowed:
            names = [name for name in names if not allowed.match(name)]
        if names:
            found.append(symbol)
    return sorted(found)


def launchers(data, program):
    """The names of LAUNCHERS in `data` that `program` may not have."""
    allowed = LAUNCHERS_ALLOWED_FOR.get(program, set())
    found = {match.decode("ascii") for match in LAUNCHERS.findall(data)}
    return sorted(found - allowed)


def launcher_symbols(symbols, program):
    """The imported symbols that name LAUNCHERS `program` may not have."""
    allowed = LAUNCHERS_ALLOWED_FOR.get(program, set())
    found = set()
    for symbol in symbols:
        names = {m.decode("ascii") for m in LAUNCHERS.findall(symbol.encode("utf-8", "replace"))}
        if names - allowed:
            found.add(symbol)
    return sorted(found)


def problems(path, data, minos=None):
    """(summary lines, error lines) for one file."""
    program = role(path)
    lines, errors = [], []
    for image in images(data):
        built = f"{image.platform} {show(image.minos)}+" if image.minos else "no build version"
        lines.append(
            f"{path} ({program or 'no program of the bundle'}; {image.cpu}, {built}): "
            f"{len(image.libraries)} libraries, {len(image.symbols)} imported symbols"
        )
        for library in image.libraries:
            lines.append(f"  links {library}")
            if library in ALLOWED or program in ALLOWED_FOR.get(library, ()):
                continue
            if program in SWIFT_PROGRAMS and SWIFT_RUNTIME.match(library):
                continue
            errors.append(
                f"  error: links {library}, which is not on the list (for this file) "
                "in scripts/check-macho-imports.py"
            )
        for symbol in network_symbols(image.symbols, program):
            errors.append(f"  error: imports {symbol}: networking (see NETWORK_SYMBOLS)")
        for symbol in launcher_symbols(image.symbols, program):
            errors.append(
                f"  error: imports {symbol}: has another program started or opened, "
                f"which {program or 'no program of tsubame'} may not (see LAUNCHERS)"
            )
        if program in PROCESS_SYMBOLS_FOR:
            for symbol in sorted(image.symbols & PROCESS_SYMBOLS):
                errors.append(
                    f"  error: imports {symbol}: starts a program or loads code at run time, "
                    f"which {program} may not (see PROCESS_SYMBOLS)"
                )
        for symbol in sorted(filter(LOOKED_UP.match, image.symbols)):
            errors.append(
                f"  error: imports {symbol}: without it the program would not start; "
                "it is to be looked up at run time (see LOOKED_UP)"
            )
        for symbol in network_symbols(image.weak_definitions, program):
            errors.append(f"  error: defines {symbol} weakly: networking (see NETWORK_SYMBOLS)")
        if minos and (image.minos is None or image.minos > minos):
            errors.append(
                f"  error: needs macOS {show(image.minos) if image.minos else '(unknown)'}, "
                f"newer than {show(minos)} (MACOSX_DEPLOYMENT_TARGET, swiftc -target)"
            )
    if program in NETWORK_ALLOWED_FOR:
        allowed = sorted(set(network_names(data)) - set(network_names(data, program)))
        lines.append(f"  allowed to {program} (NETWORK_ALLOWED_FOR): {', '.join(allowed) or 'nothing'}")
    for name in network_names(data, program):
        errors.append(
            f"  error: contains the name {name!r}: networking, which no program of "
            "tsubame but the updater's URLSession may use (see NETWORK_NAMES, "
            f"NETWORK_SYMBOLS and NETWORK_ALLOWED_FOR){where(updater_bytes(data) if program == UPDATER else data, name)}"
        )
    for name in task_makers(data, program):
        errors.append(
            f"  error: contains {name!r}: makes a download, upload, stream or WebSocket task; "
            f"the updater makes data tasks only (see TASK_MAKERS){where(data, name)}"
        )
    for name in launchers(data, program):
        errors.append(
            f"  error: contains the name {name!r}: has another program started or opened, "
            f"which {program or 'no program of tsubame'} may not (see LAUNCHERS)"
        )
    return lines, errors


def cross_check(path, data):
    """Differences between what this script read and what otool and nm list."""
    read = images(data)
    if len(read) != 1:
        return ["  error: --cross-check handles thin files only"]
    image = read[0]
    otool = subprocess.run(["otool", "-L", path], capture_output=True, text=True, check=True)
    theirs = [line.strip().rsplit(" (compatibility", 1)[0] for line in otool.stdout.splitlines()[1:]]
    nm = subprocess.run(["nm", "-u", "-j", path], capture_output=True, text=True, check=True)
    symbols = {line.strip() for line in nm.stdout.splitlines() if line.strip()}
    errors = []
    if theirs != image.libraries:
        errors.append(f"  error: otool -L lists {theirs}, this script read {image.libraries}")
    if symbols != image.symbols:
        only_nm = sorted(symbols - image.symbols)[:10]
        only_here = sorted(image.symbols - symbols)[:10]
        errors.append(
            f"  error: nm -u and this script differ: only nm {only_nm}, only here {only_here}"
        )
    return errors


def macho(libraries, symbols, chained, minos=(15, 0, 0), cpu=0x0100000C):
    """A small thin Mach-O image for the self-test: the load commands, a
    symbol table with `symbols` undefined and one defined symbol, and
    chained fixups importing `chained`."""
    commands = []
    for library in libraries:
        name = library.encode() + b"\0"
        size = (24 + len(name) + 7) // 8 * 8
        commands.append(struct.pack("<IIIIII", LC_LOAD_DYLIB, size, 24, 2, 0, 0) + name.ljust(size - 24, b"\0"))
    commands.append(struct.pack("<IIIIII", LC_BUILD_VERSION, 24, 1, (minos[0] << 16) | (minos[1] << 8), 0, 0))
    header = 32
    sizes = header + sum(len(c) for c in commands) + 24 + 16
    # The symbol table: strings first, then the entries.
    strings = b"\0"
    entries = b""
    for name, kind in [(s, 0x01) for s in symbols] + [("_main", 0x0F)]:
        entries += struct.pack("<IBBHQ", len(strings), kind, 0, 0, 0)
        strings += name.encode() + b"\0"
    symoff = sizes
    stroff = symoff + len(entries)
    fixups = stroff + len(strings)
    names = b"\0"
    imports = b""
    for item in chained:
        name, ordinal = item if isinstance(item, tuple) else (item, 1)
        imports += struct.pack("<I", (ordinal & 0xFF) | (len(names) << 9))
        names += name.encode() + b"\0"
    table = struct.pack("<IIIIIII", 0, 28, 28, 28 + len(imports), len(chained), 1, 0) + imports + names
    commands.append(struct.pack("<IIIIII", LC_SYMTAB, 24, symoff, len(symbols) + 1, stroff, len(strings)))
    commands.append(struct.pack("<IIII", LC_DYLD_CHAINED_FIXUPS, 16, fixups, len(table)))
    body = b"".join(commands)
    head = MH_MAGIC_64 + struct.pack("<iiIIIII", cpu, 0, 2, len(commands), len(body), 0, 0)
    return head + body + entries + strings + table


IME_PATH = "x/tsubame.app/Contents/MacOS/tsubame"
HOST_PATH = "x/tsubame.app/Contents/MacOS/tsubame-host"
INFER_PATH = "x/tsubame.app/Contents/XPCServices/io.github.tattsun.tsubame.infer.xpc/Contents/MacOS/tsubame-infer"
SETTINGS_PATH = "x/tsubame.app/Contents/Helpers/tsubame Settings.app/Contents/MacOS/tsubame-settings"
UPDATER_PATH = "x/tsubame.app/Contents/MacOS/tsubame-update"


def self_test():
    image = macho(["/usr/lib/libSystem.B.dylib"], ["_write", "_xpc_connection_create"], ["_write", "_dlsym"])
    [read] = images(image)
    assert read.cpu == "arm64", read.cpu
    assert read.libraries == ["/usr/lib/libSystem.B.dylib"], read.libraries
    assert read.symbols == {"_write", "_xpc_connection_create", "_dlsym"}, read.symbols
    assert read.minos == (15, 0, 0), read.minos
    lines, errors = problems(HOST_PATH, image, minos=(15, 0, 0))
    assert errors == [], errors
    # A weak definition of the program's own is not an import, but its
    # name is still judged.
    weak = macho([], [], ["_write", ("__ZGVZ4onceE5guard", WEAK_LOOKUP)])
    [read] = images(weak)
    assert read.symbols == {"_write"} and read.weak_definitions == {"__ZGVZ4onceE5guard"}, read.symbols
    _, errors = problems(INFER_PATH, macho([], [], [("_getaddrinfo", WEAK_LOOKUP)]))
    assert any("defines _getaddrinfo weakly" in e for e in errors), errors
    # A universal file with two slices.
    other = macho(["/usr/lib/libSystem.B.dylib"], [], [], cpu=0x01000007)
    first = 8 + 2 * 20
    fat = FAT_MAGIC + struct.pack(">I", 2)
    fat += struct.pack(">iiIII", 0x0100000C, 0, first, len(image), 0)
    fat += struct.pack(">iiIII", 0x01000007, 0, first + len(image), len(other), 0)
    fat += image + other
    assert [i.cpu for i in images(fat)] == ["arm64", "x86_64"]
    # What has to fail.
    _, errors = problems(HOST_PATH, macho(["/System/Library/Frameworks/AppKit.framework/Versions/C/AppKit"], [], []))
    assert len(errors) == 1 and "AppKit" in errors[0], errors
    _, errors = problems(IME_PATH, macho(["/System/Library/Frameworks/AppKit.framework/Versions/C/AppKit"], [], []))
    assert errors == [], errors
    # The host finds its app group's container through Foundation, and
    # links no other framework; the command-line tool links neither.
    container = macho(
        [
            "/System/Library/Frameworks/Foundation.framework/Versions/C/Foundation",
            "/usr/lib/libobjc.A.dylib",
        ],
        ["_objc_msgSend", "_objc_getClass", "_sel_registerName"],
        [],
    )
    assert problems(HOST_PATH, container)[1] == []
    assert len(problems("target/release/tsubame", container)[1]) == 2
    for framework in ("CoreFoundation.framework/Versions/A/CoreFoundation", "Carbon.framework/Versions/A/Carbon"):
        _, errors = problems(HOST_PATH, macho([f"/System/Library/Frameworks/{framework}"], [], []))
        assert len(errors) == 1, (framework, errors)
    swift = macho(["/usr/lib/swift/libswift_errno.dylib"], [], [])
    assert problems(IME_PATH, swift)[1] == []
    assert len(problems(HOST_PATH, swift)[1]) == 1
    _, errors = problems(IME_PATH, macho(["/usr/lib/swift/libswiftNetwork.dylib"], [], []))
    assert any("libswiftnetwork" in e for e in errors), errors
    _, errors = problems(IME_PATH, macho([], [], ["_getaddrinfo"]))
    assert any("imports _getaddrinfo" in e for e in errors), errors
    _, errors = problems(IME_PATH, macho([], ["_OBJC_CLASS_$_NSURLSession"], []))
    assert any("NSURLSession" in e for e in errors), errors
    _, errors = problems(IME_PATH, macho([], [], []), minos=(14, 0, 0))
    assert any("needs macOS 15.0" in e for e in errors), errors
    # Allowances go by the place in the bundle: the command-line tool, also
    # called tsubame, has none of the input method's.
    appkit = macho(["/System/Library/Frameworks/AppKit.framework/Versions/C/AppKit"], [], [])
    assert len(problems("target/release/tsubame", appkit)[1]) == 1
    assert len(problems("x/tsubame.app/Contents/Resources/tsubame", appkit)[1]) == 1
    assert role("tsubame.app/Contents/MacOS/tsubame-host") == HOST
    assert role(INFER_PATH) == INFERENCE
    # Outside its XPC service the inference program has no allowance.
    assert role("x/tsubame.app/Contents/MacOS/tsubame-infer") is None
    # SwiftUI for the settings app alone; it has the Swift runtime and
    # AppKit as the input method has, and none of its other frameworks.
    assert role(SETTINGS_PATH) == SETTINGS
    swiftui = macho(["/System/Library/Frameworks/SwiftUI.framework/Versions/A/SwiftUI"], [], [])
    assert problems(SETTINGS_PATH, swiftui)[1] == []
    assert len(problems(IME_PATH, swiftui)[1]) == 1
    assert problems(SETTINGS_PATH, swift)[1] == [] and problems(SETTINGS_PATH, appkit)[1] == []
    carbon = macho(["/System/Library/Frameworks/Carbon.framework/Versions/A/Carbon"], [], [])
    assert len(problems(SETTINGS_PATH, carbon)[1]) == 1
    assert len(problems("x/tsubame Settings.app/Contents/MacOS/tsubame-settings", swiftui)[1]) == 1
    # Starting programs and loading code: refused to the input method and
    # the settings app only.
    for symbol in ("_posix_spawn", "_fork", "_execve", "_system", "_popen", "_dlopen"):
        for program in (IME_PATH, SETTINGS_PATH):
            _, errors = problems(program, macho([], [], [symbol]))
            assert any(f"imports {symbol}: starts a program" in e for e in errors), (program, symbol, errors)
        assert problems(HOST_PATH, macho([], [], [symbol]))[1] == [], symbol
    assert problems(IME_PATH, macho([], [], ["_dlsym", "_posix_spawnattr_init_x"]))[1] == []
    found = {
        b"/System/Library/Frameworks/Network.framework/Network": ["network.framework"],
        b"\0/usr/lib/libcurl.4.dylib\0": ["libcurl"],
        b"CFNETWORK": ["cfnetwork"],
        b"\0NSURLSession\0": ["NSURLSession"],
        b"$s10Foundation10URLSessionC6sharedACvgZ": ["URLSession"],
        b"$s7Network12NWConnectionC": ["NWConnection"],
        b"\0nw_connection_create\0": ["nw_connection_create"],
        b"\0_getaddrinfo\0": ["getaddrinfo"],
        b"_CFSocketCreate": ["CFSocketCreate"],
        b"DNSServiceQueryRecord": ["DNSServiceQueryRecord"],
        b"\0/usr/bin/curl\0": ["/usr/bin/curl"],
        # Foundation's URL loaders, Apple events and scripts, other
        # programs.
        b"$s10Foundation4DataV10contentsOf7optionsAC0B03URLV_So20NSDataReadingOptionsVtKcfC": [
            "10contentsOf7optionsAC0B03URLV"
        ],
        b"$sSS10contentsOf8encodingSS10FoundationE3URLV_SSAEE8EncodingVtKcfC": [
            "10contentsOf8encodingSS10FoundationE3URLV"
        ],
        b"\0dataWithContentsOfURL:\0": ["ContentsOfURL"],
        b"\0initWithContentsOfURL:encoding:error:\0": ["ContentsOfURL"],
        b"\0stringWithContentsOfURL:encoding:error:\0": ["ContentsOfURL"],
        b"\0openURL:\0": ["openURL:"],
        b"NSXMLParser": ["NSXMLParser"],
        b"_OBJC_CLASS_$_NSAppleScript": ["NSAppleScript"],
        b"$sSo6NSTaskC": ["NSTask"],
        b"NSSharingServicePicker": ["NSSharingServicePicker"],
        b"\0/usr/bin/osascript\0": ["/usr/bin/osascript"],
        b"\0/usr/bin/nscurl\0": ["/usr/bin/nscurl"],
        b"/System/Library/Frameworks/OSAKit.framework/OSAKit": ["osakit"],
    }
    for data, expected in found.items():
        assert network_names(data) == expected, (data, network_names(data))
    # Whole words only, and nothing in what tsubame does use.
    for data in (
        b"_socket\0_connect\0_xpc_connection_create_mach_service\0",
        b"NSURLComponents NSHostingView getaddrinfo_x snw_x",
        b"/usr/lib/libSystem.B.dylib\0_CFStringCreateWithBytes\0",
        b"/usr/bin/true",
        # Files, by their own labels and selectors.
        b"\0stringWithContentsOfFile:encoding:error:\0",
        b"$sSS14contentsOfFile8encodingSSSS_SS10FoundationE8EncodingVtKcfC",
        b"$s10Foundation3URLV15fileURLWithPathACSS_tcfC",
        b"NSTaskbar NSTasks",
    ):
        assert network_names(data) == [], (data, network_names(data))
    # Opening the settings app: openApplicationAtURL:... for the input
    # method alone. NSWorkspace for it and for the updater, whose one call is
    # tested below. Nothing else that starts or opens a program for any.
    opener = b"\0_OBJC_CLASS_$_NSWorkspace\0_OBJC_CLASS_$_NSWorkspaceOpenConfiguration\0sharedWorkspace\0"
    opener += b"openApplicationAtURL:configuration:completionHandler:\0$sSo11NSWorkspaceC\0"
    imports = ["_OBJC_CLASS_$_NSWorkspace", "_OBJC_CLASS_$_NSWorkspaceOpenConfiguration"]
    assert problems(IME_PATH, macho([], imports, []) + opener)[1] == []
    for program in (SETTINGS_PATH, HOST_PATH, INFER_PATH, "target/release/tsubame"):
        _, errors = problems(program, macho([], imports, []) + opener)
        assert any("imports _OBJC_CLASS_$_NSWorkspace:" in e for e in errors), (program, errors)
        assert any("'openApplicationAtURL:configuration:completionHandler:'" in e for e in errors), errors
        assert any("'NSWorkspace'" in e for e in errors), (program, errors)
    for name in (
        b"openURL:",
        b"openURL:configuration:completionHandler:",
        b"openURLs:withApplicationAtURL:configuration:completionHandler:",
        b"openFile:",
        b"openFile:withApplication:andDeactivate:",
        b"openTempFile:",
        b"launchApplication:",
        b"launchApplication:showIcon:autolaunch:",
        b"launchApplicationAtURL:options:configuration:error:",
        b"launchAppWithBundleIdentifier:options:additionalEventParamDescriptor:launchIdentifier:",
        b"URLForApplicationWithBundleIdentifier:",
        b"URLsForApplicationsWithBundleIdentifier:",
        b"URLForApplicationToOpenURL:",
        b"fullPathForApplication:",
        b"absolutePathForAppBundleWithIdentifier:",
        b"setDefaultApplicationAtURL:toOpenURLsWithScheme:completionHandler:",
        b"selectFile:inFileViewerRootedAtPath:",
        b"activateFileViewerSelectingURLs:",
        b"showSearchResultsForQueryString:",
        b"setArguments:",
        b"setEnvironment:",
        b"setAppleEvent:",
        b"sendEventWithOptions:timeout:error:",
        b"LSOpenCFURLRef",
    ):
        _, errors = problems(IME_PATH, macho([], imports, []) + opener + b"\0" + name + b"\0")
        # openURL: and openURLs: are URL_LOADERS', and reported as such.
        assert len(errors) == 1 and (name.decode() in errors[0] or "'openURL" in errors[0]), (name, errors)
    for symbol in ("_LSOpenCFURLRef", "_LSOpenFromURLSpec", "_AESendMessage", "_posix_spawn", "_execve"):
        _, errors = problems(IME_PATH, macho([], imports + [symbol], []))
        assert any(f"imports {symbol}:" in e for e in errors), (symbol, errors)
    _, errors = problems(IME_PATH, macho([], [], []) + b"$sSo6NSTaskC")
    assert any("NSTask" in e for e in errors), errors
    # Words that only look alike.
    for data in (
        b"\0openWindow\0NSOpenPanel\0applicationDidFinishLaunching:\0_open\0openPanel\0",
        b"\0setActivates:\0reopenApplication:\0NSWorkspaces\0",
    ):
        assert problems(SETTINGS_PATH, macho([], [], []) + data)[1] == [], data
    # The updater: URLSession and NSWorkspace's call that opens Installer,
    # Foundation, AppKit, CoreFoundation and Security, the Swift runtime;
    # and nothing else that reaches the network or starts a program.
    assert role(UPDATER_PATH) == UPDATER
    assert role("x/tsubame.app/Contents/Helpers/tsubame-update") is None
    frameworks = [
        "/System/Library/Frameworks/Foundation.framework/Versions/C/Foundation",
        "/System/Library/Frameworks/CFNetwork.framework/Versions/A/CFNetwork",
        "/System/Library/Frameworks/AppKit.framework/Versions/C/AppKit",
        "/System/Library/Frameworks/CoreFoundation.framework/Versions/A/CoreFoundation",
        "/System/Library/Frameworks/Security.framework/Versions/A/Security",
        "/usr/lib/libobjc.A.dylib",
        "/usr/lib/swift/libswiftDispatch.dylib",
    ]
    fetcher = [
        "_OBJC_CLASS_$_NSURLSession",
        "_OBJC_CLASS_$_NSURLSessionConfiguration",
        "_OBJC_CLASS_$_NSWorkspace",
        "_OBJC_CLASS_$_NSWorkspaceOpenConfiguration",
        "_SecKeyVerifySignature",
        "_posix_spawn",
    ]
    fetching = b"\0$s10Foundation10URLSessionC\0URLSessionDataDelegate\0dataTaskWithRequest:\0"
    fetching += b"\0com.apple.nsurlsessiond\0CFNetwork\0"
    fetching += b"openURLs:withApplicationAtURL:configuration:completionHandler:\0"
    # The delegate protocols' descriptions, as Swift copies them in, and a
    # Swift name with the operators after the type's (an optional property).
    fetching += b'v40@0:8@"NSURLSession"16@"NSURLSessionDataTask"24@"NSURLSessionDownloadTask"32\0'
    fetching += b'v40@0:8@"NSURLSession"16@"NSURLSessionDataTask"24@"NSURLSessionStreamTask"32\0'
    fetching += b'v40@0:8@"NSURLSession"16@"NSURLSessionTask"24@"NSURLSessionTaskMetrics"32\0'
    fetching += b"URLSessionDidFinishEventsForBackgroundURLSession:\0_symbolic So12NSURLSessionCSg\0"
    fetching += b"LLSo12NSURLSessionCSgvpWvd\0"
    assert problems(UPDATER_PATH, macho(frameworks, fetcher, []) + fetching)[1] == []
    # Gatekeeper's names are looked up, not imported; as text they may be there.
    for symbol in ("_SecAssessmentCreate", "_kSecAssessmentAssessmentAuthorityOverride"):
        for image in (macho(frameworks, [symbol], []), macho(frameworks, [], [symbol])):
            _, errors = problems(UPDATER_PATH, image)
            assert len(errors) == 1 and "LOOKED_UP" in errors[0], (symbol, errors)
        named = macho(frameworks, ["_dlsym"], []) + b"\0" + symbol[1:].encode() + b"\0"
        assert problems(UPDATER_PATH, named)[1] == [], symbol
    # The selector twice in a row is still the selector, and so is the
    # linker's stub that sends it.
    twice = b"\0openURLs:withApplicationAtURL:configuration:completionHandler:" * 2 + b"\0"
    twice += b"_objc_msgSend$lock\0_objc_msgSend$openURLs:withApplicationAtURL:configuration:completionHandler:\0"
    assert problems(UPDATER_PATH, macho([], [], []) + twice)[1] == []
    _, errors = problems(UPDATER_PATH, macho([], [], []) + b"\0_objc_msgSend$openURLs:\0")
    assert any("'openURLs:'" in e for e in errors), errors
    # Making a task other than a data task, by Objective-C or Swift, and
    # the protocols' names in another form, stay refused.
    for name in (
        b"downloadTaskWithRequest:",
        b"uploadTaskWithRequest:fromData:",
        b"streamTaskWithHostName:port:",
        b"webSocketTaskWithURL:",
        b"$sSo12NSURLSessionC10FoundationE8download3for8delegate",
        b"$sSo12NSURLSessionC10FoundationE6upload3for4from8delegate",
    ):
        _, errors = problems(UPDATER_PATH, macho([], [], []) + b"\0" + name + b"\0")
        assert errors and all("TASK_MAKERS" in e for e in errors), (name, errors)
    for name in (b"NSURLSessionDownloadTask", b'"NSURLSessionStreamTask"', b"URLSessionDidFinishEventsForBackgroundURLSession:extra:"):
        _, errors = problems(UPDATER_PATH, macho([], [], []) + b"\0" + name + b"\0")
        assert errors and all("networking" in e for e in errors), (name, errors)
    for symbol in ("_OBJC_CLASS_$_NSURLSessionDownloadTask", "_OBJC_CLASS_$_NSURLSessionWebSocketTask"):
        _, errors = problems(UPDATER_PATH, macho([], [symbol], []))
        assert any(f"imports {symbol}:" in e for e in errors), (symbol, errors)
    for name in (
        b"URLSessionWebSocketTask",
        b"$s10Foundation23URLSessionWebSocketTaskC",
        b"NSURLSessionStreamTask",
        b"URLSessionDownloadTask",
        b"URLSessionUploadTask",
        b"URLSessionDownloadDelegate",
        b"\0openURLs:\0",
        b"\0openURLs:withApplicationAtURL:configuration:completionHandler:andMore:\0",
    ):
        _, errors = problems(UPDATER_PATH, macho([], [], []) + b"\0" + name + b"\0")
        assert errors and all("networking" in e for e in errors), (name, errors)
    for program in (IME_PATH, SETTINGS_PATH, HOST_PATH, INFER_PATH, "x/other/tsubame-update"):
        _, errors = problems(program, macho([], fetcher[:2], []) + fetching)
        assert any("NSURLSession" in e for e in errors), (program, errors)
        assert any("'URLSessionC'" in e for e in errors), (program, errors)
        assert any("'openURLs:'" in e for e in errors), (program, errors)
    security = macho(["/System/Library/Frameworks/Security.framework/Versions/A/Security"], [], [])
    for program in (IME_PATH, SETTINGS_PATH, HOST_PATH, INFER_PATH):
        assert len(problems(program, security)[1]) == 1, program
    cfnetwork = macho(["/System/Library/Frameworks/CFNetwork.framework/Versions/A/CFNetwork"], [], [])
    for program in (IME_PATH, SETTINGS_PATH, HOST_PATH, INFER_PATH):
        assert any("links /System/Library/Frameworks/CFNetwork" in e for e in problems(program, cfnetwork)[1]), program
    # Network.framework itself, and CFNetwork's own functions, stay refused
    # to the updater.
    _, errors = problems(UPDATER_PATH, cfnetwork + b"\0/System/Library/Frameworks/Network.framework/Network\0")
    assert any("'network.framework'" in e for e in errors), errors
    _, errors = problems(UPDATER_PATH, cfnetwork + b"\0_CFNetworkCopySystemProxySettings\0_CFHTTPMessageCreateRequest\0")
    assert any("CFNetworkCopySystemProxySettings" in e for e in errors), errors
    assert any("CFHTTPMessageCreateRequest" in e for e in errors), errors
    for name in (
        b"NSURLConnection",
        b"\0_getaddrinfo\0",
        b"$s7Network12NWConnectionC",
        b"CFNetworkCopyProxiesForURL",
        b"\0/usr/bin/curl\0",
        b"$sSo6NSTaskC",
        b"\0dataWithContentsOfURL:\0",
        b"\0openURL:\0",
        b"NSAppleScript",
    ):
        _, errors = problems(UPDATER_PATH, macho([], [], []) + b"\0" + name + b"\0")
        assert errors and all("networking" in e for e in errors), (name, errors)
    for symbol in ("_OBJC_CLASS_$_NSURLConnection", "_getaddrinfo", "_LSOpenCFURLRef", "_AESendMessage"):
        _, errors = problems(UPDATER_PATH, macho([], [symbol], []))
        assert any(f"imports {symbol}:" in e for e in errors), (symbol, errors)
    for name in (b"setArguments:", b"launchApplication:", b"openFile:", b"LSOpenCFURLRef"):
        _, errors = problems(UPDATER_PATH, macho([], [], []) + b"\0" + name + b"\0")
        assert len(errors) == 1 and "LAUNCHERS" in errors[0], (name, errors)
    swiftui = macho(["/System/Library/Frameworks/SwiftUI.framework/Versions/A/SwiftUI"], [], [])
    assert len(problems(UPDATER_PATH, swiftui)[1]) == 1
    for bad in (b"", b"\xcf\xfa\xed\xfe\0\0", FAT_MAGIC + b"\0\0\0\x34"):
        try:
            images(bad)
        except NotMachO:
            pass
        else:
            raise AssertionError(bad)
    print("self-test: libraries, imports, versions, network names and launchers are read and judged")


def starts_as_program(path):
    try:
        with open(path, "rb") as file:
            return file.read(4) in (MH_MAGIC_64, FAT_MAGIC, FAT_MAGIC_64)
    except OSError:
        return True  # reported when it is read


def find(paths):
    for path in paths:
        if os.path.isdir(path):
            for directory, _, files in sorted(os.walk(path)):
                for name in sorted(files):
                    full = os.path.join(directory, name)
                    if not os.path.islink(full) and starts_as_program(full):
                        yield full
        else:
            yield path


def main(arguments):
    flags = {"--self-test", "--cross-check"}
    minos = None
    rest = []
    iterator = iter(arguments)
    for argument in iterator:
        if argument == "--minos":
            parts = [int(p) for p in next(iterator, "").split(".") if p.isdigit()]
            minos = tuple((parts + [0, 0, 0])[:3])
        else:
            rest.append(argument)
    if "--self-test" in rest:
        self_test()
    paths = [a for a in rest if a not in flags]
    if "--self-test" in rest and not paths:
        return 0
    if not paths or any(a.startswith("-") for a in paths) or minos == (0, 0, 0):
        print(__doc__.strip(), file=sys.stderr)
        return 2
    checked = failed = 0
    for path in find(paths):
        checked += 1
        try:
            with open(path, "rb") as file:
                data = file.read()
            lines, errors = problems(path, data, minos)
            if "--cross-check" in rest:
                errors += cross_check(path, data)
        except (OSError, NotMachO, subprocess.CalledProcessError) as error:
            print(f"{path}: cannot be read as a Mach-O program: {error}")
            failed += 1
            continue
        print("\n".join(lines + errors))
        failed += len(errors)
    if checked == 0:
        print("error: no Mach-O program found")
        return 1
    if failed:
        print(f"error: {failed} problem(s) in {checked} file(s)")
        return 1
    print(
        f"ok: {checked} file(s) link only what their list allows, "
        "and name no networking framework, class or function but what the updater is allowed"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
