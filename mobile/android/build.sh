#!/usr/bin/env bash
# Builds the code-code Android app (a debug APK for arm64 phones) in Docker,
# so the host needs neither the Android SDK nor the NDK.
#
#   mobile/android/build.sh            # -> mobile/android/dist/code-code.apk
#
# The image is built from the Dockerfile next to this script on each run, from
# Docker's cache unless the Dockerfile or the host user changed.
# Cargo's registry and target folder and Gradle's caches live in Docker
# volumes, so later builds are incremental; the debug key that signs the APK
# too, so that a new build installs over the app on the phone. The release
# workflow names a folder holding that key in CODE_CODE_ANDROID_KEY instead.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
image=code-code-android-build
key="${CODE_CODE_ANDROID_KEY:-code-code-android-key}"

docker build --quiet -t "$image" --build-arg UID="$(id -u)" --build-arg GID="$(id -g)" "$here" > /dev/null

docker run --rm \
    -v "$repo:/work" \
    -v code-code-android-cargo:/home/builder/.cargo/registry \
    -v code-code-android-target:/target \
    -v code-code-android-gradle:/home/builder/.gradle \
    -v "$key:/home/builder/.android" \
    -e CARGO_TARGET_DIR=/target \
    "$image" bash -euo pipefail -c '
        cd /work/mobile/android
        rm -rf gradle/app/build/jniLibs
        # Gradle repackages an APK in place: a native library grown past its
        # old slot is appended, leaving a hole as large as the library.
        rm -f gradle/app/build/outputs/apk/debug/app-debug.apk
        cargo ndk -t arm64-v8a -P 26 -o gradle/app/build/jniLibs build -p code-code-android --release --locked
        gradle -p gradle --no-daemon assembleDebug
        libs="$(unzip -Z1 gradle/app/build/outputs/apk/debug/app-debug.apk | grep "^lib/")"
        if [ "$libs" != "lib/arm64-v8a/libcode_code_android.so" ]; then
            echo "The APK carries native libraries besides the activity'"'"'s:" >&2
            echo "$libs" >&2
            exit 1
        fi
        mkdir -p dist
        cp gradle/app/build/outputs/apk/debug/app-debug.apk dist/code-code.apk
    '

echo "$here/dist/code-code.apk"
