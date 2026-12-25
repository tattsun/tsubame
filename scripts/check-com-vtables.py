#!/usr/bin/env python3
"""Compares the hand-written COM declarations of crates/tsubame-tsf/src/com.rs
(the text service), crates/tsubame-settings/src/bin/check/uia.rs and
crates/tsubame-tsf/src/bin/probe/uia.rs (UI Automation, for the settings
program's CI checker and the text service's probe) with Microsoft's
`windows` crate, which is generated from the Windows SDK's metadata.

tsubame does not depend on the `windows` crate (see the note in com.rs); it
is used here as a reference only, read as text. For every interface declared
with `interface!` this checks

  * the interface identifier,
  * the names of all methods and their order, flattened over base
    interfaces (the order is the layout of the vtable),
  * for the methods that are declared with a signature (not `skip`): the
    number of parameters, the ABI type of each, and the return type.

Usage:
    check-com-vtables.py <directory of the unpacked windows crate>

The directory is the one that contains `src/Windows/Win32`. CI downloads the
crate file from crates.io, verifies its checksum, and unpacks it
(scripts/ci-com-declarations.sh); locally, any copy in the cargo registry
will do:  ~/.cargo/registry/src/*/windows-0.101.0

Exit status 0 if everything matches, 1 otherwise.
"""

import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
CRATES = os.path.join(HERE, "..", "crates")
# The files with declarations, and how many interfaces each has at least
# (fewer means the parser no longer understands the file).
OURS = [
    (os.path.join(CRATES, "tsubame-tsf", "src", "com.rs"), 30),
    (os.path.join(CRATES, "tsubame-settings", "src", "bin", "check", "uia.rs"), 4),
    (os.path.join(CRATES, "tsubame-tsf", "src", "bin", "probe", "uia.rs"), 6),
]

# Files of the reference that declare the interfaces tsubame uses.
REFERENCE_FILES = ["UI/TextServices/mod.rs", "System/Com/mod.rs", "UI/Accessibility/mod.rs"]

# Names that are other spellings of the same ABI type. Handles and strings
# are pointers; the framework's small typedefs are integers. The reference
# wraps some of them in single-field structs, which are passed like the
# field.
ALIASES = {
    "HWND": "*void",
    "HKL": "*void",
    "BSTR": "*void",
    "HICON": "*void",
    "TfLBIClick": "i32",
    "PCWSTR": "*u16",
    "PWSTR": "*u16",
    "BOOL": "i32",
    "HRESULT": "i32",
    "TfAnchor": "i32",
    "TfLayoutCode": "i32",
    "TfActiveSelEnd": "i32",
    "InputScope": "i32",
    "TF_CONTEXT_EDIT_CONTEXT_FLAGS": "u32",
    "INSERT_TEXT_AT_SELECTION_FLAGS": "u32",
    "TEXT_STORE_LOCK_FLAGS": "u32",
    "TEXT_STORE_TEXT_CHANGE_FLAGS": "u32",
    "TfClientId": "u32",
    "TfEditCookie": "u32",
    "TfGuidAtom": "u32",
    "WPARAM": "usize",
    "LPARAM": "isize",
    "c_void": "void",
    "TF_STATUS": "TS_STATUS",
    "UIA_HWND": "*void",
}


def normalize(text):
    """A canonical spelling of a parameter type: paths and the difference
    between `*const` and `*mut` are dropped, aliases resolved."""
    text = text.strip()
    pointers = 0
    while True:
        match = re.match(r"\*(?:mut|const)\s+(.*)", text)
        if not match:
            break
        pointers += 1
        text = match.group(1).strip()
    name = text.split("::")[-1]
    name = ALIASES.get(name, name)
    return "*" * pointers + name


def split_arguments(text):
    """Splits a parameter list at top-level commas."""
    parts, depth, current = [], 0, ""
    for char in text:
        if char in "(<[":
            depth += 1
        elif char in ")>]":
            depth -= 1
        if char == "," and depth == 0:
            parts.append(current)
            current = ""
        else:
            current += char
    if current.strip():
        parts.append(current)
    return [part.strip() for part in parts]


def read_ours(path):
    """{name: (iid, [(method, None | ([types], return))])}"""
    text = open(path, encoding="utf-8").read()
    interfaces = {}
    pattern = re.compile(
        # No method is declared without a return type, so the first `);`
        # is the end of the invocation.
        r"^interface!\(\s*(?:///[^\n]*\n\s*)*(\w+),\s*(\w+),\s*(0x[0-9a-f_]+);(.*?)\);",
        re.S | re.M,
    )
    for match in pattern.finditer(text):
        name, _vtbl, iid, body = match.groups()
        methods = []
        for statement in body.split(";"):
            statement = " ".join(statement.split())
            if not statement:
                continue
            skip = re.fullmatch(r"skip (\w+)", statement)
            if skip:
                methods.append((skip.group(1), None))
                continue
            function = re.fullmatch(r"fn (\w+)\((.*)\) -> (.+)", statement)
            if not function:
                raise SystemExit(f"{name}: cannot parse `{statement}`")
            types = [
                normalize(argument.split(":", 1)[1])
                for argument in split_arguments(function.group(2))
            ]
            methods.append((function.group(1), (types, normalize(function.group(3)))))
        interfaces[name] = (iid.replace("_", "").lower(), methods)
    return interfaces


def read_reference(root):
    """({name: iid}, {name: (base, [(method, None | ([types], return))])})"""
    text = ""
    for relative in REFERENCE_FILES:
        path = os.path.join(root, "src", "Windows", "Win32", relative)
        text += open(path, encoding="utf-8").read() + "\n"
    iids = {
        match.group(1): match.group(2).replace("_", "").lower()
        for match in re.finditer(r"define_interface!\((\w+), \w+, (0x[0-9a-f_]+)\)", text)
    }
    vtables = {}
    for match in re.finditer(r"pub struct (\w+)_Vtbl \{\n(.*?)\n\}", text, re.S):
        name, body = match.groups()
        base, slots = None, []
        lines = body.split("\n")
        index = 0
        while index < len(lines):
            line = lines[index].strip()
            index += 1
            if line.startswith("#[cfg(not("):
                # The placeholder used when a cargo feature is off; the
                # real declaration precedes it.
                index += 1
                continue
            if line.startswith("#[cfg("):
                continue
            found = re.match(r"pub base__: (.+),", line)
            if found:
                base = found.group(1).split("::")[-1].replace("_Vtbl", "")
                continue
            found = re.match(
                r"(?:pub )?(\w+): unsafe extern \"system\" fn\((.*)\)(?: -> (.+))?,$", line
            )
            if found:
                arguments = split_arguments(found.group(2))[1:]  # without `this`
                slots.append(
                    (
                        found.group(1),
                        ([normalize(a) for a in arguments], normalize(found.group(3) or "()")),
                    )
                )
                continue
            found = re.match(r"(?:pub )?(\w+): usize,", line)
            if found:
                slots.append((found.group(1), None))
        vtables[name] = (base, slots)
    return iids, vtables


def flatten(vtables, name):
    if name == "IUnknown":
        return []
    base, slots = vtables[name]
    return (flatten(vtables, base) if base else []) + slots


def main():
    if len(sys.argv) != 2:
        raise SystemExit(__doc__)
    ours = {}
    for path, least in OURS:
        found = read_ours(path)
        if len(found) < least:
            raise SystemExit(
                f"only {len(found)} interfaces found in {os.path.basename(path)}: "
                "the parser is out of date"
            )
        ours.update(found)
    iids, vtables = read_reference(sys.argv[1])
    problems = []
    checked_methods = 0
    for name, (iid, methods) in sorted(ours.items()):
        if name == "IUnknown":
            continue
        if name not in vtables or name not in iids:
            problems.append(f"{name}: not found in the reference")
            continue
        if iids[name] != iid:
            problems.append(f"{name}: identifier {iid}, reference has {iids[name]}")
        reference = flatten(vtables, name)
        if [m for m, _ in methods] != [m for m, _ in reference]:
            problems.append(
                f"{name}: methods {[m for m, _ in methods]},\n"
                f"    reference has {[m for m, _ in reference]}"
            )
            continue
        for (method, signature), (_, expected) in zip(methods, reference):
            if signature is None:
                continue
            checked_methods += 1
            if expected is None:
                problems.append(f"{name}::{method}: no signature in the reference to compare with")
            elif signature != expected:
                problems.append(
                    f"{name}::{method}: declared {signature},\n    reference has {expected}"
                )
    for problem in problems:
        print("MISMATCH", problem)
    print(
        f"{len(ours) - 1} interfaces, "
        f"{sum(len(m) for _, m in ours.values())} vtable slots, "
        f"{checked_methods} signatures compared: "
        + ("all match" if not problems else f"{len(problems)} problem(s)")
    )
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
