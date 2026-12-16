"""Check the arm64 app's normal dependencies. Optional argument checks an existing APK."""

import argparse
from collections import defaultdict
from pathlib import Path
import re
import subprocess
from zipfile import ZipFile


ROOT = Path(__file__).resolve().parents[2]
TARGET = "aarch64-linux-android"


def graph(package, *extra):
    output = subprocess.check_output(
        ["cargo", "tree", "--locked", "-p", package, "--target", TARGET,
         "-e", "normal", "--prefix", "none", "--format", "{p} [{f}]", *extra],
        cwd=ROOT, text=True,
    )
    versions = defaultdict(set)
    features = defaultdict(set)
    for line in output.splitlines():
        match = re.fullmatch(r"(\S+) v(\S+) .*\[([^\]]*)\](?: \(\*\))?", line)
        if not match:
            raise ValueError(f"Unrecognized cargo tree entry {line!r}")
        name, version, flags = match.groups()
        versions[name].add(version)
        features[name].update(filter(None, flags.split(",")))
    return versions, features


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("apk", type=Path, nargs="?")
    args = parser.parse_args()
    versions, features = graph("code-code-android")
    errors = []
    print(f"{len(versions)} package names, {sum(map(len, versions.values()))} name/version pairs")
    for name in ("gpui-kit", "gpui-pre", "gpui-pre-wgpu", "gpui-mobile",
                 "android-activity", "jni", "ndk", "accesskit_android"):
        found = sorted(versions.get(name, ()))
        print(name, *found)
        if len(found) != 1:
            errors.append(f"Expected one version of {name}, saw {found}")
    if features["gpui-mobile"] != {"clipboard"}:
        errors.append(f"Review platform features {sorted(features['gpui-mobile'])}")
    if "preview" in features["code-code-mobile"]:
        errors.append("The Android app enabled the scripted preview")
    excluded = {"agent-chat-host", "loft-harness", "code-code-gui", "code-code-remote",
                "code-code-dotnet", "code-code-nodejs", "code-code-go", "code-code-rust",
                "code-code-sql-plugin"}
    for name in sorted(versions.keys() & excluded):
        errors.append(f"Unexpected desktop or server dependency {name}")
    kit, _ = graph("code-code-touch-kit", "--depth", "1")
    for name in sorted(kit.keys() - {"code-code-touch-kit", "gpui-kit"}):
        errors.append(f"Review new direct touch-kit dependency {name}")
    grammars = [n for n in versions if n.startswith("tree-sitter-") and n != "tree-sitter-language"]
    print(f"{len(grammars)} tree-sitter grammar packages")
    if args.apk:
        with ZipFile(args.apk) as archive:
            libs = [item for item in archive.infolist() if item.filename.startswith("lib/") and not item.is_dir()]
        for item in libs:
            print(item.filename, item.file_size, "uncompressed bytes")
        if [item.filename for item in libs] != ["lib/arm64-v8a/libcode_code_android.so"]:
            errors.append("Unexpected native library layout in the arm64 APK")
    if errors:
        raise SystemExit("\n".join(errors))
    print("Dependency checks passed")


if __name__ == "__main__":
    main()
