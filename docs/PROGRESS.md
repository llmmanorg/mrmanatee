# Progress

Status as of 2026-12-18. Everything below was verified between 2026-12-17 22:15 UTC and 2026-12-18 04:15 UTC unless it
says otherwise. Commands are run from the repository root. The development
machine has no ALSA headers, so the gates run in the Linux image.

## Platform status

One label each: BUILT AND RUN HERE, BUILT HERE, TYPE-CHECKED HERE ONLY,
NOT VERIFIED.

| Platform | Label | Command behind it |
|---|---|---|
| Linux | BUILT AND RUN HERE | `scripts/docker-linux.sh cargo build --release -p mrmanatee`, then `scripts/e2e-linux.sh chromium` and `scripts/e2e-linux.sh firefox`: the real program, the real web UI in a real Chromium and a real Firefox, YouTube's real embedded player. Test clips stand in for the microphone: there is no audio device on the development machine, so capture from a real microphone and sound out of a real loudspeaker are NOT VERIFIED |
| macOS | TYPE-CHECKED HERE ONLY | `cargo check -p mrmanatee-core -p mrmanatee-audio -p mrmanatee-player --features mrmanatee-audio/device --target aarch64-apple-darwin`, run in the Linux image with the target added (core, audio and player crates only). CI builds and tests the whole program. The browser launch code (`crates/mrmanatee/src/browser.rs`) and `autostart` are not run on macOS |
| Windows | TYPE-CHECKED HERE ONLY | the same with `--target x86_64-pc-windows-gnu`. CI builds and tests it. `autostart` is not run on Windows |
| Android | BUILT HERE | `scripts/docker-android.sh ./gradlew --no-daemon assembleDebug`. Not run: there is no device and no emulator allowed on the development machine. The web view settings for media without a gesture are compiled, not exercised |
| iOS | TYPE-CHECKED HERE ONLY | the check above with `--target aarch64-apple-ios` covers the core, audio and player crates only. The Swift shell (now with `mediaTypesRequiringUserActionForPlayback = []`), the C interface and the Xcode project are NOT VERIFIED; CI builds them for the simulator |

Claims about playback and hands-free operation, per claim:

| Claim | Label |
|---|---|
| A typed command starts the official embedded player in a real Chromium with no input event at all and the official API reports PLAYING | BUILT AND RUN HERE (`scripts/e2e-linux.sh chromium`) |
| The same in a real Firefox (profile with the documented `media.autoplay.default` = 0 and no other autoplay preference) | BUILT AND RUN HERE (`scripts/e2e-linux.sh firefox --no-voice`; Firefox state read from what the page reported to the program) |
| Nothing is in front of the player: the settings and the access key form are cards in the flow of the page, no element is fixed, absolute or stacked, the player box does not clip the player. While the player reports PLAYING(1), `elementFromPoint` at the centre and near the four corners of the player frame returns the frame with the settings open, on a phone-sized viewport with the settings open, with the access key form shown and after each is closed, and the state stays 1 | BUILT AND RUN HERE (`scripts/e2e-linux.sh chromium`, checks named OVERLAY) |
| A fresh installation (no key, terms not accepted) answers "play Nirvana" with the no-key notice and the hand-off; the terms are asked for only when a key is set | BUILT AND RUN HERE as unit and CLI tests (`mrmanatee run --text "play Nirvana" --dry-run` with no configuration file) |
| Pause, resume, next, previous, volume up, volume down, set volume, mute, unmute, what is playing by typed command, as reported by the official API | BUILT AND RUN HERE (Chromium; Firefox without "what is playing") |
| The same commands by spoken clip through a real llmman | BUILT AND RUN HERE (Chromium) |
| Browser blocks sound: page and a spoken notice say so, one click starts the music | BUILT AND RUN HERE (Chromium with its default policy) |
| Exactly one active page, a second page can take over | BUILT AND RUN HERE (Chromium) and unit and HTTP tests |
| The program opens the page itself when none is connected | unit tested with a stand-in opener (`crates/mrmanatee/src/browser.rs`), and BUILT AND RUN HERE: the first step of `scripts/e2e-linux.sh chromium` sends a typed command while no page is connected, the program starts its own Chromium window with the documented switch, the page registers and the player plays; on macOS and Windows NOT VERIFIED |
| Spoken replies from llmman's speech endpoint | BUILT AND RUN HERE as a synthesised WAV fetched by the page (Soprano 1.1 80M); played into no loudspeaker, so audibility is NOT VERIFIED |
| Music is lowered while the assistant listens and speaks | BUILT AND RUN HERE (the page lowers the official player's volume on the "listening" state and for the duration of a reply; read back through the official API) |
| Wake phrase and command while the player plays sound, including singing (overlapping windows, phrase anywhere in a window) | BUILT AND RUN HERE as a measurement with synthetic speech mixed into synthetic playback beds, through the real program and a real llmman (`scripts/measure-playback-wake.py`, table in ADR 0002), and in real time in a real Chromium with a voice bed in the test feed (`scripts/e2e-linux.sh chromium --bed ...`); no loudspeaker, microphone or real music was involved, so a real room is NOT VERIFIED |
| False wakes: singing, lyrics that contain or resemble the phrase, other phrases' clips | measured with the same harness (ADR 0002), synthetic beds only |
| Echo cancellation by the browser, capturing the microphone in the page | NOT VERIFIED and not implemented (no audio device here; ADR 0002 has the reading of the documentation); the product does not depend on it |
| A clip copied into the feed folder while it is still being written is no longer read half way | BUILT AND RUN HERE as a unit test that fails without the fix (`crates/mrmanatee-audio/src/feed.rs`) |
| Search through the YouTube Data API with a real key | NOT VERIFIED (no key): tested with fixtures labelled as fixtures; the browser checks use a local fixture server |
| Android and iOS web views start the embedded player without a gesture and satisfy the embedding page identification | NOT VERIFIED (no device) |
| `mrmanatee autostart enable`, `status`, `disable` | BUILT AND RUN HERE on Linux (writes and removes `~/.config/autostart/mrmanatee.desktop` in a fresh home; also a test in `crates/mrmanatee/tests/cli.rs`); NOT VERIFIED on macOS and Windows |

## What exists

* Logic crates: `mrmanatee-core` (intents including the player commands),
  `-llmman`, `-audio`, `-music` (Data API search for embeddable items, the
  hand-off fallback), `-player` (queue, pages, the single active page, the
  protocol), `-engine`.
* `mrmanatee-server`: listener, push to talk, settings, event log, HTTP server
  with the page routes, the web page (`crates/mrmanatee-server/ui`: the player
  area `player.js` and the YouTube provider `providers/youtube.js`).
* `mrmanatee`: the program (`serve`, `run`, `open`, `accept-terms`,
  `autostart`, `wake-check`, `convert`, `check`, `config`, `gen-key`).
* `mrmanatee-mobile`, `android/`, `ios/`: the same server and page inside the
  apps; the web views allow media without a gesture.
* `docs/adr/0001` to `0004`, `docs/configuration.md`, `README.md`,
  `PRIVACY.md`.
* CI: `.github/workflows/ci.yml` (fmt, clippy, licences, build and test on
  three systems, Android APK, iOS simulator build): six jobs. Not run here.
* Scripts: `scripts/e2e-linux.sh` and `scripts/e2e_browser.py` (live browser
  checks, not in CI), `scripts/measure-playback-wake.py`,
  `scripts/make-command-clips.py`.

## Verified with

| Gate | Command |
|---|---|
| format | `scripts/docker-linux.sh cargo fmt --check` |
| lints | `scripts/docker-linux.sh cargo clippy --all-targets -- -D warnings` |
| tests | `scripts/docker-linux.sh cargo test` |
| licences | `scripts/docker-linux.sh cargo deny check licenses` |
| Android lints | `scripts/docker-android.sh cargo ndk -t arm64-v8a --platform 26 clippy -p mrmanatee-mobile -- -D warnings` |
| Android build | `scripts/docker-android.sh ./gradlew --no-daemon assembleDebug` |
| live llmman | `MRMANATEE_TEST_LLMMAN_URL=<url> cargo test -p mrmanatee-engine --test live_llmman -- --ignored --nocapture --test-threads 1` |
| live browser | `LLMMAN_URL=<url> OUT=<dir> scripts/e2e-linux.sh chromium` and `... firefox --no-voice` (network needed) |
| playback and wake | `scripts/measure-playback-wake.py --cli <mrmanatee> --llmman <url> --out <dir>` |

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

# live browser checks (need a llmman with the default models and network)
LLMMAN_URL=http://127.0.0.1:17434 OUT=<dir> scripts/e2e-linux.sh chromium
```

A throwaway llmman for the live tests: set `HOME`, `XDG_DATA_HOME`,
`XDG_CACHE_HOME`, `XDG_CONFIG_HOME`, `LLMMAN_MODELS` to a scratch directory,
`LLMMAN_HOST=127.0.0.1:<free port>`, `LLMMAN_RUNTIME=bin`, then `llmman serve`
and pull the models named in the README (and `hf.co/ggml-org/Soprano-1.1-80M-GGUF`
for spoken replies).

## Not verified

The real CI runs, a real microphone and loudspeakers, a phone, macOS and
Windows runs, the live YouTube Data API search (no key), and the Android and iOS
web views playing the embedded player.
