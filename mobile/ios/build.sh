#!/usr/bin/env bash
# Builds code-code.app for the iOS simulator, or for a device with
# `--device` (then signed with the identity in CODESIGN_IDENTITY). Runs on a
# Mac with Xcode; extra arguments go to Cargo.

set -euo pipefail

repository_root="$(git rev-parse --show-toplevel)"
target="aarch64-apple-ios-sim"
identity="-"
if [[ "${1:-}" == "--device" ]]; then
    shift
    target="aarch64-apple-ios"
    identity="${CODESIGN_IDENTITY:?set CODESIGN_IDENTITY to sign for a device}"
fi
target_directory="${CARGO_TARGET_DIR:-"$repository_root/target"}"
if [[ "$target_directory" != /* ]]; then
    target_directory="$repository_root/$target_directory"
fi
app_directory="$target_directory/$target/code-code.app"

cd "$repository_root"
IPHONEOS_DEPLOYMENT_TARGET=15.0 cargo build --locked -p code-code-mobile --bin code-code-mobile --target "$target" --release "$@"
mkdir -p "$app_directory"
cp "$target_directory/$target/release/code-code-mobile" "$app_directory/code-code-mobile"
cp "$repository_root/mobile/ios/Info.plist" "$app_directory/Info.plist"
codesign --force --sign "$identity" "$app_directory"
printf 'Built %s\n' "$app_directory"
