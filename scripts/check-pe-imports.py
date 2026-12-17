#!/usr/bin/env python3
"""Fails if a Windows program file needs a DLL that Windows itself lacks.

    check-pe-imports.py [--forbid-only] [--self-test] <file or directory>...

Reads the import tables (ordinary and delay-loaded) of every file given, or
found under a directory given that is named `.dll` or `.exe` or starts as a
Windows program does (`MZ`), and compares the names of the DLLs they ask
for with the list below. Run by CI on the staged Windows
package, so that what is checked is what a tester installs.

Why: a build machine has the Visual C++ runtime DLLs (VCRUNTIME140.dll and
friends), a freshly installed Windows does not, and a program that imports
one cannot be loaded there. Nothing run on the build machine notices. See
"The C runtime" in docs/windows-frontend.md.

`--forbid-only` checks only for the runtime DLLs named in FORBIDDEN: for
programs that are not in the package and may use more of Windows than the
list allows.

Without it, the check also looks through each file's bytes for the names
in NETWORK_NAMES (Windows' networking DLLs, its HTTP and XML COM objects,
the Windows Runtime's network namespaces, and programs that download), as
text of either width and any case; for the class ids in NETWORK_CLASSES, in
memory or as text; and for the functions in NETWORK_FUNCTIONS, functions
of DLLs on the list that reach other machines: a program can load a DLL by
name at run time (LoadLibrary, GetProcAddress) or create a COM object
through ole32 without importing anything, and the import tables alone
would not show it. It is a tripwire, not a proof: a name put together at
run time, a class that is not on the list, or a file path that names a
share on another machine, passes it.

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
    "bcrypt.dll": {"tsubame-update.exe"},
    # The settings program's Updates page names the programs that still
    # have an older text service loaded after an update: Windows' Restart
    # Manager says which processes use the files the update set aside, and
    # each program file's version information gives its name
    # (crates/tsubame-settings/src/win/older.rs).
    "rstrtmgr.dll": {"tsubame-settings.exe"},
    "version.dll": {"tsubame-settings.exe"},
    "crypt32.dll": {"tsubame-update.exe"},
    "winhttp.dll": {"tsubame-update.exe"},
    "wintrust.dll": {"tsubame-update.exe"},
}

# Names that no program of the package has a reason to contain: the DLLs
# Windows makes network connections with, the COM objects that send HTTP
# requests, and the Windows Runtime's network namespaces (a runtime class
# is created by its name, through combase, which is allowed). Base names,
# compared without case, so that "WS2_32.dll", "ws2_32" and L"Ws2_32.DLL"
# all count.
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
    # Added by the second security review: more DLLs that talk to other
    # machines (or load what does), by name at run time.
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
# CLSID, without naming anything. Not every such class: the two that
# Windows itself offers for it.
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


def imports(data):
    """(machine, [DLL names]) of a PE image."""

    def u16(offset):
        return struct.unpack_from("<H", data, offset)[0]

    def u32(offset):
        return struct.unpack_from("<I", data, offset)[0]

    try:
        if data[:2] != b"MZ":
            raise NotPe("no MZ header")
        pe = u32(0x3C)
        if data[pe : pe + 4] != b"PE\0\0":
            raise NotPe("no PE header")
        machine = u16(pe + 4)
        section_count = u16(pe + 6)
        optional = pe + 24
        magic = u16(optional)
        if magic == 0x10B:  # PE32
            directories = optional + 96
        elif magic == 0x20B:  # PE32+
            directories = optional + 112
        else:
            raise NotPe(f"unknown optional header {magic:#x}")
        directory_count = u32(directories - 4)
        sections = []
        table = optional + u16(pe + 20)
        for index in range(section_count):
            entry = table + 40 * index
            virtual_size, virtual_address, raw_size, raw_offset = struct.unpack_from(
                "<IIII", data, entry + 8
            )
            sections.append((virtual_address, max(virtual_size, raw_size), raw_offset))

        def offset_of(rva):
            for virtual_address, size, raw_offset in sections:
                if virtual_address <= rva < virtual_address + size:
                    return rva - virtual_address + raw_offset
            raise NotPe(f"address {rva:#x} is in no section")

        def name_at(rva):
            start = offset_of(rva)
            end = data.index(b"\0", start)
            return data[start:end].decode("ascii")

        def directory(index):
            if index >= directory_count:
                return 0
            return u32(directories + 8 * index)

        names = []
        # Import directory: 20-byte entries, the name's address at +12,
        # ended by an entry of zeros.
        rva = directory(1)
        if rva:
            entry = offset_of(rva)
            while any(data[entry : entry + 20]):
                names.append(name_at(u32(entry + 12)))
                entry += 20
        # Delay-load directory: 32-byte entries, the name's address at +4.
        rva = directory(13)
        if rva:
            entry = offset_of(rva)
            while any(data[entry : entry + 32]):
                names.append(name_at(u32(entry + 4)))
                entry += 32
        return MACHINES.get(machine, f"machine {machine:#x}"), names
    except (struct.error, ValueError, IndexError) as error:
        raise NotPe(f"truncated or damaged: {error}") from None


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
    # Found by the second security review: each passed before.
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


def main(arguments):
    forbid_only = "--forbid-only" in arguments
    if "--self-test" in arguments:
        self_test()
    paths = [a for a in arguments if a not in ("--forbid-only", "--self-test")]
    if "--self-test" in arguments and not paths:
        return 0
    if not paths or any(a.startswith("-") for a in paths):
        print(__doc__.strip(), file=sys.stderr)
        return 2
    checked = 0
    failed = 0
    for path in find(paths):
        checked += 1
        try:
            with open(path, "rb") as file:
                data = file.read()
            machine, names = imports(data)
        except (OSError, NotPe) as error:
            print(f"{path}: cannot be read as a Windows program: {error}")
            failed += 1
            continue
        # Windows compares these names without regard to case.
        unique = sorted({name.lower() for name in names})
        print(f"{path} ({machine}): {' '.join(unique) or '(no imports)'}")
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
                and os.path.basename(path).lower() not in ALLOWED_FOR.get(name, ())
            ):
                print(
                    f"  error: imports {name}, which is not on the list of Windows DLLs "
                    "(for this file) in scripts/check-pe-imports.py"
                )
                failed += 1
        if not forbid_only:
            for name in network_names(data):
                if os.path.basename(path).lower() in NETWORK_ALLOWED_FOR.get(name, ()):
                    continue
                print(
                    f"  error: contains the name {name!r}: networking, which no program "
                    "of tsubame may use (see NETWORK_NAMES, NETWORK_CLASSES and "
                    "NETWORK_FUNCTIONS in scripts/check-pe-imports.py)"
                )
                failed += 1
    if checked == 0:
        print("error: no .dll or .exe found")
        return 1
    if failed:
        print(f"error: {failed} problem(s) in {checked} file(s)")
        return 1
    if forbid_only:
        print(f"ok: {checked} file(s) import no C or C++ runtime DLL")
    else:
        print(
            f"ok: {checked} file(s) import only what Windows itself has, "
            "and name no networking DLL, HTTP object or network class"
        )
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
