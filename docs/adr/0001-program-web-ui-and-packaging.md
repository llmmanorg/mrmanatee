# ADR 0001: The program, its web UI and how it is packaged on five platforms

Status: accepted (extended for the embedded player, hands-free start and the player hub)

## Context

Requirements:

1. Mr. Manatee runs on macOS, Linux, Windows, Android and iOS from one
   codebase.
2. Rust is the primary language and all logic is in Rust.
3. Any non-Rust code is thin glue around the Rust program.
4. On desktop the only user interface is a web UI that the program serves on a
   port and that is opened in an ordinary browser, as llmman does. The desktop
   program has no native window and no GUI toolkit.
5. There is one web front end for all five platforms.
6. Every dependency must be compatible with shipping an Apache-2.0 app.

So on the three desktop systems the program has no window of its own: it runs
the voice pipeline, captures the microphone and serves a web UI and a small
JSON API over HTTP. An Android or iOS app cannot be windowless, so there the
same Rust code runs inside the app and a thin native shell shows the same web
front end.

## Options compared

### Desktop: how the user interface is delivered

| Option | Verdict |
|---|---|
| Native window with a GUI toolkit (Slint, egui, iced) | rejected: requirement 4 allows no native window and no GUI toolkit on desktop. Slint is also GPL-3.0-only or a royalty-free or commercial licence (`cargo info slint`, 2026-12-17), which fails requirement 6 |
| Webview window in the program (Tauri 2, wry) | rejected: that is a window, which requirement 4 does not allow |
| HTTP server in the program plus an ordinary browser | chosen: what llmman does (`docs/webui.md`: the web UI is built into the binary and served at `/` on its own port) |

### Which HTTP server library

Facts from `cargo info` on 2026-12-17.

| Crate | Licence | Notes | Verdict |
|---|---|---|---|
| axum 0.8.9 | MIT | tokio project, on hyper and tower, already in the dependency tree through reqwest's hyper, small feature set (`http1`, `tokio`, `json`, `query`) | chosen |
| actix-web 4.23 | MIT OR Apache-2.0 | its own runtime and a larger tree | rejected: a second async runtime next to tokio, which the llmman client already needs |
| tiny_http 0.12, rouille 3.6 | MIT OR Apache-2.0 | blocking, thread per request; the event stream below needs long polls | rejected |
| hyper directly | MIT | routing, extractors and middleware written by hand | rejected: axum is a thin layer over it |

### How the page follows what the program does

The listener runs in the program, not in the page, so the page has to learn
about state changes (idle, listening, interpreting, handing off, error) that it
did not cause. Options: WebSocket, Server-Sent Events, long polling.

* A browser cannot set an `Authorization` header on a WebSocket or an
  `EventSource` (llmman works around this with a subprotocol for its shell).
* Long polling (`GET /api/events?after=<id>&wait=25`) is an ordinary fetch, so
  it carries the access key header like every other call, needs no extra
  crate, and the ids make the log lossless: a client that was slow still gets
  every state in order. Chosen.

### Mobile: how the same front end runs inside an app

| Option | Verdict |
|---|---|
| Tauri 2 mobile (system web view with its own IPC) | rejected: the front end would need a second transport (IPC on mobile, HTTP on desktop), which is two UIs in practice, against "one web front end". It also adds the whole Tauri tree to a build that would no longer use its window on desktop |
| Flutter, React Native, Compose or SwiftUI screens | rejected: a second UI implementation (against requirement 5) and the UI language would stop being thin glue (against requirement 3) |
| A native shell that is only a web view over the in-app server | chosen, as llmman's own Android app does (`docs/android.md`: a WebView over an embedded daemon) |

The mobile shells are small:

* Android (`android/`): `MainActivity` (Kotlin) asks for the microphone
  permission, calls into the Rust library through JNI to start the server on a
  free loopback port with an access key made for that launch, and loads
  `http://127.0.0.1:<port>/#key=<key>` in a `WebView` set to start media
  without a gesture (`mediaPlaybackRequiresUserGesture = false`). The
  embedded player is a frame of that page and stays inside it. A second JNI
  hook performs the documented play-from-search intent, now only for the
  hand-off fallback (ADR 0004).
* iOS (`ios/`): `AppDelegate` and a `WKWebView` (Swift) start the same server
  through a C function exported by a static library (`libmrmanatee_mobile.a`,
  linked by path because the crate also builds a dynamic library for Android;
  arm64 only, so the Intel simulator architecture is excluded), ask for microphone
  access, and open the YouTube Music link with `UIApplication.open` for the
  hand-off fallback. The `WKWebView` is configured with
  `mediaTypesRequiringUserActionForPlayback = []` and
  `allowsInlineMediaPlayback = true` so the embedded player starts and plays
  in the page.

Android's loopback is shared by all apps on the phone, so any other app could
call the API. The access key is therefore always on in the apps: it is made
randomly on each launch, handed to the web view in the address fragment (which
no HTTP request carries) and required on every API call, as in llmman's
Android app. Every API request is also checked for Host and Origin like the
desktop program.

Cleartext HTTP to the loopback address needs an explicit allowance on both
mobile systems:

* Android: a network security config with `cleartextTrafficPermitted` for
  `127.0.0.1` and `localhost` only (https://developer.android.com/privacy-and-security/security-config, fetched 2026-12-17: cleartext is opted into per domain).
* iOS: `NSAllowsLocalNetworking` in `NSAppTransportSecurity`, which allows
  connections to unqualified domains and IP addresses; from iOS 17 ATS no
  longer allows connections to IP addresses by default
  (https://developer.apple.com/documentation/bundleresources/information-property-list/nsapptransportsecurity/nsallowslocalnetworking, fetched 2026-12-17).

### Playback inside the page, and one active player

Playback happens in the page: the provider's official embedded player is a
frame of the Mr. Manatee page, controlled through its official API (ADR 0004).
The program decides what to play (the search, the queue, every spoken command)
and the page executes it. Between them is a small protocol:

* The page registers itself (`POST /api/page/register`, a random page id) and
  keeps itself alive with a heartbeat every 8 seconds; a page that is silent for
  25 seconds is dropped.
* The program sends commands to a page as events in the same event log the
  page already follows (`type: "page_command"`, `target: <page id>`, `cmd`:
  `load`, `pause`, `resume`, `stop`, `set_volume`, `mute`, `unmute`, `duck`,
  `deactivate`). Pages ignore commands addressed to others.
* The page reports back (`POST /api/player/report`): the player state, the
  position in the queue, the title the player reports, the volume, an item the
  player refused (with the player's error code), or that the browser blocked
  the start.
* **Exactly one connected page is the active player.** The first page to
  register is; others show the state and have a "Play here instead" button
  (`POST /api/page/claim`). A takeover stops the old page and the new one
  continues the same queue at the same item. Reports from a page that is not
  active are ignored. When the active page goes away, another takes over.
* The queue lives in the program (`crates/mrmanatee-player`, no HTTP and no
  audio): the program moves to the next item when one ends or is refused, so
  "what is playing", takeover and recovery have one source of truth.
* A provider interface keeps the page independent of YouTube: the page uses
  `mount`, `playQueue`, `pause`, `resume`, `stop`, `next`, `previous`,
  `setVolume`, `getVolume`, `mute`, `unmute`, `state`, `title` and `index`
  of whatever provider object is registered in `window.MM.providers`.
  `providers/youtube.js` is the only provider.

**Spoken replies and earcons** are played by the page that plays the music
(the program stores the audio llmman made, the page fetches and plays it with
the music lowered). With no page connected, the program plays them on its
own audio device.

**Listening while music plays.** The program knows when the player plays: the
page reports the player state through the official API and the hub keeps it.
While it plays, the listener cuts the microphone stream into overlapping windows
instead of waiting for the silence that ends an utterance, takes the wake phrase
from anywhere in a window, and tells the active page to lower the player
(`duck`) when the phrase was heard, and to restore it when the request is done.
The design, its guards against false wakes and the measurements are in
ADR 0002.

**Start with the session.** `mrmanatee autostart enable|disable|status` uses
the `auto-launch` crate (MIT) to register `mrmanatee serve` with the login
items of the system (launch agent on macOS, an XDG autostart entry on Linux,
the Run registry key on Windows).

### Playing music: the player area and the provider interface

Music plays in the web page, in the provider's official embeddable player, so
that the same front end plays on every platform and the program can control it
(pause, next, volume) through the player's official API. The page has a player
area, a small provider interface (`ui/providers/youtube.js` documents it:
mount, play a queue, pause, resume, stop, next, previous, set volume, mute,
report state and title) and `ui/player.js`, which is provider independent: it
registers the page with the program, executes the commands the program sends,
reports what the player says it is doing, plays spoken replies and lowers the
music. Only the YouTube provider is implemented, with YouTube's IFrame Player
API; ADR 0004 gives the sources and the legal reading.

The program side is `crates/mrmanatee-player`: the queue, the set of connected
pages, **exactly one active player page** (the first to connect; others show
the state and can take over with "Play here instead"), the player state the
page reports, and the protocol. Commands to a page travel as addressed events
in the same long poll that carries every other event; reports from the active
page arrive as `POST /api/player/report` (reports from other pages are
ignored). A play request with no connected page makes the program open the web
UI itself (a browser window; ADR 0004 and the README describe the autoplay
options) and the queue starts when the page registers.

Options compared for where playback lives:

| Option | Verdict |
|---|---|
| The program plays audio itself | rejected: needs streams, which ADR 0004 forbids |
| Hand off to another application | kept as a fallback only: no control afterwards |
| A webview window in the desktop program | rejected: a native window is not allowed on desktop (requirement 4) |
| The embedded player in the served page | chosen: one code path for all five platforms |

Autoplay without a click is decided by the browser, not by the page. What each
one documents and what the program does about it is in the README and ADR 0004.
The page also reports when the browser blocks a start: the provider's
`onAutoplayBlocked` event, plus a watchdog for browsers that do not fire it, and
then the program announces by voice and the page shows the one action that
unblocks it.

### Microphone

Capture is done in Rust with cpal (Apache-2.0), not with the page's
`getUserMedia`, so that capture, resampling and the voice activity gate are the
same code on every platform, run without a browser open ("hands-free listening
works with no browser open") and can be tested without a display. The
browser needs no microphone permission and the page works over plain HTTP from
another machine.

## Decision

* One Rust program `mrmanatee` (crate `crates/mrmanatee`). `mrmanatee serve`
  runs the pipeline and serves the web UI and API from one process;
  `mrmanatee run` is the headless entry point (WAV or text in, JSON out).
* `crates/mrmanatee-server` holds everything the program does that is not a
  pure function: the listener, push to talk, settings, the event log, the HTTP
  routes, the embedded web front end (`crates/mrmanatee-server/ui`, plain HTML,
  CSS and about 900 lines of JavaScript including the player and its provider, no bundler, no package manager) and
  the request guard. The logic crates below it have no HTTP and no device
  dependency.
* The same `mrmanatee-server` crate is linked into the Android library
  (`crates/mrmanatee-mobile`, built with cargo-ndk) and the iOS static
  library.

### Security of the local UI

Taken from llmman's conventions (`docs/api.md` Authentication and CORS,
`docs/webui.md` guard rails) where they fit:

1. Default bind `127.0.0.1`, port `17480` (llmman uses `17434`). Both are
   settings and options (`--bind`, `--port`).
2. A bind address that is not loopback needs an access key
   (`server.access_key`, `MRMANATEE_ACCESS_KEY`, `--access-key`); without one
   the program exits before it opens a socket. `mrmanatee gen-key` prints a
   random one.
3. With a key set (loopback or not) every `/api/` request must present it as
   `Authorization: Bearer` or `x-api-key`, compared in constant time. The page
   itself is only files and loads without it, then asks for the key, which it
   keeps in the browser's local storage for that address. A link with
   `#key=...` carries it in the fragment, which is never sent.
4. **Host validation against DNS rebinding.** A Host that is not `localhost`,
   a loopback address or an IP literal must be listed in
   `server.allowed_hosts`. A page on `evil.example` that rebinds its name to
   `127.0.0.1` still sends `Host: evil.example` and gets `403`.
5. **Origin validation against cross-site use.** A request with an `Origin`
   header is accepted only if it names the same authority as the Host header
   or matches `server.allowed_origins`; a `Sec-Fetch-Site` of `cross-site` or
   `same-site` without such an allowance is refused. This is stricter than
   llmman, which allows every `localhost` origin: another program's page on
   `localhost:3000` is still "an arbitrary web page".
6. Writes under `/api/` must carry `Content-Type: application/json`, which a
   cross-site HTML form cannot send, and no CORS headers are ever sent, so a
   browser never lets another page read a reply.
7. `Content-Security-Policy` (own scripts and styles only, plus scripts from
   and frames of `https://www.youtube.com`, the provider's documented origin;
   `frame-ancestors 'none'`, `base-uri 'self'`), `X-Frame-Options: DENY`,
   `nosniff` and `Referrer-Policy: strict-origin-when-cross-origin` on every
   response. The referrer policy used to be `no-referrer`; the embedded
   player identifies the embedding page by the Referer header and refuses to
   play without one (error 153).
8. Stored secrets (llmman key, YouTube Data API key, access key) are never
   returned: the snapshot says only whether each is set. The configuration file
   is written readable by its owner only (Unix).

Each of these has a test (`crates/mrmanatee-server/src/security.rs` unit tests
and `crates/mrmanatee-server/tests/http.rs`, which starts the real server on a
free port).

### Packaging per platform

| Platform | Artifact | How it is built |
|---|---|---|
| Linux | `mrmanatee` binary | `docker/linux/Dockerfile` has the ALSA headers; `scripts/docker-linux.sh cargo build --release` |
| macOS | `mrmanatee` binary (universal if built for both targets) | `cargo build --release` on a macOS runner; CoreAudio needs no extra packages |
| Windows | `mrmanatee.exe` | `cargo build --release` on a Windows runner; WASAPI needs no extra packages |
| Android | debug APK | `docker/android/Dockerfile` (JDK 17, SDK 35, NDK 27, cargo-ndk, Gradle wrapper); `scripts/docker-android.sh` |
| iOS | app for the simulator, unsigned | `ios/project.yml` (XcodeGen) and `xcodebuild` on a macOS runner in CI |

Store publishing and signing are out of scope.

## Consequences

* On desktop the user opens a browser tab; nothing else is installed. A
  program that listens on a port is something to run deliberately, which is why
  the defaults are loopback and a key is mandatory beyond it.
* The page is plain DOM code. It is small enough that a framework would cost
  more than it saves, and it needs no build step, so CI needs no Node.js.
* An in-app server on a phone is reachable by other apps on that phone; the
  per-launch key and the Host and Origin checks are what stop them.
* Music plays in the active page, which can be in a browser on another
  computer; the program, the microphone and the daemon are on the machine that
  runs `mrmanatee`. The hand-off fallback opens a link on the machine that
  runs the program.
* Whether music may start with no click is decided by each browser (ADR 0004,
  README); the program opens its own window with sound allowed for the
  browsers that document a switch, and otherwise says which single click is
  needed.

## Libraries considered for the pieces around the UI

| Need | Chosen | Rejected and why |
|---|---|---|
| HTTP client | reqwest 0.12 with rustls (ring, bundled roots) | reqwest 0.13: its default TLS stack needs a C toolchain (aws-lc) and, on Android, platform verifier glue. ureq: no multipart support, which the transcription upload needs |
| HTTP server | axum 0.8 | see above |
| Audio capture and playback | cpal 0.18 (Apache-2.0) | rodio: playback only. Platform APIs by hand: five backends to maintain |
| Resampling | rubato 5 (MIT OR Apache-2.0) | samplerate: binds a C library. dasp: no band-limited resampler |
| Voice activity | earshot 2 (MIT OR Apache-2.0) | webrtc-vad: binds C code. silero via ONNX: a second inference runtime |
| WAV | hound (Apache-2.0) | none needed |
| Phonetic comparison | rphonetic 4 (Apache-2.0) | own implementation |
| Random access keys | getrandom 0.3 (MIT OR Apache-2.0) | reading `/dev/urandom` by hand does not work on Windows |
| Opening the default browser | open 5 (MIT) | `webbrowser` is similar; `open` was already in use and covers the same three systems |
| Start at login | auto-launch 0.5 (MIT): launch agent on macOS, XDG autostart entry on Linux, registry `Run` key on Windows | the three mechanisms written by hand: three code paths to maintain and test, which the crate already covers. Version and licence checked with `cargo info auto-launch` and `cargo deny` |
| JNI on Android | jni 0.21 (MIT OR Apache-2.0), ndk-context 0.1 | hand-written FFI. jni 0.22 is out but cpal already pulls it in; 0.21 has the API this code was written against, at the price of two versions in the tree |
| Mock HTTP in tests | wiremock | httpmock: no practical difference |
| Command line | clap 4 | none needed |
| Config format | toml | none needed |
| Android Rust build | cargo-ndk 4 (Apache-2.0 OR MIT) | hand-set linker variables |
| iOS project generation | XcodeGen (MIT) | a hand-written `project.pbxproj` |

## Sources

* `cargo info axum jni getrandom actix-web tiny_http rouille slint` (2026-12-17).
* llmman `docs/webui.md`, `docs/api.md` (Authentication, CORS), `docs/configuration.md`, `docs/android.md` in the local checkout (read 2026-12-17).
* https://developer.android.com/privacy-and-security/security-config (fetched 2026-12-17).
* https://developer.apple.com/documentation/bundleresources/information-property-list/nsapptransportsecurity/nsallowslocalnetworking (fetched 2026-12-17).
