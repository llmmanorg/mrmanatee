# Android build environment for Mr. Manatee: JDK, Android SDK and NDK, the
# Rust Android targets and cargo-ndk.
FROM rust:1.95-bookworm

ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
        build-essential pkg-config cmake clang unzip zip curl ca-certificates \
        openjdk-17-jdk-headless libasound2-dev git \
    && rm -rf /var/lib/apt/lists/*

ENV ANDROID_HOME=/opt/android-sdk
ENV JAVA_HOME=/usr/lib/jvm/java-17-openjdk-amd64
RUN mkdir -p $ANDROID_HOME/cmdline-tools \
    && curl -fsSL -o /tmp/cmdline-tools.zip https://dl.google.com/android/repository/commandlinetools-linux-13114758_latest.zip \
    && unzip -q /tmp/cmdline-tools.zip -d $ANDROID_HOME/cmdline-tools \
    && mv $ANDROID_HOME/cmdline-tools/cmdline-tools $ANDROID_HOME/cmdline-tools/latest \
    && rm /tmp/cmdline-tools.zip
ENV PATH=$ANDROID_HOME/cmdline-tools/latest/bin:$ANDROID_HOME/platform-tools:$PATH
# Accepting the SDK licences is required to install the packages.
RUN yes | sdkmanager --licenses >/dev/null \
    && sdkmanager "platform-tools" "platforms;android-35" "build-tools;35.0.0" "ndk;27.2.12479018"
ENV NDK_HOME=/opt/android-sdk/ndk/27.2.12479018
RUN rustup target add aarch64-linux-android armv7-linux-androideabi i686-linux-android x86_64-linux-android \
    && rustup component add rustfmt clippy
RUN cargo install cargo-ndk --locked --version "^4" --root /usr/local

# World-writable so that the build can run as the host user.
RUN chmod -R a+rwX $ANDROID_HOME
ENV CARGO_HOME=/cache/cargo
WORKDIR /work
