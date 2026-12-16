#!/usr/bin/env bash
# Builds the code-code Android app (a debug APK for arm64 phones) in Docker,
# so the host needs neither the Android SDK nor the NDK.
#
#   mobile/android/build.sh            # -> mobile/android/dist/code-code.apk
#
# The image is built from the Dockerfile next to this script the first time.
# Cargo's registry and target folder and Gradle's caches live in Docker
# volumes, so later builds are incremental; the debug key that signs the APK
# too, so that a new build installs over the app on the phone.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
image=code-code-android-build

if ! docker image inspect "$image" > /dev/null 2>&1; then
    docker build -t "$image" --build-arg UID="$(id -u)" --build-arg GID="$(id -g)" "$here"
fi

docker run --rm \
    -v "$repo:/work" \
    -v code-code-android-cargo:/home/builder/.cargo/registry \
    -v code-code-android-target:/target \
    -v code-code-android-gradle:/home/builder/.gradle \
    -v code-code-android-key:/home/builder/.android \
    -e CARGO_TARGET_DIR=/target \
    "$image" bash -euo pipefail -c '
        cd /work/mobile/android
        rm -rf gradle/app/build/jniLibs
        cargo ndk -t arm64-v8a -P 26 -o gradle/app/build/jniLibs build -p code-code-android --release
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
