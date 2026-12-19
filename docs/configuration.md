# Configuration

Mr. Manatee reads one TOML file. The settings screen edits it; you can also
edit it by hand and restart. A missing file means all defaults.

| Platform | Location of `config.toml` |
|---|---|
| Linux | `~/.config/mrmanatee/config.toml` |
| macOS | `~/Library/Application Support/mrmanatee/config.toml` |
| Windows | `%APPDATA%\mrmanatee\config.toml` |
| Android, iOS | the app's private storage, edited through the settings screen only |

`MRMANATEE_CONFIG=/path/to/config.toml` (or `--config`) overrides the location
on desktop. The file can hold API keys, so it is written readable by its owner
only on Linux and macOS.

```toml
[wake]
phrase = "Mr. Manatee"          # the default

[llmman]
base_url = "http://127.0.0.1:17434"
api_key = ""                    # optional, sent as a bearer key
speech_model = "hf.co/handy-computer/canary-1b-v2-gguf:Q4_K_M"
chat_model = "hf.co/unsloth/Qwen3-1.7B-GGUF:Q4_K_M"
tts_model = ""                  # speech model for spoken replies (/v1/audio/speech);
                                # empty: replies are short distinct sounds
timeout_secs = 120

[music]
playback = "embedded"           # "embedded": YouTube's player inside the page (default)
                                # "handoff": ask the YouTube Music client to play
youtube_api_key = ""            # your own YouTube Data API v3 key; needed to search
terms_accepted = false          # YouTube terms and privacy notice accepted (page asks once)
volume_step = 10                # "louder" / "quieter", in percent
duck_percent = 20               # music volume while the assistant listens or speaks
queue_size = 10                 # items fetched by the one search per request (1 to 25)
# youtube_api_base = ""         # tests and demos only: serve the API from a labelled fixture

[ui]
open_on_start = false           # open the page when the program starts
launch = "app"                  # how the program opens the page: "app" is a browser window
                                # with sound allowed (Chromium family switch, Firefox
                                # profile), "default" is the default browser

[audio]
listen_on_start = true          # `mrmanatee serve` starts hands-free listening
listen_while_playing = true     # while the player plays, listen in overlapping windows so that
                                # the wake phrase works over singing; false waits for silence,
                                # which music with a voice never gives (ADR 0002)

[server]                        # the web UI and API; applies at the next start
bind = "127.0.0.1"              # any other address needs access_key
port = 17480
access_key = ""                 # `mrmanatee gen-key` makes one
allowed_hosts = []              # extra Host names, `*` matches any substring
allowed_origins = []            # extra Origins, `*` matches any substring
```

### Playback

* `playback = "embedded"` (default): "play X" makes one YouTube Data API
  search, builds a queue from embeddable results and plays it in the player on
  the page; pause, resume, stop, next, previous, volume up and down, set
  volume, mute, unmute and "what is playing" are voice commands (and work as
  typed commands) that act on that player.
* Without `youtube_api_key` no search is possible: the program says so, shows
  where to set the key and opens a YouTube Music search instead (the
  hand-off). `playback = "handoff"` always does that.
* Until `terms_accepted` is true (the page asks once, or run
  `mrmanatee accept-terms`) the program does not play in the page. A missing
  key is reported before that: with no `youtube_api_key` the program gives the
  no-key notice and the hand-off whether or not the terms were accepted (a
  fresh installation does exactly this), because the hand-off uses neither the
  embedded player nor the Data API. The terms are asked for when a key is set
  and a play in the page would otherwise happen.
* Spoken replies: set `tts_model` to a speech model of llmman. The reply text
  is sent to llmman's `/v1/audio/speech`, played by the page that plays the
  music, and the music is lowered to `duck_percent` meanwhile. Without a model
  the replies are three distinct short sounds: done, error and "needs
  attention". When llmman itself cannot be reached no speech can be made, so an
  error is signalled with the error sound and shown on the page.
* The music is also lowered to `duck_percent` while a request is captured and
  restored when it is done. While the player plays, speech alone does not start
  a capture (it may be the singing): the music is lowered once the wake phrase
  was heard, or for push to talk (see `listen_while_playing` and ADR 0002).

Other commands: `mrmanatee open` opens the page in a browser window with sound
allowed (see the README), `mrmanatee accept-terms`, and `mrmanatee autostart
enable|disable|status` to start the program when you log in.

Command line options override the file for one run: `--bind`, `--port`,
`--access-key` (or `MRMANATEE_ACCESS_KEY`), `--allowed-host`,
`--allowed-origin`, `--no-listen`, `--llmman-url`, `--wake-phrase` and others;
`mrmanatee --help` lists them.

## The wake phrase

The default is "Mr. Manatee". The settings screen offers these presets, and a
free-text field for any other phrase of your own:

* Mr. Manatee
* Alexa
* Hey Google
* OK Google
* Hey Siri
* Computer

The presets are only words you can choose. They imply no connection with any
other product, and the app, the package and the branding stay Mr. Manatee
whatever phrase is set. Choosing a phrase that a device's built-in assistant
also listens for will wake both.

How it behaves:

* A change is applied as soon as you save it, without a restart, and is kept
  in `config.toml`. The old phrase stops waking the app at once.
* Natural spoken variants match: "Mister Manatee", "Mr Manatee", a recogniser
  dropping the full stop or splitting a word. Matching is done on the text that
  llmman returns for each utterance (see
  [ADR 0002](adr/0002-wake-phrase-and-audio-gating.md)).
* The phrase must come first: "Mr. Manatee, play Nirvana" works, "tell
  Mr. Manatee to play Nirvana" does not.
* A phrase needs at least four letters and at most five words.
* If you say only the phrase, the next utterance within 8 seconds is taken as
  the command.

### Measured behaviour

Counts from `cargo test -p mrmanatee-engine --test live_llmman -- --ignored`
(run on 2026-12-18 against a real llmman 0.1.729 on a 16-thread CPU without a
GPU, with the default models), on 40 synthetic clips made
with llmman's speech endpoint (one synthetic voice, clean audio, no noise).
Each phrase is scored against all 40 clips: its own 10 are the positives and
the other 30 are the negatives (the other two phrases' commands and 10 ordinary
sentences, including one that contains the word "manatee" and one with
"play some music" and no phrase).

| Phrase | Woke on its own 10 clips | False wakes on the other 30 |
|---|---|---|
| Mr. Manatee (default) | 10 | 0 |
| Alexa (preset) | 10 | 0 |
| Sunny Lagoon (free text) | 10 | 0 |

Word error rate of the speech model on these clips: 13 errors in 245 words
(5.3 %). These numbers do not predict accuracy with real voices, rooms and
microphones.
