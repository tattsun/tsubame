#!/usr/bin/env python3
"""Fails if a Windows program file needs a DLL that Windows itself lacks,
or lacks the hardening every file of the package is built with.

    check-pe-imports.py [--forbid-only [--hardening]] [--self-test] <file or directory>...
    check-pe-imports.py --guarded-objects <.lib file or directory>...

Reads the import tables (ordinary and delay-loaded) of every file given, or
found under a directory given that is named `.dll` or `.exe` or starts as a
Windows program does (`MZ`), and compares the names of the DLLs they ask
for with the list below, and for some the functions too (ONLY_FUNCTIONS).
Run by CI on the staged Windows package, so that what is checked is what a
tester installs.

Why: a build machine has the Visual C++ runtime DLLs (VCRUNTIME140.dll and
friends), a freshly installed Windows does not, and a program that imports
one cannot be loaded there. Nothing run on the build machine notices. See
"The C runtime" in docs/windows-frontend.md.

Each file must also have been built with the hardening of
.cargo/config.toml, which its headers say: address space layout
randomization (DYNAMIC_BASE, with relocations; HIGH_ENTROPY_VA for 64-bit
files), data execution prevention (NX_COMPAT), Control Flow Guard (GUARD_CF,
and instrumented code in the load configuration), compatibility with shadow
stacks for x86 and x64 (/CETCOMPAT: a debug directory entry of type 20), and
imports looked for in System32 only (/DEPENDENTLOADFLAG:0x800, in the load
configuration). Why: the text service's DLL is part of every program the
user types in, and a program started with strict Control Flow Guard or
strict shadow stacks refuses a DLL built without them. See "Hardening" in
docs/windows-frontend.md.

`--forbid-only` checks only for the runtime DLLs named in FORBIDDEN: for
programs that are not in the package and may use more of Windows than the
list allows. With `--hardening` also for the hardening.

`--guarded-objects` reads static libraries instead (`.lib`, given or found
under a directory given) and fails if an object in them was not compiled
with /guard:cf (the compiler's mark, bit 0x800 of the symbol @feat.00): the
linker marks a program as guarded whatever its objects were compiled
with, and the indirect calls of code compiled without it go unchecked.
CI runs it on llama.cpp's libraries, the only native code.

Without `--forbid-only`, the check also looks through each file's bytes for
the names in NETWORK_NAMES (Windows' networking DLLs, its HTTP and XML COM
objects, the Windows Runtime's network namespaces, and programs that
download), as text of either width and any case; for the class ids in
NETWORK_CLASSES, in memory or as text; and for the functions in
NETWORK_FUNCTIONS, functions of DLLs on the list that reach other machines:
a program can load a DLL by name at run time (LoadLibrary, GetProcAddress)
or create a COM object through ole32 without importing anything, and the
import tables alone would not show it. It is a tripwire, not a proof: it
finds the names on these lists and nothing else.

`--self-test` first checks the scan against small examples.

The files are read as bytes; nothing in them is run, so this works on any
system. Standard library only.
"""

import os
import re
import struct
import sys
import uuid

# DLLs that are part of every Windows 10 and 11 installation and that the
# package is known to use. Deliberately short and exact, without patterns: a
# new name here is a decision. Before adding one, check that it is in
# System32 of a fresh Windows (not only of a machine with Visual Studio),
# and note that nothing for networking is here: only the updater makes
# network connections (ALLOWED_FOR), and any other program that starts
# importing ws2_32.dll or winhttp.dll should fail this check.
ALLOWED = {
    "advapi32.dll",
    # WaitOnAddress and friends, used by Rust's standard library. An API
    # set: Windows maps the name to a system DLL.
    "api-ms-win-core-synch-l1-2-0.dll",
    # The system random number generator (Rust's standard library).
    "bcryptprimitives.dll",
    "combase.dll",
    # The settings program (tsubame-settings.exe): the common controls (list
    # view, progress bar, task dialogs; version 6, which its manifest asks
    # for), the file dialogs, the dark title bar, and the dark scroll bars
    # and list headers.
    "comctl32.dll",
    "comdlg32.dll",
    "dwmapi.dll",
    "gdi32.dll",
    "kernel32.dll",
    "ntdll.dll",
    "ole32.dll",
    "oleaut32.dll",
    "user32.dll",
    "uxtheme.dll",
    # CreateAppContainerProfile and DeleteAppContainerProfile: the engine
    # host registers an AppContainer profile for each start of the inference
    # process, which Windows needs before it starts a process in an
    # AppContainer, and deletes it before that process runs.
    "userenv.dll",
}

# DLLs that only the files named with them may use.
ALLOWED_FOR = {
    # Windows Installer: the installer's custom actions (tsubame_setup.dll,
    # packaging/windows/setup) read their data and write to the log through
    # it. They run inside Windows Installer, which has it loaded already.
    # Nothing that is installed has a reason to.
    "msi.dll": {"tsubame_setup.dll"},
    # The updater (tsubame-update.exe, docs/updater.md), the one program of
    # tsubame that makes network connections: HTTPS to GitHub (winhttp), the
    # SHA-256 and SHA-512 hashes and the RSA check of the manifest's
    # signature (bcrypt), and the Authenticode check of a signed installer
    # (wintrust, and crypt32 for the signer's name).
    # The engine host encrypts the user's input history on disk
    # (docs/user-data.md, "Encryption"): AES-GCM and random numbers
    # (bcrypt), and a key that Windows keeps for the user (crypt32, of which
    # it may use nothing else: ONLY_FUNCTIONS).
    "bcrypt.dll": {"tsubame-update.exe", "tsubame-host.exe"},
    # The settings program's Updates page names the programs that still
    # have an older text service loaded after an update: Windows' Restart
    # Manager says which processes use the files the update set aside, and
    # each program file's version information gives its name
    # (crates/tsubame-settings/src/win/older.rs).
    "rstrtmgr.dll": {"tsubame-settings.exe"},
    "version.dll": {"tsubame-settings.exe"},
    "crypt32.dll": {"tsubame-update.exe", "tsubame-host.exe"},
    "winhttp.dll": {"tsubame-update.exe"},
    "wintrust.dll": {"tsubame-update.exe"},
}

# DLLs of which a file may import these functions only: (file, DLL). crypt32
# also has functions that fetch certificates and lists of revoked ones from
# the network, which the engine host has no reason to.
ONLY_FUNCTIONS = {
    ("tsubame-host.exe", "crypt32.dll"): {"CryptProtectData", "CryptUnprotectData"},
}

# Names that no program of the package but the updater (NETWORK_ALLOWED_FOR)
# has a reason to contain: the DLLs Windows makes network connections with,
# the COM objects that send HTTP requests, and the Windows Runtime's network
# namespaces (a runtime class is created by its name, through combase, which
# is allowed). Base names, compared without case, so that "WS2_32.dll",
# "ws2_32" and L"Ws2_32.DLL" all count.
NETWORK_NAMES = (
    "ws2_32",
    "wsock32",
    "mswsock",
    "winhttp",
    "wininet",
    "urlmon",
    "dnsapi",
    "iphlpapi",
    "webio",
    "xmlhttp",
    "windows.web.",
    "windows.networking",
    # More DLLs that talk to other machines (or load what does), by name at
    # run time.
    "httpapi",
    "websocket",
    "netapi32",
    "mpr.dll",
    "rasapi32",
    "cryptnet",
    "rpcrt4",
    "davclnt",
    "wsdapi",
    "wlanapi",
    "bluetoothapis",
    "fwpuclnt",
    "mshtml",
    "ieframe",
    "shdocvw",
    "url.dll",
    # COM objects that fetch from an address, by ProgID; msxml covers
    # Msxml2.DOMDocument and friends, xmldom Microsoft.XMLDOM.
    "msxml",
    "xmldom",
    "cdo.message",
    "internetexplorer.application",
    "shell.application",
    # Windows Runtime classes that open an address.
    "windows.system.launcher",
    "windows.system.remotesystems",
    "windows.data.xml.dom",
    "windows.storage.storagefile",
    # Programs that download, started by name.
    "curl.exe",
    "wget.exe",
    "bitsadmin",
    "certutil",
    "mshta",
)

# COM classes that send HTTP requests or download files, by class id: a
# program can create one with CoCreateInstance and the 16 bytes of its
# CLSID, without naming anything.
NETWORK_CLASSES = {
    # WinHttp.WinHttpRequest.5.1 (httprequestid.h)
    "WinHttpRequest": "2087c2f4-2cef-4953-a8ab-66779b670495",
    # The Background Intelligent Transfer Service (bits.h, bits1_5.h)
    "BackgroundCopyManager": "4991d34b-80a1-4291-83b6-3328366b9097",
    "BackgroundCopyManager1_5": "f087771f-d74f-4c1a-bb8a-e16aca9124ea",
    # MSXML 6 (msxml6.h): XMLHTTP60, ServerXMLHTTP60, DOMDocument60
    "XMLHTTP60": "88d96a0a-f192-11d4-a65f-0040963251e5",
    "ServerXMLHTTP60": "88d96a0b-f192-11d4-a65f-0040963251e5",
    "DOMDocument60": "88d96a05-f192-11d4-a65f-0040963251e5",
    # InternetExplorer.Application (exdisp.h)
    "InternetExplorer": "0002df01-0000-0000-c000-000000000046",
}

# Functions of DLLs on the list that reach another machine, or create a
# COM object there or from an address: whether imported or named for
# GetProcAddress, the name is in the file as ASCII. Matched whole and with
# case, as Windows matches them (CoGetObject, not CoGetObjectContext).
NETWORK_FUNCTIONS = re.compile(
    rb"(?<![A-Za-z0-9_])("
    rb"RegConnectRegistry(?:Ex)?[AW]"  # another machine's registry
    rb"|CoCreateInstanceEx"  # a COM object on another machine
    rb"|CoGetObject|MkParseDisplayName(?:Ex)?|BindMoniker"  # a moniker: script:https://..., \\host\...
    rb"|CoGetInstanceFrom(?:File|IStorage)"
    rb"|OpenSCManager[AW]"  # another machine's services
    rb"|ShellExecute(?:Ex)?[AW]"  # opens an address in whatever handles it
    rb")(?![A-Za-z0-9_])"
)

# Network names (of NETWORK_NAMES or NETWORK_CLASSES) that only the files
# named with them may contain: WinHTTP, for the updater (docs/updater.md),
# and nothing else for it either.
NETWORK_ALLOWED_FOR = {"winhttp": {"tsubame-update.exe"}}

# What a binary linked with the dynamic C or C++ runtime imports. These get
# their own message, because the cure is known: link the static runtime.
FORBIDDEN = re.compile(
    r"^(vcruntime\d+(_\d+)?d?|msvcp\d+(_\w+)?d?|msvcr\d+d?|vcomp\d+d?|concrt\d+d?"
    r"|ucrtbased?|api-ms-win-crt-.*)\.dll$"
)

MACHINES = {0x014C: "x86", 0x8664: "x64", 0xAA64: "ARM64"}


class NotPe(Exception):
    pass


class Image:
    """The headers of a PE image that the checks read."""

    def __init__(self, data):
        self.data = data
        try:
            if data[:2] != b"MZ":
                raise NotPe("no MZ header")
            pe = self.u32(0x3C)
            if data[pe : pe + 4] != b"PE\0\0":
                raise NotPe("no PE header")
            self.machine = self.u16(pe + 4)
            section_count = self.u16(pe + 6)
            self.characteristics = self.u16(pe + 22)
            optional = pe + 24
            magic = self.u16(optional)
            if magic == 0x10B:  # PE32
                self.plus = False
                self.directories = optional + 96
            elif magic == 0x20B:  # PE32+
                self.plus = True
                self.directories = optional + 112
            else:
                raise NotPe(f"unknown optional header {magic:#x}")
            # At the same place in both.
            self.dll_characteristics = self.u16(optional + 70)
            self.directory_count = self.u32(self.directories - 4)
            self.sections = []
            table = optional + self.u16(pe + 20)
            for index in range(section_count):
                entry = table + 40 * index
                virtual_size, virtual_address, raw_size, raw_offset = struct.unpack_from(
                    "<IIII", data, entry + 8
                )
                self.sections.append((virtual_address, max(virtual_size, raw_size), raw_offset))
        except (struct.error, ValueError, IndexError) as error:
            raise NotPe(f"truncated or damaged: {error}") from None

    def u16(self, offset):
        return struct.unpack_from("<H", self.data, offset)[0]

    def u32(self, offset):
        return struct.unpack_from("<I", self.data, offset)[0]

    def offset_of(self, rva):
        for virtual_address, size, raw_offset in self.sections:
            if virtual_address <= rva < virtual_address + size:
                return rva - virtual_address + raw_offset
        raise NotPe(f"address {rva:#x} is in no section")

    def name_at(self, rva):
        start = self.offset_of(rva)
        end = self.data.index(b"\0", start)
        return self.data[start:end].decode("ascii")

    def directory(self, index):
        """(address, size) of a data directory; (0, 0) if there is none."""
        if index >= self.directory_count:
            return 0, 0
        return struct.unpack_from("<II", self.data, self.directories + 8 * index)


    def functions_at(self, rva):
        """The names in an import name table: `#7` for an import by number."""
        size, form, by_number = (8, "<Q", 1 << 63) if self.plus else (4, "<I", 1 << 31)
        at = self.offset_of(rva)
        names = []
        while True:
            value = struct.unpack_from(form, self.data, at)[0]
            if value == 0:
                return names
            # A name follows a two-byte hint.
            names.append(f"#{value & 0xFFFF}" if value & by_number else self.name_at(value + 2))
            at += size


def imports(data):
    """(machine, [(DLL name, [functions])]) of a PE image."""
    try:
        image = Image(data)
        found = []
        # Import directory: 20-byte entries, the name's address at +12, that
        # of the functions' names at +0 (or, if there is none, at +16, where
        # Windows writes the addresses over them), ended by an entry of
        # zeros.
        rva = image.directory(1)[0]
        if rva:
            entry = image.offset_of(rva)
            while any(data[entry : entry + 20]):
                functions = image.functions_at(image.u32(entry) or image.u32(entry + 16))
                found.append((image.name_at(image.u32(entry + 12)), functions))
                entry += 20
        # Delay-load directory: 32-byte entries, the name's address at +4,
        # that of the functions' names at +16.
        rva = image.directory(13)[0]
        if rva:
            entry = image.offset_of(rva)
            while any(data[entry : entry + 32]):
                functions = image.functions_at(image.u32(entry + 16))
                found.append((image.name_at(image.u32(entry + 4)), functions))
                entry += 32
        return MACHINES.get(image.machine, f"machine {image.machine:#x}"), found
    except (struct.error, ValueError, IndexError) as error:
        raise NotPe(f"truncated or damaged: {error}") from None


# The hardening every program and DLL of the package is built with
# (.cargo/config.toml; "Hardening" in docs/windows-frontend.md), as the
# bits of the optional header's DllCharacteristics that say so.
DYNAMIC_BASE = 0x0040  # address space layout randomization
HIGH_ENTROPY_VA = 0x0020  # ... over the whole 64-bit address space
NX_COMPAT = 0x0100  # data execution prevention
GUARD_CF = 0x4000  # Control Flow Guard
# The file header's Characteristics: no relocations, so no randomization.
RELOCS_STRIPPED = 0x0001
# The load configuration's GuardFlags: the code checks indirect calls.
GUARD_CF_INSTRUMENTED = 0x00000100
# A debug directory entry of type 20 (IMAGE_DEBUG_TYPE_EX_DLLCHARACTERISTICS)
# holds more such bits; this one is /CETCOMPAT.
DEBUG_TYPE_EX_DLLCHARACTERISTICS = 20
EX_CET_COMPAT = 0x0001
# The load configuration's DependentLoadFlags (/DEPENDENTLOADFLAG): where
# the DLLs the file imports are looked for. LOAD_LIBRARY_SEARCH_SYSTEM32.
SEARCH_SYSTEM32 = 0x0800
# x86 and x64 have shadow stacks (CET), ARM64 has not.
CET_MACHINES = {0x014C, 0x8664}


def hardening(data):
    """What `data`, a PE image, lacks of the hardening the package needs,
    as a list of reasons (empty: nothing), and a short summary of what it
    has."""
    try:
        image = Image(data)
        bits = image.dll_characteristics
        missing = []
        has = []
        if bits & DYNAMIC_BASE and not image.characteristics & RELOCS_STRIPPED:
            has.append("ASLR")
        else:
            missing.append(
                "no address space layout randomization (DYNAMIC_BASE, with relocations)"
            )
        if image.plus:
            if bits & HIGH_ENTROPY_VA:
                has.append("high-entropy ASLR")
            else:
                missing.append("no high-entropy address space layout randomization (HIGH_ENTROPY_VA)")
        if bits & NX_COMPAT:
            has.append("DEP")
        else:
            missing.append("no data execution prevention (NX_COMPAT)")

        # The load configuration: its first field is its own size, and a
        # field past that size is not there (older linkers wrote less).
        guard_flags = 0
        dependent = 0
        rva = image.directory(10)[0]
        if rva:
            at = image.offset_of(rva)
            size = image.u32(at)
            # (DependentLoadFlags, GuardFlags) offsets, PE32+ and PE32.
            dependent_at, guard_at = (0x4E, 0x90) if image.plus else (0x36, 0x58)
            if size >= dependent_at + 2:
                dependent = image.u16(at + dependent_at)
            if size >= guard_at + 4:
                guard_flags = image.u32(at + guard_at)
        if bits & GUARD_CF and guard_flags & GUARD_CF_INSTRUMENTED:
            has.append("CFG")
        else:
            missing.append(
                "no Control Flow Guard (GUARD_CF, and instrumented code in the load configuration)"
            )

        if image.machine in CET_MACHINES:
            extended = None
            rva, size = image.directory(6)
            if rva:
                at = image.offset_of(rva)
                for entry in range(at, at + size - 27, 28):
                    if image.u32(entry + 12) != DEBUG_TYPE_EX_DLLCHARACTERISTICS:
                        continue
                    raw_size, raw_rva, raw_offset = struct.unpack_from("<III", data, entry + 16)
                    if raw_size >= 4:
                        offset = raw_offset or image.offset_of(raw_rva)
                        extended = image.u32(offset)
            if extended is not None and extended & EX_CET_COMPAT:
                has.append("CET")
            else:
                missing.append("not marked compatible with shadow stacks (/CETCOMPAT)")

        if dependent & SEARCH_SYSTEM32:
            has.append("imports from System32")
        else:
            missing.append(
                f"imports may be loaded from outside System32 (DependentLoadFlags {dependent:#x}, "
                "not /DEPENDENTLOADFLAG:0x800)"
            )
        return missing, ", ".join(has)
    except (struct.error, ValueError, IndexError) as error:
        raise NotPe(f"truncated or damaged: {error}") from None


# The mark the compiler puts in every object it compiled: the value of the
# symbol @feat.00. 0x800: compiled with /guard:cf.
FEAT_GUARD_CF = 0x800
# ANON_OBJECT_HEADER_BIGOBJ's class id (objects compiled with /bigobj).
BIGOBJ_CLASS = uuid.UUID("d1baa1c7-baee-4ba9-af20-faf66aa4dcb8").bytes_le


def library_members(data):
    """(name, bytes) of each object in a static library (`.lib`, the ar
    format Microsoft's librarian writes)."""
    if data[:8] != b"!<arch>\n":
        raise NotPe("not a static library (no !<arch>)")
    at = 8
    names = b""
    while at + 60 <= len(data):
        header = data[at : at + 60]
        name = header[:16].rstrip(b" ")
        try:
            size = int(header[48:58])
        except ValueError:
            raise NotPe(f"a damaged member header at {at}") from None
        body = data[at + 60 : at + 60 + size]
        at += 60 + size + (size & 1)
        if name == b"//":
            names = body
            continue
        # The symbol tables ("/", twice) and other members of the
        # librarian's own ("/<ECSYMBOLS>/").
        if name == b"/" or name.startswith(b"/<"):
            continue
        if name.startswith(b"/") and name[1:].isdigit():
            start = int(name[1:])
            end = min(i for i in (names.find(b"\0", start), names.find(b"/\n", start), len(names)) if i >= 0)
            name = names[start:end]
        yield name.rstrip(b"/").decode("utf-8", "replace"), body


def object_features(obj):
    """The value of @feat.00 in a COFF object; None if it has none. Raises
    NotPe for what is not an ordinary or /bigobj COFF object: code compiled
    for link-time code generation (/GL) cannot be checked."""
    try:
        sig1, sig2 = struct.unpack_from("<HH", obj, 0)
        if sig1 == 0 and sig2 == 0xFFFF:
            version = struct.unpack_from("<H", obj, 4)[0]
            if version >= 2 and obj[12:28] == BIGOBJ_CLASS:
                symbols, count = struct.unpack_from("<II", obj, 48)
                record = 20
            elif version == 0:
                return "import"  # a short import entry, not code
            else:
                raise NotPe("not an ordinary object (compiled with /GL?)")
        else:
            symbols, count = struct.unpack_from("<II", obj, 8)
            record = 18
        index = 0
        while index < count:
            at = symbols + record * index
            if obj[at : at + 8] == b"@feat.00":
                return struct.unpack_from("<I", obj, at + 8)[0]
            auxiliary = obj[at + record - 1]
            index += 1 + auxiliary
        return None
    except (struct.error, IndexError) as error:
        raise NotPe(f"truncated or damaged: {error}") from None


def guarded_objects(paths):
    """Checks that every object in the static libraries under `paths` was
    compiled with /guard:cf. Prints a line per library; returns the number
    of problems."""
    failed = 0
    libraries = []
    for path in paths:
        if os.path.isdir(path):
            for directory, _, files in sorted(os.walk(path)):
                libraries += [os.path.join(directory, n) for n in sorted(files) if n.lower().endswith(".lib")]
        else:
            libraries.append(path)
    if not libraries:
        print("error: no static library (.lib) found")
        return 1
    for library in libraries:
        try:
            with open(library, "rb") as file:
                data = file.read()
            members = list(library_members(data))
        except (OSError, NotPe) as error:
            print(f"{library}: cannot be read as a static library: {error}")
            failed += 1
            continue
        unguarded = []
        objects = 0
        for name, body in members:
            try:
                features = object_features(body)
            except NotPe as error:
                unguarded.append(f"{name} ({error})")
                continue
            if features == "import":
                continue
            objects += 1
            if features is None or not features & FEAT_GUARD_CF:
                unguarded.append(name if features is None else f"{name} (@feat.00 {features:#x})")
        if unguarded or objects == 0:
            print(f"{library}: {objects} object(s)")
            for name in unguarded:
                print(f"  error: {name} was not compiled with Control Flow Guard (/guard:cf)")
            if objects == 0:
                print("  error: no object in it")
            failed += len(unguarded) + (objects == 0)
        else:
            print(f"{library}: {objects} object(s), each compiled with /guard:cf")
    return failed


def network_names(data):
    """The names of NETWORK_NAMES that occur in `data`, in ASCII or UTF-16;
    of NETWORK_CLASSES whose class id does, as a GUID in memory or as text
    of either width; and the functions of NETWORK_FUNCTIONS named in it."""
    # bytes.lower() changes A-Z only, which is also right for the low byte
    # of a UTF-16 code unit.
    lowered = data.lower()
    names = [
        name
        for name in NETWORK_NAMES
        if name.encode("ascii") in lowered or name.encode("utf-16-le") in lowered
    ]
    names += [
        name
        for name, clsid in NETWORK_CLASSES.items()
        if uuid.UUID(clsid).bytes_le in data
        or clsid.encode("ascii") in lowered
        or clsid.encode("utf-16-le") in lowered
    ]
    names += sorted({match.decode("ascii") for match in NETWORK_FUNCTIONS.findall(data)})
    return sorted(names)


def self_test():
    assert network_names(b"MZ\0kernel32.dll\0LoadLibraryA\0") == []
    assert network_names(b"\0WS2_32.dll\0") == ["ws2_32"]
    assert network_names("x\0WinHttp.dll\0".encode("utf-16-le")) == ["winhttp"]
    assert network_names("MSXML2.XMLHTTP".encode("utf-16-le")) == ["msxml", "xmlhttp"]
    assert network_names(b"w\0s\0") == []
    http = "Windows.Web.Http.HttpClient".encode("utf-16-le")
    assert network_names(http) == ["windows.web."]
    # CLSID_WinHttpRequest as the compiler lays it out: Data1 to Data3
    # little-endian, Data4 as it is written.
    clsid = bytes.fromhex("f4c28720ef2c5349a8ab66779b670495")
    assert network_names(b"\x10" + clsid + b"\0") == ["WinHttpRequest"]
    assert network_names(bytes.fromhex("2087c2f42cef4953a8ab66779b670495")) == []
    # What the import tables do not show, in each width and spelling.
    missed = {
        b"\0shell32.dll\0ShellExecuteW\0": ["ShellExecuteW"],
        "httpapi.dll".encode("utf-16-le"): ["httpapi"],
        b"\0MPR.DLL\0": ["mpr.dll"],
        "Msxml2.DOMDocument.6.0".encode("utf-16-le"): ["msxml"],
        b"Microsoft.XMLDOM": ["xmldom"],
        b"CDO.Message": ["cdo.message"],
        "Windows.Web.Syndication.SyndicationClient".encode("utf-16-le"): ["windows.web."],
        "Windows.System.Launcher".encode("utf-16-le"): ["windows.system.launcher"],
        b"{2087C2F4-2CEF-4953-A8AB-66779B670495}": ["WinHttpRequest"],
        "{88d96a0a-f192-11d4-a65f-0040963251e5}".encode("utf-16-le"): ["XMLHTTP60"],
        bytes.fromhex("0a6ad98892f1d411a65f0040963251e5"): ["XMLHTTP60"],
        b"\0RegConnectRegistryW\0": ["RegConnectRegistryW"],
        b"\x12\0CoCreateInstanceEx\0": ["CoCreateInstanceEx"],
        b"CoGetObject\0": ["CoGetObject"],
        b"curl.exe -o": ["curl.exe"],
    }
    for data, expected in missed.items():
        assert network_names(data) == expected, (data, network_names(data))
    # A program under another name is still looked at.
    import tempfile

    with tempfile.TemporaryDirectory() as directory:
        for name, content in (("a.cpl", b"MZ\0\0"), ("b", b"MZ"), ("c.txt", b"text"), ("d.dll", b"")):
            with open(os.path.join(directory, name), "wb") as file:
                file.write(content)
        found = sorted(os.path.basename(path) for path in find([directory]))
        assert found == ["a.cpl", "b", "d.dll"], found
    # Whole names only: neither of these is a function of the list.
    assert network_names(b"\0CoGetObjectContext\0CoCreateInstance\0") == []
    assert network_names(b"improve") == []
    print("self-test: the network names are found in both widths, and the class ids and functions")
    self_test_hardening()
    self_test_imports()
    self_test_objects()


def build_image(machine=0x8664, bits=None, cet=EX_CET_COMPAT, guard=GUARD_CF_INSTRUMENTED,
                dependent=SEARCH_SYSTEM32, stripped=False, config_size=None):
    """A small PE image with the headers the hardening check reads: one
    section holding a debug directory (with an entry of type 20 unless
    `cet` is None) and a load configuration."""
    plus = machine != 0x014C
    if bits is None:
        bits = DYNAMIC_BASE | NX_COMPAT | GUARD_CF | (HIGH_ENTROPY_VA if plus else 0)
    optional_size = 240 if plus else 224
    image = bytearray(0x400)
    image[0:2] = b"MZ"
    struct.pack_into("<I", image, 0x3C, 0x40)
    image[0x40:0x44] = b"PE\0\0"
    struct.pack_into("<HHIIIHH", image, 0x44, machine, 1, 0, 0, 0, optional_size,
                     0x2022 | (RELOCS_STRIPPED if stripped else 0))
    optional = 0x58
    struct.pack_into("<H", image, optional, 0x20B if plus else 0x10B)
    struct.pack_into("<H", image, optional + 70, bits)
    directories = optional + (112 if plus else 96)
    struct.pack_into("<I", image, directories - 4, 16)
    section = optional + optional_size
    image[section : section + 8] = b".rdata\0\0"
    struct.pack_into("<IIII", image, section + 8, 0x200, 0x1000, 0x200, 0x200)
    # The debug directory at 0x1000, its data at 0x1020; the load
    # configuration at 0x1040.
    if cet is not None:
        struct.pack_into("<II", image, directories + 8 * 6, 0x1000, 28)
        struct.pack_into("<IIHHIIII", image, 0x200, 0, 0, 0, 0,
                         DEBUG_TYPE_EX_DLLCHARACTERISTICS, 4, 0x1020, 0x220)
        struct.pack_into("<I", image, 0x220, cet)
    size = config_size if config_size is not None else (0x94 if plus else 0x5C)
    struct.pack_into("<II", image, directories + 8 * 10, 0x1040, size)
    struct.pack_into("<I", image, 0x240, size)
    dependent_at, guard_at = (0x4E, 0x90) if plus else (0x36, 0x58)
    struct.pack_into("<H", image, 0x240 + dependent_at, dependent)
    struct.pack_into("<I", image, 0x240 + guard_at, guard)
    return bytes(image)


def self_test_hardening():
    for machine in (0x8664, 0x014C, 0xAA64):
        missing, has = hardening(build_image(machine))
        assert missing == [], (machine, missing)
        assert "CFG" in has and ("CET" in has) == (machine != 0xAA64), (machine, has)
        # ARM64 needs no shadow stack mark, and has none to give.
        assert hardening(build_image(machine, cet=None))[0] == (
            [] if machine == 0xAA64 else ["not marked compatible with shadow stacks (/CETCOMPAT)"]
        ), machine
    full = DYNAMIC_BASE | NX_COMPAT | GUARD_CF | HIGH_ENTROPY_VA
    # Each missing piece is found, and only that one.
    cases = {
        "DYNAMIC_BASE": {"bits": full & ~DYNAMIC_BASE},
        "with relocations": {"stripped": True},
        "HIGH_ENTROPY_VA": {"bits": full & ~HIGH_ENTROPY_VA},
        "NX_COMPAT": {"bits": full & ~NX_COMPAT},
        "GUARD_CF": {"bits": full & ~GUARD_CF},
        "instrumented": {"guard": 0},
        "/CETCOMPAT": {"cet": 0},
        "DependentLoadFlags 0x0": {"dependent": 0},
        # A load configuration too short to have the fields.
        "DependentLoadFlags 0x0,": {"config_size": 0x40},
    }
    for word, change in cases.items():
        missing = hardening(build_image(0x8664, **change))[0]
        expected = 2 if word == "DependentLoadFlags 0x0," else 1
        assert len(missing) == expected and word.rstrip(",") in " ".join(missing), (word, missing)
    # A 32-bit file has no high-entropy addresses to ask for.
    assert hardening(build_image(0x014C, bits=DYNAMIC_BASE | NX_COMPAT | GUARD_CF))[0] == []
    print("self-test: each missing piece of the hardening is found, for x64, x86 and ARM64")


def with_imports(image, ordinary, delayed=(), first_thunk=False):
    """`image` (of `build_image`) with a second section that holds import
    tables: `ordinary` and `delayed` are lists of (DLL, [functions]), a
    function being its name or a number. `first_thunk`: without the table at
    +0, as some linkers leave it."""
    machine = struct.unpack_from("<H", image, 0x44)[0]
    plus = machine != 0x014C
    image = bytearray(image)
    base, raw = 0x2000, len(image)
    section = bytearray()

    def add(data):
        at = base + len(section)
        section.extend(data + bytes(-len(data) % 8))
        return at

    def table(functions):
        entries = [
            function | 1 << (63 if plus else 31)
            if isinstance(function, int)
            else add(b"\0\0" + function.encode() + b"\0")
            for function in functions
        ]
        return add(struct.pack(f"<{len(entries) + 1}{'Q' if plus else 'I'}", *entries, 0))

    entries = b""
    for name, functions in ordinary:
        names, addresses = table(functions), table(functions)
        entries += struct.pack(
            "<5I", 0 if first_thunk else names, 0, 0, add(name.encode() + b"\0"), addresses
        )
    delay_entries = b""
    for name, functions in delayed:
        delay_entries += struct.pack(
            "<8I", 1, add(name.encode() + b"\0"), 0, 0, table(functions), 0, 0, 0
        )
    directories = 0x58 + (112 if plus else 96)
    if entries:
        struct.pack_into("<II", image, directories + 8, add(entries + bytes(20)), len(entries))
    if delay_entries:
        at = add(delay_entries + bytes(32))
        struct.pack_into("<II", image, directories + 8 * 13, at, len(delay_entries))
    struct.pack_into("<H", image, 0x46, 2)
    header = 0x58 + (240 if plus else 224) + 40
    image[header : header + 8] = b".idata\0\0"
    struct.pack_into("<IIII", image, header + 8, len(section), base, len(section), raw)
    return bytes(image + section)


def self_test_imports():
    keep = ("CRYPT32.dll", ["CryptProtectData", "CryptUnprotectData"])
    fetch = ("crypt32.dll", ["CertGetCertificateChain"])
    for machine in (0x8664, 0x014C, 0xAA64):
        for first_thunk in (False, True):
            image = with_imports(build_image(machine), [keep, ("a.dll", ["F", 7])], [fetch], first_thunk)
            found = imports(image)
            assert found == (MACHINES[machine], [keep, ("a.dll", ["F", "#7"]), fetch]), found
        assert imports(build_image(machine)) == (MACHINES[machine], [])

    import contextlib
    import io
    import tempfile

    def problems(name, ordinary, delayed=()):
        with tempfile.TemporaryDirectory() as directory:
            path = os.path.join(directory, name)
            with open(path, "wb") as file:
                file.write(with_imports(build_image(), ordinary, delayed))
            with contextlib.redirect_stdout(io.StringIO()) as printed:
                failed = main([path])
        lines = [line for line in printed.getvalue().splitlines() if line.startswith("  error: ")]
        assert failed == (1 if lines else 0), printed.getvalue()
        return lines

    random = ("bcrypt.dll", ["BCryptGenRandom"])
    # The host's: the two functions, and nothing else of that DLL, in
    # either table, by name or by number.
    assert problems("tsubame-host.exe", [random, keep]) == []
    for extra in (fetch, ("Crypt32.dll", ["CryptProtectData", 7])):
        for tables in (([random, keep, extra],), ([random, keep], [extra])):
            lines = problems("tsubame-host.exe", *tables)
            assert len(lines) == 1 and "CryptUnprotectData only" in lines[0], lines
    # The updater checks signers with it, and no other file may use either.
    assert problems("tsubame-update.exe", [random, keep, fetch]) == []
    for name in ("tsubame_tsf.dll", "tsubame-settings.exe", "tsubame-infer.exe"):
        lines = problems(name, [random, keep])
        assert len(lines) == 2 and all("not on the list" in line for line in lines), lines
    print("self-test: the imported functions are read, and crypt32's are held to the host's two")


def build_object(feat, bigobj=False, auxiliary=True):
    """A COFF object with a symbol before @feat.00 (with an auxiliary record
    after it, which the scan must skip), then @feat.00 = `feat` (none if
    None)."""
    record = 20 if bigobj else 18
    symbols = []
    name = b".text\0\0\0"
    if bigobj:
        symbols.append(name + struct.pack("<IiHBB", 0, 1, 0, 3, 1 if auxiliary else 0))
    else:
        symbols.append(name + struct.pack("<IhHBB", 0, 1, 0, 3, 1 if auxiliary else 0))
    if auxiliary:
        # Made to look like @feat.00, which the scan must not take for it.
        symbols.append(b"@feat.00" + b"\xff" * (record - 8))
    if feat is not None:
        if bigobj:
            symbols.append(b"@feat.00" + struct.pack("<IiHBB", feat, -1, 0, 3, 0))
        else:
            symbols.append(b"@feat.00" + struct.pack("<IhHBB", feat, -1, 0, 3, 0))
    if bigobj:
        header = struct.pack("<HHHHI16sIIIIIII", 0, 0xFFFF, 2, 0x8664, 0, BIGOBJ_CLASS,
                             0, 0, 0, 0, 0, 56, len(symbols))
    else:
        header = struct.pack("<HHIIIHH", 0x8664, 0, 0, 20, len(symbols), 0, 0)
    return header + b"".join(symbols) + struct.pack("<I", 4)


def build_library(members):
    """An ar archive as Microsoft's librarian writes it: two symbol tables,
    the long names, then the objects."""

    def member(name, body):
        header = name.ljust(16) + b"0".ljust(12) + b"".ljust(6) + b"".ljust(6) + b"0".ljust(8)
        header += str(len(body)).encode().ljust(10) + b"`\n"
        return header + body + (b"\n" if len(body) & 1 else b"")

    long_names = b"".join(name.encode() + b"\0" for name, _ in members)
    out = b"!<arch>\n" + member(b"/", b"\0" * 4) + member(b"/", b"\0" * 9) + member(b"//", long_names)
    offset = 0
    for name, body in members:
        out += member(f"/{offset}".encode(), body)
        offset += len(name) + 1
    return out


def self_test_objects():
    guarded = FEAT_GUARD_CF | 0x10 | 0x1
    for bigobj in (False, True):
        assert object_features(build_object(guarded, bigobj)) == guarded
        assert object_features(build_object(0x10, bigobj)) == 0x10
        assert object_features(build_object(None, bigobj)) is None
        assert object_features(build_object(guarded, bigobj, auxiliary=False)) == guarded
    import tempfile

    with tempfile.TemporaryDirectory() as directory:
        good = os.path.join(directory, "good.lib")
        bad = os.path.join(directory, "sub", "bad.lib")
        os.makedirs(os.path.dirname(bad))
        with open(good, "wb") as file:
            file.write(build_library([("a.obj", build_object(guarded)), ("b.obj", build_object(guarded, True))]))
        with open(bad, "wb") as file:
            file.write(build_library([
                ("ggml.c.obj", build_object(guarded)),
                ("ggml-cpu.cpp.obj", build_object(0x10, True)),
                ("asm.obj", build_object(None)),
            ]))
        names = [name for name, _ in library_members(open(bad, "rb").read())]
        assert names == ["ggml.c.obj", "ggml-cpu.cpp.obj", "asm.obj"], names
        import contextlib
        import io

        with contextlib.redirect_stdout(io.StringIO()) as printed:
            assert guarded_objects([good]) == 0
            assert guarded_objects([directory]) == 2
        assert "ggml-cpu.cpp.obj (@feat.00 0x10)" in printed.getvalue(), printed.getvalue()
        assert "asm.obj was not" in printed.getvalue(), printed.getvalue()
    print("self-test: objects compiled without /guard:cf are found in a library, /bigobj ones too")


def starts_as_program(path):
    """Whether the file starts as a Windows program does, whatever its name
    (a DLL can be loaded under any name: .cpl, .ocx, none)."""
    try:
        with open(path, "rb") as file:
            return file.read(2) == b"MZ"
    except OSError:
        return True  # reported when it is read


def find(paths):
    for path in paths:
        if os.path.isdir(path):
            for directory, _, files in sorted(os.walk(path)):
                for name in sorted(files):
                    full = os.path.join(directory, name)
                    if name.lower().endswith((".dll", ".exe")) or starts_as_program(full):
                        yield full
        else:
            yield path


OPTIONS = ("--forbid-only", "--hardening", "--self-test", "--guarded-objects")


def main(arguments):
    forbid_only = "--forbid-only" in arguments
    # The hardening is checked in the full check, and with --forbid-only
    # when asked for.
    check_hardening = not forbid_only or "--hardening" in arguments
    if "--self-test" in arguments:
        self_test()
    paths = [a for a in arguments if a not in OPTIONS]
    if "--self-test" in arguments and not paths:
        return 0
    if (
        not paths
        or any(a.startswith("-") for a in paths)
        or ("--hardening" in arguments and not forbid_only)
        or ("--guarded-objects" in arguments and (forbid_only or "--hardening" in arguments))
    ):
        print(__doc__.strip(), file=sys.stderr)
        return 2
    if "--guarded-objects" in arguments:
        failed = guarded_objects(paths)
        if failed:
            print(f"error: {failed} problem(s)")
            return 1
        print("ok: every object in the libraries was compiled with /guard:cf")
        return 0
    checked = 0
    failed = 0
    for path in find(paths):
        checked += 1
        try:
            with open(path, "rb") as file:
                data = file.read()
            machine, found = imports(data)
            missing, has = hardening(data) if check_hardening else ([], "")
        except (OSError, NotPe) as error:
            print(f"{path}: cannot be read as a Windows program: {error}")
            failed += 1
            continue
        # Windows compares the DLLs' names without regard to case.
        file_name = os.path.basename(path).lower()
        functions = {}
        for name, used in found:
            functions.setdefault(name.lower(), set()).update(used)
        unique = sorted(functions)
        print(f"{path} ({machine}): {' '.join(unique) or '(no imports)'}")
        if check_hardening:
            print(f"  hardened: {has or 'nothing'}")
            for reason in missing:
                print(f"  error: {reason} (see .cargo/config.toml)")
                failed += 1
        for name in unique:
            if FORBIDDEN.match(name):
                print(
                    f"  error: imports {name}: the C runtime is not linked statically "
                    "(see .cargo/config.toml)"
                )
                failed += 1
            elif (
                not forbid_only
                and name not in ALLOWED
                and file_name not in ALLOWED_FOR.get(name, ())
            ):
                print(
                    f"  error: imports {name}, which is not on the list of Windows DLLs "
                    "(for this file) in scripts/check-pe-imports.py"
                )
                failed += 1
            only = ONLY_FUNCTIONS.get((file_name, name))
            others = [] if forbid_only or only is None else sorted(functions[name] - only)
            if others:
                print(
                    f"  error: imports {', '.join(others)} from {name}, of which this file may "
                    f"use {', '.join(sorted(only))} only (ONLY_FUNCTIONS in "
                    "scripts/check-pe-imports.py)"
                )
                failed += 1
        if not forbid_only:
            for name in network_names(data):
                if file_name in NETWORK_ALLOWED_FOR.get(name, ()):
                    continue
                print(
                    f"  error: contains the name {name!r}: networking, which no program "
                    "of tsubame but the updater, with WinHTTP, may use (see NETWORK_NAMES, "
                    "NETWORK_CLASSES, NETWORK_FUNCTIONS and NETWORK_ALLOWED_FOR in "
                    "scripts/check-pe-imports.py)"
                )
                failed += 1
    if checked == 0:
        print("error: no .dll or .exe found")
        return 1
    if failed:
        print(f"error: {failed} problem(s) in {checked} file(s)")
        return 1
    hardened = (
        ", each with ASLR, DEP, Control Flow Guard, shadow stack compatibility (x86, x64) "
        "and imports from System32 only"
        if check_hardening
        else ""
    )
    if forbid_only:
        print(f"ok: {checked} file(s) import no C or C++ runtime DLL{hardened}")
    else:
        print(
            f"ok: {checked} file(s) import only what Windows itself has, "
            f"and name no networking DLL, HTTP object or network class but the updater's WinHTTP{hardened}"
        )
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
