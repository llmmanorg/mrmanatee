# Mr. Manatee

<p align="center"><img src="crates/mrmanatee-server/ui/manatee.svg" alt="Mr. Manatee" width="96"></p>

Mr. Manatee is a hands-free voice assistant that plays music. Say the wake
phrase and a command, for example **"Mr. Manatee, play Nirvana"**, and it asks
YouTube Music to play it. Speech recognition and the understanding of the
command are done by [llmman](https://github.com/llmmanorg/llmman), a model
runner that you run yourself. There is also a push-to-talk button and a typed
command box for places where always-on listening is not an option.

On macOS, Linux and Windows Mr. Manatee is a program without a window: you run
`mrmanatee serve`, it listens to the microphone itself and serves its user
interface as a web page on a local port, the way llmman serves its own. On
Android and iOS the app is a thin shell that runs the same program inside the
app and shows the same page.

> Mr. Manatee is not affiliated with or endorsed by Google or YouTube. YouTube
> and YouTube Music are named only to say what the app talks to. The wake
> phrase presets in the settings are only words you can choose and imply no
> connection with any other product.

Playback is always done by YouTube Music's own client under your own account:
the official app, or music.youtube.com in your browser. Mr. Manatee never
downloads, streams or proxies audio. See [how playback works](#how-playback-works-per-platform)
and [ADR 0004](docs/adr/0004-legal-playback.md). That is an engineering
reading of published terms, not legal advice.

## Demo

A recording of the real web UI in a browser, served by the real `mrmanatee`
program on its port, handling the spoken "Mr. Manatee, play Nirvana" through a
real llmman (a test clip stands in for the microphone), then changing the wake
phrase from the presets and back. It ends at the hand-off; no music is played in
it. Click the preview for the video.

[![Mr. Manatee demo](https://github.com/llmmanorg/mrmanatee/releases/download/docs-assets/mrmanatee-demo-preview.gif)](https://github.com/llmmanorg/mrmanatee/releases/download/docs-assets/mrmanatee-demo.mp4)

| Idle | Handing off | Settings |
|---|---|---|
| ![The page while idle, waiting for the wake phrase](docs/screenshots/01-idle.png) | ![The page while handing off to YouTube Music](docs/screenshots/02-handing-off.png) | ![The wake phrase presets](docs/screenshots/03-settings.png) |

In the recording the program opens links through a stand-in for the system's
link opener that only writes the address to a file, so no browser tab opens;
the addresses it received are `https://music.youtube.com/search?q=...` links.

## Quick start (desktop)

```sh
cargo install --path crates/mrmanatee   # Linux also needs the ALSA headers, see below
mrmanatee serve
```

Then open http://127.0.0.1:17480/ in any web browser. The page shows the state
(idle, listening, interpreting, handing off to YouTube Music, or an error with a
readable reason), whether the microphone is live, a **Talk now** button
(push to talk: the program listens for one request without the wake phrase), a
box for typed commands and the settings. `mrmanatee serve` starts listening for
the wake phrase at once, with no browser open; `--no-listen` leaves the
microphone off until you press **Start listening** on the page.

The default address is `127.0.0.1` and the default port is `17480` (llmman uses
17434). Both are settings and options: `mrmanatee serve --bind 127.0.0.1 --port 8080`.

### Using the page from another machine

The page and the microphone belong to the machine that runs `mrmanatee`. To
open the page from another computer on a network you trust:

```sh
mrmanatee gen-key                                  # prints a random access key
mrmanatee serve --bind 0.0.0.0 --access-key <the key>
```

then open `http://<that machine's address>:17480/` and enter the key when the
page asks. The program refuses to start on any address that is not loopback
without a key. The traffic is plain HTTP, so do not do this on a network you
do not trust; put a TLS terminating proxy in front, or use an SSH tunnel to the
loopback address. If you reach it by a host name, add the name with
`--allowed-host <name>`; addresses written as numbers need nothing. The music
still opens in the browser of the machine that runs `mrmanatee`, not in the
browser that shows the page.

### What protects the page

The page can switch the microphone on, change where audio is sent and holds
your keys, so every request is checked: the Host header against DNS rebinding,
the Origin and Fetch Metadata headers against other sites (a page on another
site, even on `localhost`, gets `403`), the access key when one is set, and
writes must be JSON, which a cross-site form cannot send. Stored keys are never
sent back to the page. Details and the tests are in
[ADR 0001](docs/adr/0001-program-web-ui-and-packaging.md).

## How it works

```
microphone ──► gate (voice activity) ──► llmman /v1/audio/transcriptions
                                              │ text
                       wake phrase check ◄────┘
                              │ command text
                              ▼
        llmman /v1/chat/completions (JSON schema) ──► typed intent
                              │
                              ▼
   hand-off: open a YouTube Music link, or the Android play-from-search intent
```

* Audio is captured, resampled to 16 kHz mono and cut into utterances in Rust.
  Only llmman is contacted for speech recognition and interpretation.
* The wake phrase is text matched on llmman's transcript, so any phrase works
  without training ([ADR 0002](docs/adr/0002-wake-phrase-and-audio-gating.md)).
* The command becomes a typed intent through a schema-constrained chat
  completion; words the model invented are dropped
  ([ADR 0003](docs/adr/0003-llmman-pipeline-and-models.md)).
* The only skill is playing music (artist, song, album, playlist or a free-text
  query). Anything else gets a short answer that the app only plays music for now.

## The wake phrase

The default is "Mr. Manatee". The settings page offers a list of presets and a
field for any phrase you type; the change applies at once and is kept in the
configuration file. Spoken variants such as "Mister Manatee" and "Mr Manatee"
match. The name of the app does not change with the phrase. Choosing a phrase
that a device's built-in assistant also listens for will wake both. See
[docs/configuration.md](docs/configuration.md).

## Point it at llmman

Install llmman (see its README) and pull two small models that run on a CPU:

```sh
llmman pull hf.co/handy-computer/canary-1b-v2-gguf:Q4_K_M   # speech to text, about 0.7 GB
llmman pull hf.co/unsloth/Qwen3-1.7B-GGUF:Q4_K_M             # understanding, about 1.1 GB
llmman serve                                                  # 127.0.0.1:17434
```

These are the defaults in the settings (the llmman address, an optional API
key, the speech model and the chat model are all settings). On a 16-thread CPU
with no GPU a spoken command took about 2.6 seconds from the end of speech to a
resolved action in the final test run ([ADR 0003](docs/adr/0003-llmman-pipeline-and-models.md));
the first request after a start is slower because llmman loads the models. The
models above were measured with llmman 0.1.729.

For a phone or another computer, run llmman where the models are and let it
listen beyond loopback with an API key:

```sh
LLMMAN_HOST=0.0.0.0 LLMMAN_API_KEYS=<a long random key> llmman serve
```

Then enter the address (for example `http://192.168.1.20:17434`) and the key in
Mr. Manatee's settings. llmman can terminate TLS itself. The app trusts the
usual public certificate authorities and has no setting for a private one, so
use plain `http` only on a network you trust. On a phone the default is a
llmman on another machine you control. llmman also has an Android app with an
on-device daemon; Mr. Manatee has not been tried with it.

## How playback works, per platform

What happens after "play Nirvana", and what you need. Verification labels are in
[docs/PROGRESS.md](docs/PROGRESS.md).

| Platform | What happens | Needs |
|---|---|---|
| Linux, macOS, Windows | The default browser of the machine that runs `mrmanatee` opens `music.youtube.com`. Without a YouTube Data API key it is a search for the request, and **you press play once** on the result. With a key you supply in the settings, the program asks the official YouTube Data API for the best match and opens that track or playlist directly; whether the page then starts audio by itself depends on your browser's autoplay rules. | A browser signed in to YouTube Music, a reachable llmman |
| Android | The app sends the documented play-from-search intent to the YouTube Music app. If the app does not handle it, it opens the same search as a link, which Android hands to the YouTube Music app when installed (or the browser). You may have to press play once. | The YouTube Music app, a llmman on another machine, the microphone permission |
| iOS | The app opens the YouTube Music link; iOS opens the YouTube Music app when it is installed and Safari otherwise. You may have to press play once. | The YouTube Music app, a llmman on another machine, the microphone permission |

Limits, stated plainly:

* The app does not control playback after the hand-off, so there are no pause,
  next or volume commands.
* The YouTube Music URL shapes are those of its public web player; no official
  page that specifies them was found. Whether a given client starts audio by
  itself is not something this app can promise.
* The optional API key is yours; the quota is yours. The API terms and the
  Google Privacy Policy apply to that use (see [PRIVACY.md](PRIVACY.md)).

## Install and build

All logic is plain Rust and builds with a stable toolchain (1.95 or newer).

### Linux

cpal needs the ALSA headers (`libasound2-dev` on Debian and Ubuntu). The build
environment is also a Dockerfile, which is how this repository is built and
tested here:

```sh
scripts/docker-linux.sh build                              # builds the image
scripts/docker-linux.sh cargo build --release -p mrmanatee # target dir: $MRMANATEE_CACHE/target/linux
scripts/docker-linux.sh cargo test
```

### macOS and Windows

```sh
cargo build --release -p mrmanatee
```

No extra system packages are needed. CI builds and tests both
([.github/workflows/ci.yml](.github/workflows/ci.yml)).

### Android

```sh
scripts/docker-android.sh build                      # builds the image (JDK, SDK, NDK, cargo-ndk)
scripts/docker-android.sh ./gradlew assembleDebug    # android/app/build/outputs/apk/debug/app-debug.apk
```

The APK is for arm64 phones and signed with a debug key, for sideloading; there
is no store build. For other ABIs add `-PrustAbis=arm64-v8a,x86_64`. The
app is `android/`: a Kotlin activity with a web view, and the Rust library
`crates/mrmanatee-mobile`.

### iOS

On a Mac with Xcode, Rust and [XcodeGen](https://github.com/yonaskolb/XcodeGen):

```sh
rustup target add aarch64-apple-ios-sim
xcodegen generate --spec ios/project.yml --project ios
xcodebuild -project ios/MrManatee.xcodeproj -scheme MrManatee -sdk iphonesimulator CODE_SIGNING_ALLOWED=NO build
```

The app links the static archive `libmrmanatee_mobile.a`, which the "Build Rust
library" phase builds for the SDK: `aarch64-apple-ios-sim` for the simulator and
`aarch64-apple-ios` for a device. Only arm64 is built, so the Intel simulator
architecture is excluded.

CI does the same unsigned for the simulator and then checks that the app has no
dynamic `libmrmanatee_mobile` reference and contains `_mrmanatee_start`.

### Headless command line

`mrmanatee run` takes a text command or a WAV file and prints what Mr. Manatee
would do as JSON; `--dry-run` launches nothing.

```sh
mrmanatee run --text "play Nirvana" --dry-run
mrmanatee run --wav clip.wav --dry-run            # hands-free: needs the wake phrase
mrmanatee run --wav clip.wav --no-wake --dry-run  # push to talk: the whole clip is the command
mrmanatee wake-check "Mr. Manatee" "Mister Manatee, play Nirvana"
mrmanatee check                                   # lists llmman's models
```

```json
{"outcome":"command","transcript":"play Nirvana","resolution":{"transcript":"play Nirvana","intent":{"skill":"music.play","artist":"Nirvana"},"action":{"kind":"open_url","url":"https://music.youtube.com/search?q=Nirvana"},"source":"search_page","platform":"desktop","dry_run":true}}
```

## Privacy

* The microphone is read only while the page shows "Microphone live": hands-free
  listening (on when `mrmanatee serve` starts, unless you pass `--no-listen` or
  set `listen_on_start = false`; the page can switch it off) or one **Talk now**
  request.
* Captured audio is sent only to the llmman address you configured. It is kept
  in memory while it is processed and is never written to disk by the app.
* The app has no telemetry and makes no request other than to your llmman and,
  if you entered a key, to the YouTube Data API.
* With always-on listening, every utterance the gate detects goes to llmman,
  not only the ones that start with the wake phrase.
* Keys you enter are stored in the configuration file on the machine that runs
  the program (readable by its owner only on Linux and macOS) and are never
  sent back to the page.

The full statement is in [PRIVACY.md](PRIVACY.md).

## Tests and measurements

```sh
cargo test                       # unit and HTTP tests with a mocked llmman
MRMANATEE_TEST_LLMMAN_URL=http://127.0.0.1:17434 \
  cargo test -p mrmanatee-engine --test live_llmman -- --ignored --nocapture
```

The second command runs against a real llmman: the end-to-end clip, the wake
phrase counts and the interpretation accuracy. Without the variable those tests
are ignored and not counted as passed. Measured numbers are in
[ADR 0002](docs/adr/0002-wake-phrase-and-audio-gating.md),
[ADR 0003](docs/adr/0003-llmman-pipeline-and-models.md) and
[docs/configuration.md](docs/configuration.md). The test clips were synthesised
with llmman's own speech endpoint (`scripts/make-test-clips.py`), so they
contain no recordings of people or music.

## Layout

| Path | Contents |
|---|---|
| `crates/mrmanatee-core` | configuration, wake phrase matching, intents, actions, state machine |
| `crates/mrmanatee-llmman` | llmman client |
| `crates/mrmanatee-audio` | WAV, resampling, voice gate, earcons, device capture (feature) |
| `crates/mrmanatee-music` | YouTube Music hand-off, optional YouTube Data API lookup |
| `crates/mrmanatee-engine` | the pipeline |
| `crates/mrmanatee-server` | the listener runtime, the HTTP server, the web page (`ui/`) |
| `crates/mrmanatee` | the `mrmanatee` program: `serve`, `run` and friends |
| `crates/mrmanatee-mobile` | the same server inside the Android and iOS apps |
| `android/`, `ios/` | the thin app shells |
| `docs/adr/` | architecture decisions with the evidence |
| `docker/`, `scripts/` | build environments and helper scripts |

## Licence and credits

Apache-2.0, see [LICENSE](LICENSE). Dependencies are checked with
`cargo deny check licenses` (`deny.toml`). The manatee mark in
`crates/mrmanatee-server/ui/manatee.svg` is original artwork made for this
project.

The default speech model, Canary 1B v2, is by NVIDIA under CC-BY-4.0 (GGUF
conversion by handy-computer); the default chat model is Qwen3-1.7B (Apache-2.0).
Neither is bundled with the app. The test clips were made with Soprano 1.1 80M
(Apache-2.0).

Mr. Manatee is not affiliated with or endorsed by Google or YouTube.
