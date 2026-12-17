# ADR 0001: The program, its web UI and how it is packaged on five platforms

Status: accepted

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
  `http://127.0.0.1:<port>/#key=<key>` in a `WebView`. A second JNI hook
  performs the documented play-from-search intent (ADR 0004).
* iOS (`ios/`): `AppDelegate` and a `WKWebView` (Swift) start the same server
  through a C function exported by a static library (`libmrmanatee_mobile.a`,
  linked by path because the crate also builds a dynamic library for Android;
  arm64 only, so the Intel simulator architecture is excluded), ask for microphone
  access, and open the YouTube Music link with `UIApplication.open`.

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
  CSS and about 380 lines of JavaScript, no bundler, no package manager) and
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
7. `Content-Security-Policy` (own scripts and styles only, `frame-ancestors
   'none'`, `base-uri 'self'`), `X-Frame-Options: DENY`, `nosniff` and
   `no-referrer` on every response.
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
* Playback hand-off happens on the machine that runs the program: with a
  browser on another computer, music opens on the computer that runs
  `mrmanatee`, not in the browser that shows the page.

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
