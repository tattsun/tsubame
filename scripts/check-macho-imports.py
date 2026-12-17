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
- its bytes against NETWORK_NAMES: frameworks and libraries that talk to
  other machines, and the classes and functions of Apple's frameworks that
  do. A program can open a framework by name at run time (dlopen, NSBundle,
  NSClassFromString) without linking anything, and the load commands alone
  would not show it. It is a tripwire, not a proof: a name put together at
  run time passes it. What enforces the rule is the sandbox (App Sandbox
  without network entitlements for the input method, the pure-computation
  sandbox for the inference process; docs/macos-frontend.md). The engine
  host is not sandboxed, and uses Unix sockets, so socket() and connect()
  cannot be told apart from TCP here: for it, this check is the tripwire.
  The same goes for LAUNCHERS: a selector put together at run time passes.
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
ROLES = {
    "Contents/MacOS/tsubame": INPUT_METHOD,
    "Contents/MacOS/tsubame-host": HOST,
    "Contents/MacOS/tsubame-infer": INFERENCE,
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
# why), and what the input method's AppKit layer links too.
_INPUT_METHOD = {INPUT_METHOD}
_INFERENCE = {INFERENCE}
_SETTINGS = {SETTINGS}
_APPS = _INPUT_METHOD | _SETTINGS
ALLOWED_FOR = {
    "/System/Library/Frameworks/Accelerate.framework/Versions/A/Accelerate": _INFERENCE,
    "/usr/lib/libc++.1.dylib": _INFERENCE,
    "/System/Library/Frameworks/AppKit.framework/Versions/C/AppKit": _APPS,
    "/System/Library/Frameworks/Carbon.framework/Versions/A/Carbon": _INPUT_METHOD,
    "/System/Library/Frameworks/Cocoa.framework/Versions/A/Cocoa": _INPUT_METHOD,
    "/System/Library/Frameworks/CoreFoundation.framework/Versions/A/CoreFoundation": _APPS,
    "/System/Library/Frameworks/CoreGraphics.framework/Versions/A/CoreGraphics": _APPS,
    "/System/Library/Frameworks/Foundation.framework/Versions/C/Foundation": _APPS | _INFERENCE,
    "/System/Library/Frameworks/InputMethodKit.framework/Versions/A/InputMethodKit": _INPUT_METHOD,
    "/System/Library/Frameworks/SwiftUI.framework/Versions/A/SwiftUI": _SETTINGS,
    "/usr/lib/libobjc.A.dylib": _APPS,
}

# The Swift runtime and the overlays the compiler links for each module the
# Swift code imports, directly or through another (Darwin's parts, OSLog,
# simd, ...). Which ones depends on the Xcode version (Xcode 16.4 and 26
# differ by ten), so these are matched by pattern, for the programs in
# Swift only; libswiftNetwork is still refused by NETWORK_NAMES.
SWIFT_RUNTIME = re.compile(r"^/usr/lib/swift/libswift[A-Za-z_]+\.dylib$")
SWIFT_PROGRAMS = _APPS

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

# Names no program of tsubame has a reason to contain, compared without
# case: frameworks and libraries that reach other machines (or show web
# pages, which do, or run scripts, which can), and the programs that
# download or run scripts.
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

# The one exception: the input method opens the settings app inside its
# own bundle, for 設定を開く… in the input menu (the owner's decision of
# 2026-12-17; SettingsApp.swift), with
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
}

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


def network_names(data):
    """The names of NETWORK_NAMES in `data`, without case, and the classes
    and functions of NETWORK_SYMBOLS, whole and with case."""
    lowered = data.lower()
    found = {name for name in NETWORK_NAMES if name.encode("ascii") in lowered}
    found |= {match.decode("ascii") for match in NETWORK_SYMBOLS.findall(data)}
    found |= {match.decode("ascii") for match in URL_LOADERS.findall(data)}
    return sorted(found)


def network_symbols(symbols):
    return sorted(
        symbol for symbol in symbols if NETWORK_SYMBOLS.search(symbol.encode("utf-8", "replace"))
    )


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
        for symbol in network_symbols(image.symbols):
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
        for symbol in network_symbols(image.weak_definitions):
            errors.append(f"  error: defines {symbol} weakly: networking (see NETWORK_SYMBOLS)")
        if minos and (image.minos is None or image.minos > minos):
            errors.append(
                f"  error: needs macOS {show(image.minos) if image.minos else '(unknown)'}, "
                f"newer than {show(minos)} (MACOSX_DEPLOYMENT_TARGET, swiftc -target)"
            )
    for name in network_names(data):
        errors.append(
            f"  error: contains the name {name!r}: networking, which no program of "
            "tsubame may use (see NETWORK_NAMES and NETWORK_SYMBOLS)"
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
INFER_PATH = "x/tsubame.app/Contents/MacOS/tsubame-infer"
SETTINGS_PATH = "x/tsubame.app/Contents/Helpers/tsubame Settings.app/Contents/MacOS/tsubame-settings"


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
    # Starting programs and loading code: refused to the input method only.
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
        # programs (what the security review of 2026-12-16 found missing).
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
    # Opening the settings app: NSWorkspace and openApplicationAtURL:... for
    # the input method alone, nothing else that starts or opens a program
    # for any.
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
        "and name no networking framework, class or function"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
