# ADR 0003: llmman pipeline and model choice

Status: accepted

## Context

Requirements: llmman interprets every command. The intended pipeline sends
speech to `/v1/audio/transcriptions`, the transcript to
`/v1/chat/completions` with schema-constrained JSON, and the result is a typed
intent; a different llmman-only pipeline is allowed if the numbers justify it.
The machine for these measurements has 16 CPU threads and no usable GPU, so
only small models were considered. llmman 0.1.729 was used (`llmman
--version`), started as a throwaway instance with its own model directory and
`LLMMAN_RUNTIME=bin`.

## Options compared

All numbers were measured between 2026-12-17 22:15 UTC and 2026-12-18 03:20 UTC
with llmman 0.1.729 on a 16-thread CPU without a GPU, on a machine that was also
running other people's jobs (load average from 10 to well over 100), except
where a sentence says plainly that it is an older measurement.

### Speech to text

| Model (llmman reference) | Result |
|---|---|
| `hf.co/handy-computer/canary-1b-v2-gguf:Q4_K_M` (CC-BY-4.0) | works. Answered by llmman's own speech worker. Mean 412 ms per clip of 2 to 4 seconds over 40 clips, word error rate 13 of 245 reference words (5.3 %) on synthetic speech |
| `hf.co/nvidia/nemotron-speech-streaming-en-0.6b` | does not load in llmman 0.1.729: the request is sent to the inference server llmman starts, which answers "unknown model architecture: 'asr'". llmman's documentation describes a worker for this model, so a newer llmman may run it; this one does not |
| `hf.co/handy-computer/canary-180m-flash-gguf` | does not load in llmman 0.1.729: "decoder: files with an encoder-decoder projection are not supported yet" |
| `hf.co/ggml-org/Voxtral-Mini-3B-2507-GGUF:Q4_K_M` (an audio-capable chat model, so also a candidate for a one-model pipeline) | does not transcribe in llmman 0.1.729. With the context limited to 8192 tokens (`LLMMAN_CONTEXT_LENGTH=8192`, one slot; at the default context the server held 18 GB in an earlier attempt) the first request to `/v1/audio/transcriptions` took 40.3 s including the model load and returned an invented text about a play from the 1880s; the second took 2.4 s and answered "I'm unable to transcribe audio without a tool or a direct audio input". Sending the clip to `/v1/chat/completions` as an `input_audio` part with the instruction to transcribe returned "I'm sorry, but I can't assist with that." both times (11.8 s, then 1.0 s). The server process held 5.9 GB resident |

A single audio-capable chat model was therefore not pursued: on this llmman it
did not produce a transcript at all, and even a working one would pay a
multi-second prompt for the audio, against 0.4 s for the dedicated recogniser.

### Interpretation

Both models run in llmman's GGUF backend with `response_format` of type
`json_schema` (strict) and Qwen3 thinking switched off through
`chat_template_kwargs`. 69 typed commands (`tests/fixtures/intents.json`: 24
music requests of five kinds, 37 player commands and 8 requests that are neither)
were scored on the exact skill and slots after the grounding step described below.

| Model | Correct | Median latency per request | Max |
|---|---|---|---|
| `hf.co/unsloth/Qwen3-1.7B-GGUF:Q4_K_M` (Apache-2.0) | 63 of 69 | 1803 ms | 2625 ms |
| `hf.co/unsloth/Qwen3-0.6B-GGUF:Q4_K_M` (Apache-2.0) | 44 of 69 | 1594 ms | 3492 ms |

(Measured on 2026-12-18 between 03:12 and 03:18 UTC, with the live test
`intent_accuracy`; the 0.6B row uses `MRMANATEE_TEST_CHAT_MODEL`, and that test
fails below 70 %, as it did for that model.)

The six misses of the 1.7B model are all music requests with a different slot
split than expected, for example "play Imagine" read as an artist and not a
song, "Abbey Road" read as a song and not an album, and "Bach cello suites" read
as an artist. In every one of them the words that reach YouTube Music are the
same, because the search text is built from all slots, so the result is
unchanged. The 0.6B model also fills slots twice or not at all and refuses or
misreads nine player commands ("turn it down", "make it quieter", "volume 75
percent" read as louder), which does change what happens, so it was rejected
despite being faster.

First use after start is slower because llmman loads the model (about 5 to 7
seconds for the chat model; the recogniser loads in about a second).

## Decision

1. Utterance (WAV, 16 kHz mono 16 bit) to `/v1/audio/transcriptions` with
   Canary 1B v2 (Q4_K_M), `response_format=json`.
2. The transcript, minus the wake phrase, to `/v1/chat/completions` with
   Qwen3-1.7B (Q4_K_M), temperature 0, schema-constrained JSON, a system
   prompt that is generated from the skill catalog, with worked examples.
3. **Grounding** (`mrmanatee-core::intent`): a slot value survives only if each
   of its words was said in the command (one letter of difference allowed in
   words of five letters or more, and then the spoken word replaces the model's
   spelling). This corrected a real failure of the first prompt, where the
   model answered "play Nirvana" with an invented album "The Bends" and song
   "In the End". If the model returns nothing usable for a play request, the
   words after "play" become a free-text query.
4. The result is a typed `Intent`: `music.play` with artist, song, album,
   playlist, query; `playback.control` with a command (pause, resume, stop,
   next, previous, volume_up, volume_down, set_volume, mute, unmute,
   whats_playing) and a level for set_volume; or `none`. Skills implement the
   `Skill` trait; the catalog builds both the prompt and the JSON schema from
   the skills it is given (the player commands were added as a second skill
   without touching the pipeline). Every example in the prompt is written out
   with all slots, nulls included, so the one flat schema stays unambiguous.
   A spoken level ("thirty", "forty five", "half", "30%") is read in Rust, from
   the model's `level` slot or, failing that, from the transcript; a command
   name the model invents becomes "not supported".

### Spoken replies

Replies go through llmman's `/v1/audio/speech` with the model set as
`tts_model` (a WAV file comes back; the page plays it). Without a model, or
when the request fails, three distinct earcons stand in (done, error, needs
attention). Measured on 2026-12-18 at 03:17 UTC against llmman 0.1.729 on the 16-thread CPU
(no GPU), `hf.co/ggml-org/Soprano-1.1-80M-GGUF`, a 2 to 4 word reply
("Volume 30 percent.", "Paused.", "Now playing Sintel.", "Volume 55 percent."):
0.69 s for the first request of that measurement, then 0.08 to
0.19 s each, for a mono 32 kHz WAV of 0.7 to 1.8 s. These are the times for
llmman to return the file; no sound was played, since the machine has no audio
device. An older measurement (2026-12-17, with other models loading at the same
time) had given 9.5 s and 3.9 s for the same kind of sentence; the numbers
above are the ones to expect on an otherwise idle machine. It is the one speech model of llmman that loaded here, so it is the
recommendation; leave `tts_model` empty to rely on the earcons, which play at
once and need no model. The page starts playing a reply only once
the audio has arrived, and lowers the music for exactly the length of the
reply.

End to end, the test clip "Mr. Manatee, play Nirvana" went from utterance to
resolved action in 2.8 s, 3.1 s and 2.8 s in three separate runs of the
`spoken_mr_manatee_play_nirvana...` test (transcription plus interpretation)
with both models already loaded, and in 3.6 s inside the full live run. All
figures in this ADR were measured on 2026-12-18 between 03:12 and 03:18 UTC
(`cargo test -p mrmanatee-engine --test live_llmman -- --ignored --nocapture
--test-threads 1`), with llmman 0.1.729 on 16 CPU threads without a GPU, on a
host that also ran other people's jobs, so the times are noisy.

## Accuracy of the player commands

`tests/fixtures/intents.json` has 69 typed cases: 24 music requests, 37 player
commands (pause, resume, stop, next, previous, louder, quieter, set volume to a
spoken or written level, mute, unmute, what is playing, in several phrasings)
and 8 requests that are neither. The live test `intent_accuracy` runs them
against a real llmman (Qwen3-1.7B Q4_K_M, 2026-12-18):
**63 of 69 correct, median 1.8 s, maximum 2.6 s per interpretation**. All 37
player commands and all 8 "not supported" requests were right; the 6 misses are
music requests where the model split title and artist differently from the
expectation (for example "play Abbey Road by The Beatles" read as artist only,
not album). An older run (2026-12-17, before the check described next was added and on
an earlier, smaller version of the fixture file, 67 cases) scored 56 of 67:
the model answered "turn off the kitchen lights" with mute, "what is the
weather like today" with what is playing and "set a timer for ten minutes" with
volume 10. The fix is in Rust: a player command is accepted only when the
command contains a word that can mean it (`cues` in `mrmanatee-core::intent`,
with unit tests), so those three come back as "not supported". The cost is that
an unusual phrasing with none of the cue words is refused too ("keep playing"
needed an example and the cue "keep").

## Consequences

* Defaults point at models that were pulled and measured:
  `hf.co/handy-computer/canary-1b-v2-gguf:Q4_K_M` and
  `hf.co/unsloth/Qwen3-1.7B-GGUF:Q4_K_M` (about 1.3 GB in total). Both are
  settings.
* The speech model list depends on the llmman version. A newer llmman may
  support the streaming recogniser, which is a settings change, not a code
  change.
* The Canary model is licensed CC-BY-4.0 (attribution: NVIDIA, converted to
  GGUF by handy-computer); Mr. Manatee does not bundle or redistribute it.
* The test clips are generated with llmman's speech endpoint and the Soprano
  1.1 80M model (Apache-2.0), so committing them is allowed.
