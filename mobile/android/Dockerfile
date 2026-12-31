# What building code-code's Android app needs, kept out of the host: JDK 21,
# the Android SDK (platform, build-tools, NDK), Gradle, and Rust with the
# Android target and cargo-ndk. Built and used by build.sh.
FROM eclipse-temurin:21-jdk-noble

ARG CMDLINE_TOOLS=16111833
ARG ANDROID_PLATFORM=37.0
ARG BUILD_TOOLS=37.0.0
ARG NDK=28.2.13676358
ARG GRADLE=9.9.2
# The Rust toolchain and cargo-ndk the app was last built and checked with.
ARG RUST=1.100.1
ARG CARGO_NDK=4.1.2
# The host user's, so that what the build writes stays the user's.
ARG UID=1000
ARG GID=1000

ENV ANDROID_HOME=/opt/android-sdk \
    ANDROID_NDK_HOME=/opt/android-sdk/ndk/${NDK} \
    RUSTUP_HOME=/opt/rustup \
    CARGO_HOME=/home/builder/.cargo \
    GRADLE_USER_HOME=/home/builder/.gradle
ENV PATH=/home/builder/.cargo/bin:/opt/gradle/bin:$ANDROID_HOME/cmdline-tools/latest/bin:$PATH

RUN apt-get update && apt-get install -y --no-install-recommends \
      ca-certificates curl git unzip build-essential pkg-config \
    && rm -rf /var/lib/apt/lists/*

# Ubuntu's images hold UID/GID 1000 for a placeholder user.
RUN set -eu; \
    user="$(getent passwd "$UID" | cut -d: -f1)"; \
    if [ -n "$user" ]; then \
      userdel -r "$user"; \
    fi; \
    group="$(getent group "$GID" | cut -d: -f1)"; \
    if [ -n "$group" ]; then \
      groupdel "$group"; \
    fi; \
    groupadd -g "$GID" builder; \
    useradd -m -u "$UID" -g "$GID" -s /bin/bash builder

RUN mkdir -p "$ANDROID_HOME/cmdline-tools" \
    && curl -sSL -o /tmp/ct.zip "https://dl.google.com/android/repository/commandlinetools-linux-${CMDLINE_TOOLS}_latest.zip" \
    && unzip -q /tmp/ct.zip -d /tmp/ct \
    && mv /tmp/ct/cmdline-tools "$ANDROID_HOME/cmdline-tools/latest" \
    && rm -rf /tmp/ct /tmp/ct.zip \
    && yes | sdkmanager --licenses > /dev/null \
    && sdkmanager --install \
         "platforms;android-${ANDROID_PLATFORM}" \
         "build-tools;${BUILD_TOOLS}" \
         "ndk;${NDK}" > /dev/null \
    && chown -R builder:builder "$ANDROID_HOME"

RUN curl -sSL -o /tmp/gradle.zip "https://services.gradle.org/distributions/gradle-${GRADLE}-bin.zip" \
    && unzip -q /tmp/gradle.zip -d /opt \
    && mv "/opt/gradle-${GRADLE}" /opt/gradle \
    && rm /tmp/gradle.zip

RUN mkdir -p "$RUSTUP_HOME" && chown builder:builder "$RUSTUP_HOME"

# Mount points of build.sh's volumes: a new volume takes its owner from here.
# ~/.android holds the debug key that signs the APK: kept, so that each build
# installs over the one on the phone.
RUN mkdir -p /target "$GRADLE_USER_HOME" /home/builder/.android \
    && chown builder:builder /target "$GRADLE_USER_HOME" /home/builder/.android

USER builder
WORKDIR /work

RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain "${RUST}" --target aarch64-linux-android \
    && cargo install cargo-ndk --version "${CARGO_NDK}" --locked
