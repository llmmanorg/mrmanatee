# Mr. Manatee

<p align="center"><img src="crates/mrmanatee-server/ui/manatee.svg" alt="Mr. Manatee" width="96"></p>

Mr. Manatee is a hands-free voice assistant that plays music. Say the wake
phrase and a command, for example **"Mr. Manatee, play Nirvana"**, and the music
plays in YouTube's own embedded player inside the Mr. Manatee web page. You
control it by voice too: **pause, resume, stop, next, previous, volume up and
down, set the volume to 30, mute, unmute, "what is playing"**. The assistant
answers by voice, so nobody has to look at the screen. Speech recognition and
the understanding of every command are done by
[llmman](https://github.com/llmmanorg/llmman), a model runner that you run
yourself. There is also a push-to-talk button and a typed command box for
places where always-on listening is not an option.

On macOS, Linux and Windows Mr. Manatee is a program without a window: you run
`mrmanatee serve`, it listens to the microphone itself and serves its user
interface as a web page on a local port, the way llmman serves its own. On
Android and iOS the app is a thin shell that runs the same program inside the
app and shows the same page.

> Mr. Manatee is not affiliated with or endorsed by Google or YouTube. YouTube
> and YouTube Music are named only to say what the app talks to. The wake
> phrase presets in the settings are only words you can choose and imply no
> connection with any other product.

Playback is done by YouTube's official embedded player, controlled only through
its documented IFrame Player API, with search through the official YouTube Data
API and your own key. Mr. Manatee never downloads, extracts, proxies or caches
audio or video. See [how playback works](#how-playback-works-per-platform) and
[ADR 0004](docs/adr/0004-legal-playback.md). That is an engineering reading of
published terms, not legal advice.

## Demo

A recording of the real web UI in a real browser (a Chromium window that the
program opened itself), served by the real `mrmanatee` program, with test clips
standing in for the microphone and a real llmman. A spoken command starts music
in YouTube's embedded player with nothing clicked; then voice commands pause,
resume, skip, change the volume, go back and ask what is playing. The preview
shows the first minute and a half (the page opening by itself, playing, a pause,
a resume and a skip); click it for the whole video.

[![Mr. Manatee demo](https://github.com/llmmanorg/mrmanatee/releases/download/docs-assets/mrmanatee-demo-2-preview.gif)](https://github.com/llmmanorg/mrmanatee/releases/download/docs-assets/mrmanatee-demo-2.mp4)

The search answer in the recording is **demo data**: a labelled fixture that
lists three open movies of the Blender Foundation (Big Buck Bunny, Sintel, Tears
of Steel, Creative Commons Attribution 3.0, https://studio.blender.org), so no
label music, lyrics or artwork is in it. The player and its controls are
YouTube's. The microphone was a folder of synthetic speech clips and the
recording has no sound. No speech model was set for it, so the assistant's
replies appear on screen only.

| Playing | One click needed when the browser blocks sound |
|---|---|
| ![The page playing a video in YouTube's player, with the assistant's answer](docs/screenshots/01-playing.png) | ![The page saying that the browser blocked sound and which click starts it](docs/screenshots/02-blocked.png) |

## Quick start (desktop)

```sh
cargo install --path crates/mrmanatee   # Linux also needs the ALSA headers, see below
mrmanatee serve
```

Then open http://127.0.0.1:17480/ in a web browser (or run `mrmanatee open`,
see [Starting music without a click](#starting-music-without-a-click)). The page
shows the state (idle, listening, interpreting, working, or an error with a
readable reason), whether the microphone is live, **the player**, a **Talk
now** button (push to talk: the program listens for one request without the
wake phrase), a box for typed commands and the settings. `mrmanatee serve`
starts listening for the wake phrase at once, with no browser open; when you
then say "play Nirvana" and no page is connected, the program opens the page
itself and plays. `--no-listen` leaves the microphone off until you press
**Start listening** on the page.

Set up once: in the settings, enter your **YouTube Data API key** (see
[Finding what to play](#finding-what-to-play)) and accept the YouTube terms
(the page asks once; `mrmanatee accept-terms` does the same from a terminal).
Until a key is set nothing can be searched, so "play Nirvana" then says that the
key is missing and opens a YouTube Music search, whether or not the terms were
accepted; the terms are asked for once a key is set and music would play in the
page.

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
plays in the page that is the active player: the first page that connected.
Other open pages show the state and have a **Play here instead** button to take
over, so the music can play in the browser of the other computer too.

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
              play ───────────┴─────────── pause, next, volume, ...
                │                                   │
   YouTube Data API: one search        player hub: one active page
   (embeddable videos) ─► queue ──────────────────► commands to the page
                                                    │          ▲ state, errors
                                                    ▼          │
                              the page: YouTube's embedded player (IFrame API)
                                                    │
   replies: llmman /v1/audio/speech (or an earcon) ─┴─► played by the page,
                                                        music lowered meanwhile
```

* Audio is captured, resampled to 16 kHz mono and cut into utterances in Rust.
  Only llmman is contacted for speech recognition and interpretation.
* The wake phrase is text matched on llmman's transcript, so any phrase works
  without training ([ADR 0002](docs/adr/0002-wake-phrase-and-audio-gating.md)).
* The command becomes a typed intent through a schema-constrained chat
  completion; words the model invented are dropped
  ([ADR 0003](docs/adr/0003-llmman-pipeline-and-models.md)).
* Two skills exist: playing music (artist, song, album, playlist or a free-text
  query) and controlling the player (pause, resume, stop, next, previous, volume
  up, volume down, set volume, mute, unmute, what is playing). A request about
  something else, such as the weather, gets a short answer that the app only
  plays music for now.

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
with no GPU a spoken command took 2.8 to 3.1 seconds from the end of speech to a
resolved action in three test runs with both models loaded ([ADR 0003](docs/adr/0003-llmman-pipeline-and-models.md));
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

## Finding what to play

Mr. Manatee finds music with the official **YouTube Data API v3** and a key that
you create yourself (Google Cloud console: create a project, enable "YouTube Data
API v3", create an API key) and enter in the settings. Each spoken request makes
**one** `search.list` request that asks only for videos that may be played in an
embedded player, and one cheap status check; the results become a queue, so
music keeps going when a track ends, and an item that the player refuses to
play embedded (some rights holders disable it) is skipped automatically. There
is no polling. A new project's default quota allows about 100 searches a day.

Without a key no search is possible through any allowed route. Mr. Manatee says
so aloud, shows where to set the key, and falls back to opening a YouTube Music
search in your browser (the hand-off, which you can also select as the playback
mode in the settings; the hand-off cannot be controlled afterwards). A missing
key is reported first: the hand-off uses neither the embedded player nor the
Data API, so a fresh installation (no key, terms not yet accepted) answers
"play Nirvana" with the no-key notice and the hand-off, and the YouTube terms
are asked for only when a play in the embedded player would otherwise happen.

## How playback works, per platform

What happens after "play Nirvana", and what you need. Verification labels are in
[docs/PROGRESS.md](docs/PROGRESS.md).

| Platform | What happens | Needs |
|---|---|---|
| Linux, macOS, Windows | The program searches once, and the Mr. Manatee page (opened by the program in its own browser window if none is connected) plays the first result in the embedded player and goes on through the queue. Sound starts without a click when the browser allows it, see below; otherwise the page and a spoken notice say that one click starts it. | A YouTube Data API key, the YouTube terms accepted once, a browser, a reachable llmman |
| Android | The same page and player in the app's web view, which is set up to start media without a tap. | The same, a llmman on another machine, the microphone permission |
| iOS | The same, in a `WKWebView` that allows inline playback without a tap. | The same |

Things outside this app's control, each with its cause:

* A YouTube Data API key is needed for search: YouTube offers no other allowed
  way to look up what to play.
* Some rights holders disable embedded playback: those items are skipped and
  the next one plays; if every item is refused the assistant says so.
* A desktop browser blocks sound that starts without a user gesture unless
  sound is allowed once for the page: see the next section.
* The player must be visible: YouTube's rules forbid a player that is not
  displayed, so the Mr. Manatee page has to be on screen (a window of its own
  works well). If it is hidden behind other windows when a start is requested,
  the page says so and starts when it is shown.

### Starting music without a click

Browsers refuse to start sound on a page the user has not interacted with. What
each one documents, and what Mr. Manatee does:

| Browser | Sanctioned routes |
|---|---|
| Chrome, Chromium, Edge, Brave, Vivaldi | The launch switch `--autoplay-policy=no-user-gesture-required` ([Chrome's autoplay policy](https://developer.chrome.com/blog/autoplay)). **`mrmanatee open`** starts an installed browser of this family in a window of its own with that switch and a profile of its own. Or allow sound for the page once: the lock icon in the address bar, Site settings, Sound, Allow, for `127.0.0.1:17480`. |
| Firefox | No command line switch. `mrmanatee open` starts Firefox with a profile of its own whose `user.js` sets the documented preference `media.autoplay.default` to 0 (and `browser.shell.checkDefaultBrowser` to false, the preference behind Mozilla's documented DontCheckDefaultBrowser policy, so that no default-browser question appears). Or allow it once: the permissions icon in the address bar, Autoplay, Allow Audio and Video. |
| Safari | Safari, Settings for This Website, Auto-Play, Allow All Auto-Play ([WebKit's policy](https://webkit.org/blog/7734/auto-play-policy-changes-for-macos/)). There is no launch switch. |
| Android, iOS shells | Configured in the apps: `mediaPlaybackRequiresUserGesture = false` (Android), `mediaTypesRequiringUserActionForPlayback = []` and inline playback (iOS). |

`mrmanatee open --browser default` opens the default browser instead. In the
settings, "How the program opens this page" chooses what the program itself does
when you say "play" and no page is open (default: the browser window with sound
allowed; the program falls back to the default browser when none of those
browsers is installed). Run `mrmanatee autostart enable` to start the program
when you log in.

If the browser still blocks the start, the page shows a banner and the assistant
says (or, without a speech model, plays an attention sound) that **one click
anywhere on the page** will start the music; it starts the moment you click. It
never fails silently.

### After a reboot

With `mrmanatee autostart enable` the program starts when you log in and is
listening for the wake phrase. The page opens on the first play command (or at
start when "Open this page when the program starts" is on), in a window with
sound allowed, and the music plays.

### What each platform needs after "play Nirvana"

| | Linux | macOS | Windows | Android | iOS |
|---|---|---|---|---|---|
| Plays with no click | yes with `mrmanatee open` (Chromium family, Firefox) or after allowing sound once | the same; Safari needs its setting | the same | yes | yes |
| Needs | key, accepted terms, llmman | the same | the same | the same, llmman elsewhere | the same |

Verification of each cell is in [docs/PROGRESS.md](docs/PROGRESS.md); what could
not be run here is marked there.

### Spoken replies

The assistant answers by voice: short confirmations for commands that do not
start sound themselves (volume changes, pause, stop, mute, "what is playing")
and every error (no key, nothing found, cannot reach llmman, sound blocked by
the browser). Set a **speech model** in the settings (`tts_model`) and replies
are made by llmman's `/v1/audio/speech`; the music is lowered while a reply
plays. Without a model, replies are three distinct short sounds: done, error,
needs attention. A good model on a CPU: `hf.co/ggml-org/Soprano-1.1-80M-GGUF`,
which returned a short sentence in 0.1 to 0.7 seconds on the test machine (see
[ADR 0003](docs/adr/0003-llmman-pipeline-and-models.md)). When llmman itself cannot be reached no speech can be made, so
that error is signalled with the error sound and shown on the page.

### Listening while music plays

While the music plays through loudspeakers the microphone also hears it, and
most music has singing in it, so a voice gate that waits for silence never sees
the end of a request. The program knows when the player plays, and then listens
differently: it cuts the microphone stream into overlapping windows of up to six
seconds (only windows that contain a voice are sent to llmman), takes the wake
phrase from anywhere in a window, and reads the command from the words after it.
When the phrase is heard it lowers the player to the "duck" volume, and restores
it when the request is done. Words that merely resemble the phrase inside other
speech are held to a stricter match, and a phrase found inside other speech
and followed by something that cannot be a request (lyrics) does nothing. The setting `listen_while_playing`
(on by default) switches this off.

What this costs and where it still fails is measured in
[ADR 0002](docs/adr/0002-wake-phrase-and-audio-gating.md): with a synthetic voice in the playback up to 10 dB quieter than the
speaker the phrase and command worked in 131 of 132 trials, and with a voice as loud as
the speaker or louder in 2 of 66 (it does not work when music with singing is louder
than you are). Singing or talk that does not contain the phrase woke it in none of
1578 trials, but a song or a voice that says the phrase (or, for a short phrase such
as "Alexa", words that sound like it) can wake it. While a voice plays, llmman
transcribes about 1.4 to 2.4 seconds of audio for every second played and keeps
about 1.4 to 2.7 CPU cores busy on the test machine; instrumental sound costs
nothing. Commands are carried out about 3 to 12 seconds after you stop speaking.
The measurements use synthetic speech mixed with synthetic playback, with no
loudspeaker and microphone in the loop; a real room will be worse. The program
does no echo cancellation of its own (the one the browser offers could not be
verified here and the product does not depend on it). Where the system offers
echo cancellation for the device (a headset, a speakerphone, a PipeWire or
PulseAudio echo-cancel source), use that device as the default input.

## Platform limits, stated plainly

* Everything marked NOT VERIFIED in [docs/PROGRESS.md](docs/PROGRESS.md) was not
  run on real hardware by the authors: the apps on phones, macOS, Windows, a
  real microphone and the live YouTube Data API search (no key was available).
* The hand-off mode cannot be controlled after it started; that is a property of
  the YouTube Music client, not of this app.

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
mrmanatee run --wav mix.wav --while-playing --dry-run   # listen as while the player plays (overlapping windows; --trace prints each)
mrmanatee wake-check "Mr. Manatee" "Mister Manatee, play Nirvana"
mrmanatee check                                   # lists llmman's models
```

```json
{"outcome":"command","transcript":"play Nirvana","resolution":{"transcript":"play Nirvana","intent":{"skill":"music.play","artist":"Nirvana"},"action":{"kind":"open_url","url":"https://music.youtube.com/search?q=Nirvana"},"source":"search_page","platform":"desktop","note":"No YouTube API key is set, ...","say":{"text":"No YouTube API key is set, ...","tone":"attention"},"dry_run":true}}
```

(That is the answer without a key, the same on a fresh installation with no
configuration file: the fallback and what it says. With a key, the terms
accepted and a page open the action is `play_queue`; with a key and the terms
not yet accepted it is a reply asking for them.)

## Privacy

* The microphone is read only while the page shows "Microphone live": hands-free
  listening (on when `mrmanatee serve` starts, unless you pass `--no-listen` or
  set `listen_on_start = false`; the page can switch it off) or one **Talk now**
  request.
* Captured audio is sent only to the llmman address you configured. It is kept
  in memory while it is processed and is never written to disk by the app.
* The app has no telemetry and makes no request other than to your llmman and,
  if you entered a key, to the YouTube Data API. The page you open loads
  YouTube's embedded player when music is requested; YouTube then receives the
  usual request data from your browser and may set cookies there
  ([PRIVACY.md](PRIVACY.md)).
* With always-on listening, every utterance the gate detects goes to llmman,
  not only the ones that start with the wake phrase. While the player plays,
  overlapping windows of up to six seconds that contain a voice are sent
  instead, so music with singing sends audio more often (ADR 0002 has the
  amounts).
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

Live browser checks of the real embedded player (need the network, a Chromium or
Firefox in the Linux image, and a llmman; never run by CI):

```sh
LLMMAN_URL=http://127.0.0.1:17434 OUT=/some/dir scripts/e2e-linux.sh chromium
LLMMAN_URL=http://127.0.0.1:17434 OUT=/some/dir scripts/e2e-linux.sh firefox --no-voice
```

They load YouTube's player for real with a labelled fixture standing in for the
Data API's search answer, whose three items are Blender Foundation open movies
(Big Buck Bunny, Sintel, Tears of Steel, published under Creative Commons
Attribution), and check, with no input event at all, that the player reaches the
playing state and obeys pause, resume, next, previous and volume commands sent
by typed command and by spoken clip, as reported by the official player API.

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
| `crates/mrmanatee-music` | YouTube Data API search for embeddable items, the hand-off fallback |
| `crates/mrmanatee-player` | the play queue, the pages, the one active player, the protocol with the page |
| `crates/mrmanatee-engine` | the pipeline |
| `crates/mrmanatee-server` | the listener runtime, the HTTP server, the web page (`ui/`, with `player.js` and `providers/youtube.js`) |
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
