#!/usr/bin/env python3
"""Assembles the software bill of materials of a release, for Windows or
macOS.

    release-sbom.py --version <a.b.c> --output <file.cdx.json>
                    --installer <tsubame.msi or tsubame.pkg>
                    --sbom-tool <cargo-cyclonedx version> <its crate's SHA-256>
                    [--platform windows|macos] [--xcode <version>]
                    [--postal-edition <edition>] <crate SBOM>...

The crate SBOMs are what `cargo cyclonedx` writes for the crates whose
programs are in the package (their Rust dependencies, with licences and
checksums from Cargo.lock). This adds what Cargo does not know about, from
the files that pin it in this repository:

- llama.cpp, compiled into the inference program
  (crates/tsubame-infer/llama.cpp.lock: commit and the archive's SHA-256);
- the language model in the installer (crates/tsubame-neural/models.lock:
  revision, size, SHA-256);
- the dictionary's sources: Mozc's dictionary data (scripts/fetch-data.sh:
  commit), Japan Post's postal codes (the edition the build used), and the
  lists of names (scripts/fetch-data.sh: date or commit, SHA-256);
- the tools that built the installer (on Windows WiX Toolset, pinned in
  scripts/build-installer.ps1; on macOS the runner's Xcode, by version)
  and this SBOM (cargo-cyclonedx).

The result is one CycloneDX 1.5 document whose subject is the installer,
with its SHA-256. For macOS that is the unsigned installer package the
release workflow built; the signed one is made from it (docs/release.md).
Standard library only.
"""

import argparse
import datetime
import hashlib
import json
import os
import re
import sys
import uuid

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def read(relative):
    with open(os.path.join(ROOT, relative), encoding="utf-8") as f:
        return f.read()


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def lock_value(text, key):
    match = re.search(rf"^{re.escape(key)}\s*=\s*(\S+)", text, re.M)
    if not match:
        sys.exit(f"error: no {key} in the lock file")
    return match.group(1)


# Where the inference program and the model are, in what is installed.
PLACES = {
    "windows": {"infer": "tsubame-infer.exe", "model": "models\\{}.gguf"},
    "macos": {
        "infer": "Contents/XPCServices/io.github.tattsun.tsubame.infer.xpc/Contents/MacOS/tsubame-infer",
        "model": "Contents/Resources/models/{}.gguf",
    },
}


def extra_components(postal_edition, platform="windows"):
    places = PLACES[platform]
    llama = read("crates/tsubame-infer/llama.cpp.lock")
    commit = lock_value(llama, "commit")
    components = [
        {
            "type": "library",
            "bom-ref": f"pkg:github/ggml-org/llama.cpp@{commit}",
            "name": "llama.cpp",
            "version": lock_value(llama, "tag"),
            "purl": f"pkg:github/ggml-org/llama.cpp@{commit}",
            "licenses": [{"license": {"id": "MIT"}}],
            "hashes": [{"alg": "SHA-256", "content": lock_value(llama, "archive_sha256")}],
            "description": f"Compiled from source into {places['infer']}; the hash is of the "
            "source archive (see crates/tsubame-infer/llama.cpp.lock)",
        }
    ]
    for line in read("crates/tsubame-neural/models.lock").splitlines():
        fields = line.split()
        if not fields or fields[0].startswith("#") or len(fields) != 5:
            continue
        name, _prompt, size, digest, url = fields
        match = re.match(r"https://huggingface\.co/([^/]+)/([^/]+)/resolve/([0-9a-f]+)/", url)
        purl = f"pkg:huggingface/{match.group(1)}/{match.group(2)}@{match.group(3)}" if match else None
        component = {
            "type": "machine-learning-model",
            "bom-ref": purl or name,
            "name": name,
            "licenses": [{"license": {"id": "CC-BY-SA-4.0"}}],
            "hashes": [{"alg": "SHA-256", "content": digest}],
            "externalReferences": [{"type": "distribution", "url": url}],
            "description": f"The neural lane's model, {size} bytes, installed as "
            + places["model"].format(name),
        }
        if purl:
            component["purl"] = purl
        components.append(component)
        break
    mozc = re.search(r"^MOZC_COMMIT=([0-9a-f]+)", read("scripts/fetch-data.sh"), re.M).group(1)
    components.append(
        {
            "type": "data",
            "bom-ref": f"pkg:github/google/mozc@{mozc}#src/data/dictionary_oss",
            "name": "Mozc dictionary data",
            "version": mozc,
            "licenses": [
                {"license": {"name": "Mozc's BSD 3-clause licence and the IPAdic licence; "
                             "see THIRD_PARTY_NOTICES"}}
            ],
            "description": "Compiled into tsubame.dic (files and checksums in scripts/fetch-data.sh; "
            "notices in THIRD_PARTY_NOTICES)",
        }
    )
    components.append(
        {
            "type": "data",
            "bom-ref": "japan-post-postal-codes",
            "name": "Japan Post postal code data (utf_ken_all.csv)",
            "version": postal_edition,
            "description": "Compiled into tsubame.dic; see THIRD_PARTY_NOTICES",
        }
    )
    return components + names_components(read("scripts/fetch-data.sh"))


def names_components(script):
    """The lists of names compiled into tsubame.dic, as `script`,
    scripts/fetch-data.sh, pins them."""
    def pinned(pattern):
        match = re.search(pattern, script, re.M)
        if not match:
            sys.exit(f"error: scripts/fetch-data.sh does not pin {pattern}")
        return match.group(1)

    table = pinned(r"^WIKIDATA_NAMES=(\S+)")
    date = table.removeprefix("wikidata-names-")
    note = "Names compiled into tsubame.dic; see THIRD_PARTY_NOTICES"
    components = [
        {
            "type": "data",
            "bom-ref": f"wikidata-names@{date}",
            "name": "Names from Wikidata",
            "version": date,
            "licenses": [{"license": {"id": "CC0-1.0"}}],
            "hashes": [{"alg": "SHA-256", "content": pinned(r"^WIKIDATA_NAMES_SHA256=([0-9a-f]{64})")}],
            "externalReferences": [{
                "type": "distribution",
                "url": "https://github.com/tattsun/tsubame/releases/download/"
                f"data-names-{date}/{table}.tar.bz2",
            }],
            "description": note,
        }
    ]
    for repository, commit, file, licence in (
        ("sayuu-fvckyou/buimei-dict", "BUIMEI_COMMIT", "buimei-dict.txt", "CC0-1.0"),
        ("kotodamaP/otaku-game-ime-dict", "OTAKU_GAME_COMMIT", "otaku-game-ime-dict.txt", "CC0-1.0"),
        ("AkioPonkotu/VTuberDictionary", "VTUBER_DICTIONARY_COMMIT", "vtuber-dictionary.tsv", "MIT"),
    ):
        version = pinned(rf"^{commit}=([0-9a-f]{{40}})")
        purl = f"pkg:github/{repository}@{version}"
        components.append(
            {
                "type": "data",
                "bom-ref": purl,
                "name": repository.split("/")[1],
                "version": version,
                "purl": purl,
                "licenses": [{"license": {"id": licence}}],
                "hashes": [{"alg": "SHA-256",
                            "content": pinned(rf'names/{re.escape(file)}" ([0-9a-f]{{64}})$')}],
                "description": note,
            }
        )
    return components


def tools(sbom_tool, platform="windows", xcode=None):
    if platform == "macos":
        if not xcode:
            sys.exit("error: --xcode is needed for macOS")
        builder = {
            "type": "application",
            "name": "Xcode",
            "version": xcode,
            "description": "The runner's Xcode: swiftc, the linker, pkgbuild and productbuild",
        }
    else:
        wix = read("scripts/build-installer.ps1")
        version = re.search(r"^\$WixVersion = '([^']+)'", wix, re.M).group(1)
        digest = re.search(r"^\$WixSha256 = '([0-9a-f]+)'", wix, re.M).group(1)
        builder = {
            "type": "application",
            "name": "WiX Toolset",
            "version": version,
            "purl": f"pkg:nuget/wix@{version}",
            "hashes": [{"alg": "SHA-256", "content": digest}],
        }
    return [
        builder,
        {
            "type": "application",
            "name": "cargo-cyclonedx",
            "version": sbom_tool[0],
            "purl": f"pkg:cargo/cargo-cyclonedx@{sbom_tool[0]}",
            "hashes": [{"alg": "SHA-256", "content": sbom_tool[1]}],
        },
    ]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--version", required=True)
    parser.add_argument("--output", required=True)
    parser.add_argument("--installer", required=True)
    parser.add_argument("--postal-edition", default="unknown")
    parser.add_argument("--platform", choices=sorted(PLACES), default="windows")
    parser.add_argument("--xcode", help="the Xcode version that built a macOS release")
    parser.add_argument(
        "--sbom-tool",
        nargs=2,
        metavar=("VERSION", "SHA256"),
        required=True,
        help="cargo-cyclonedx's version and its crate's SHA-256",
    )
    parser.add_argument("crates", nargs="+")
    args = parser.parse_args()

    components = {}
    dependencies = []
    for path in args.crates:
        with open(path, encoding="utf-8") as f:
            bom = json.load(f)
        top = bom.get("metadata", {}).get("component")
        for component in ([top] if top else []) + bom.get("components", []):
            key = component.get("purl") or component.get("bom-ref") or component["name"]
            components.setdefault(key, component)
        dependencies.extend(bom.get("dependencies", []))
    for component in extra_components(args.postal_edition, args.platform):
        components.setdefault(component["bom-ref"], component)

    # One entry per ref in the dependency graph (several crate SBOMs share
    # dependencies).
    graph = {}
    for entry in dependencies:
        graph.setdefault(entry["ref"], set()).update(entry.get("dependsOn", []))

    installer_name = os.path.basename(args.installer)
    document = {
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "serialNumber": f"urn:uuid:{uuid.uuid4()}",
        "version": 1,
        "metadata": {
            "timestamp": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
            "tools": {"components": tools(args.sbom_tool, args.platform, args.xcode)},
            "component": {
                "type": "application",
                "bom-ref": "tsubame-installer",
                "name": "tsubame",
                "version": args.version,
                "description": (
                    f"The Windows installer {installer_name}"
                    if args.platform == "windows"
                    else f"The macOS installer package {installer_name}, unsigned, from which "
                    "the signed and notarized package is made"
                ),
                "licenses": [{"expression": "MIT OR Apache-2.0"}],
                "hashes": [{"alg": "SHA-256", "content": sha256(args.installer)}],
            },
        },
        "components": sorted(components.values(), key=lambda c: (c.get("type", ""), c["name"])),
        "dependencies": [
            {"ref": ref, "dependsOn": sorted(depends)} for ref, depends in sorted(graph.items())
        ],
    }
    with open(args.output, "w", encoding="utf-8", newline="\n") as f:
        json.dump(document, f, indent=2, ensure_ascii=False)
        f.write("\n")
    print(f"{args.output}: {len(components)} components")
    return 0


if __name__ == "__main__":
    sys.exit(main())
