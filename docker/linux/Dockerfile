# Linux build, test and demo environment for Mr. Manatee.
# Holds what the host may lack: the ALSA headers cpal links against, the
# licence checker, and (for the demo) a virtual display, a web browser, a
# screen recorder and a DevTools client to drive the browser.
FROM rust:1.95-bookworm

ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
        build-essential pkg-config cmake clang libasound2-dev \
        xvfb xauth x11-utils xdotool ffmpeg fonts-dejavu-core fonts-noto-color-emoji \
        chromium firefox-esr dbus-x11 imagemagick curl ca-certificates \
        python3 python3-websocket \
    && rm -rf /var/lib/apt/lists/*
RUN rustup component add rustfmt clippy
# cargo-deny for the licence gate.
RUN cargo install cargo-deny --locked --version 0.19.8 --root /usr/local

ENV CARGO_HOME=/cache/cargo
WORKDIR /work
