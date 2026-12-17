# Progress

Status as of 2026-12-17. Everything below was verified on that date unless it
says otherwise. Commands are run from the repository root. The development
machine has no ALSA headers, so the gates run in the Linux image.

## Platform status

One label each: BUILT AND RUN HERE, BUILT HERE, TYPE-CHECKED HERE ONLY,
NOT VERIFIED.

| Platform | Label | Command behind it |
|---|---|---|
| Linux | BUILT AND RUN HERE | `scripts/docker-linux.sh cargo build --release -p mrmanatee`, then `mrmanatee serve` with its page open in a real browser, recorded by `scripts/record-demo.sh`. Run with test clips as the audio source: there is no audio device on the development machine, so capture from a real microphone is NOT VERIFIED |
| macOS | TYPE-CHECKED HERE ONLY | `cargo check -p mrmanatee-core -p mrmanatee-audio --features mrmanatee-audio/device --target aarch64-apple-darwin`. Only the core and audio crates; the whole program needs the target's C toolchain (the TLS library compiles C), which the development machine lacks. The CI job `build and test the program (macos-latest)` builds and tests it, and passed on the pull request that fixed its test build |
| Windows | TYPE-CHECKED HERE ONLY | the same command with `--target x86_64-pc-windows-gnu`. CI builds and tests it |
| Android | BUILT HERE | `scripts/docker-android.sh ./gradlew --no-daemon assembleDebug` (arm64-v8a APK, 6.4 MB). Not run: there is no device and no way to run an emulator on the development machine, which can start Linux virtual machines only |
| iOS | TYPE-CHECKED HERE ONLY | the check above with `--target aarch64-apple-ios` covers the core and audio crates only. The Swift shell, the C interface and the Xcode project definition are NOT VERIFIED; they are built by the CI job `iOS app for the simulator (unsigned)`, which passed on the pull request that fixed its link; it also checks that the app has no dynamic `libmrmanatee_mobile` reference and contains `_mrmanatee_start`. The app was not run |

Playback hand-off, per claim:

| Claim | Label |
|---|---|
| Linux: the program issues `https://music.youtube.com/search?q=...` through the `open` crate; the link opener was replaced by a script that logs the address | BUILT AND RUN HERE (what a real browser then shows is NOT VERIFIED) |
| macOS, Windows: the same call opens the default browser | NOT VERIFIED |
| Android: documented play-from-search intent, then web link fallback | BUILT HERE (Kotlin compiled into the APK; behaviour on a device, and whether the YouTube Music app handles the intent, NOT VERIFIED) |
| iOS: `UIApplication.open` with the https link | NOT VERIFIED |
| YouTube Data API lookup path | tested with fixtures only (mocked HTTP responses); live behaviour NOT VERIFIED |
| Music starting to play after the hand-off, on any platform | NOT VERIFIED |

## What exists

* Logic crates: `mrmanatee-core`, `-llmman`, `-audio`, `-music`, `-engine`.
* `mrmanatee-server`: listener, push to talk, settings, event log, HTTP server, request guard, the web page (`crates/mrmanatee-server/ui`).
* `mrmanatee`: the program (`serve`, `run`, `wake-check`, `convert`, `check`, `config`, `gen-key`).
* `mrmanatee-mobile`: the same server inside the apps (JNI for Android, C interface for iOS).
* `android/` (Kotlin shell, Gradle), `ios/` (Swift shell, XcodeGen definition).
* `docs/adr/0001` to `0004`, `docs/configuration.md`, `README.md`, `PRIVACY.md`.
* CI: `.github/workflows/ci.yml` (fmt, clippy, licences, build and test on three systems, Android APK, iOS simulator build). Not run here.

## Verified with

| Gate | Command |
|---|---|
| format | `scripts/docker-linux.sh cargo fmt --check` |
| lints | `scripts/docker-linux.sh cargo clippy --all-targets -- -D warnings` |
| tests | `scripts/docker-linux.sh cargo test` |
| licences | `scripts/docker-linux.sh cargo deny check licenses` |
| Android lints | `scripts/docker-android.sh cargo ndk -t arm64-v8a --platform 26 clippy -p mrmanatee-mobile -- -D warnings` |
| live llmman | `MRMANATEE_TEST_LLMMAN_URL=<url> cargo test -p mrmanatee-engine --test live_llmman -- --ignored --nocapture --test-threads 1` |

## Resume

```sh
export PATH=$HOME/.cargo/bin:$PATH CARGO_BUILD_JOBS=2
export CARGO_TARGET_DIR=<scratch>/target
export MRMANATEE_CACHE=<scratch>/docker-cache MRMANATEE_MEM=7g

# build the images (the docker daemon may have pruned them)
scripts/docker-linux.sh build
scripts/docker-android.sh build

# host-only iteration without audio libraries
cargo test --workspace --no-default-features -j 2

# gates and builds
scripts/docker-linux.sh cargo test
scripts/docker-android.sh ./gradlew --no-daemon assembleDebug

# demo (needs a llmman with the two default models pulled)
LLMMAN_URL=http://127.0.0.1:17434 OUT=<dir> scripts/record-demo.sh
```

A throwaway llmman for the live tests: set `HOME`, `XDG_DATA_HOME`,
`XDG_CACHE_HOME`, `XDG_CONFIG_HOME`, `LLMMAN_MODELS` to a scratch directory,
`LLMMAN_HOST=127.0.0.1:<free port>`, `LLMMAN_RUNTIME=bin`, then `llmman serve`
and pull the two models named in the README.

## Next

Nothing is pending inside this repository. What is not verified is listed in
the tables above: the real CI runs, a real microphone, a phone, and music
starting in YouTube Music.
