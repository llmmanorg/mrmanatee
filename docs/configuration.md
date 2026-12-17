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
tts_model = ""                  # optional: spoken replies through /v1/audio/speech
timeout_secs = 120

[music]
youtube_api_key = ""            # optional, your own YouTube Data API v3 key

[audio]
listen_on_start = true          # `mrmanatee serve` starts hands-free listening

[server]                        # the web UI and API; applies at the next start
bind = "127.0.0.1"              # any other address needs access_key
port = 17480
access_key = ""                 # `mrmanatee gen-key` makes one
allowed_hosts = []              # extra Host names, `*` matches any substring
allowed_origins = []            # extra Origins, `*` matches any substring
```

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
(run on 2026-12-17 against a real llmman 0.1.729 on a 16-thread CPU without a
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
