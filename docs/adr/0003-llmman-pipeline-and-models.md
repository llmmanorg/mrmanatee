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

All numbers were measured on 2026-12-17 with llmman 0.1.729 on a 16-thread CPU
without a GPU.

### Speech to text

| Model (llmman reference) | Result |
|---|---|
| `hf.co/handy-computer/canary-1b-v2-gguf:Q4_K_M` (CC-BY-4.0) | works. Answered by llmman's own speech worker. Mean 347 ms per clip of 2 to 4 seconds over 40 clips, word error rate 13 of 245 reference words (5.3 %) on synthetic speech |
| `hf.co/nvidia/nemotron-speech-streaming-en-0.6b` | does not load in llmman 0.1.729: the request is sent to the inference server llmman starts, which answers "unknown model architecture: 'asr'". llmman's documentation describes a worker for this model, so a newer llmman may run it; this one does not |
| `hf.co/handy-computer/canary-180m-flash-gguf` | does not load in llmman 0.1.729: "decoder: files with an encoder-decoder projection are not supported yet" |
| `hf.co/ggml-org/Voxtral-Mini-3B-2507-GGUF:Q4_K_M` (an audio-capable chat model, so also a candidate for a one-model pipeline) | does not transcribe in llmman 0.1.729. With the context limited to 8192 tokens (`LLMMAN_CONTEXT_LENGTH=8192`, one slot; at the default context the server held 18 GB in an earlier attempt) the first request to `/v1/audio/transcriptions` took 40.3 s including the model load and returned an invented text about a play from the 1880s; the second took 2.4 s and answered "I'm unable to transcribe audio without a tool or a direct audio input". Sending the clip to `/v1/chat/completions` as an `input_audio` part with the instruction to transcribe returned "I'm sorry, but I can't assist with that." both times (11.8 s, then 1.0 s). The server process held 5.9 GB resident |

A single audio-capable chat model was therefore not pursued: on this llmman it
did not produce a transcript at all, and even a working one would pay a
multi-second prompt for the audio, against 0.35 s for the dedicated recogniser.

### Interpretation

Both models run in llmman's GGUF backend with `response_format` of type
`json_schema` (strict) and Qwen3 thinking switched off through
`chat_template_kwargs`. 30 typed commands (`tests/fixtures/intents.json`: 24
music requests of five kinds and 6 requests that are not music) were scored on
the exact slots after the grounding step described below.

| Model | Correct | Median latency per request | Max |
|---|---|---|---|
| `hf.co/unsloth/Qwen3-1.7B-GGUF:Q4_K_M` (Apache-2.0) | 26 of 30 | 1119 ms | 1225 ms |
| `hf.co/unsloth/Qwen3-0.6B-GGUF:Q4_K_M` (Apache-2.0) | 22 of 30 | 617 ms | 757 ms |

The four misses of the 1.7B model are slot confusions, for example "play
Imagine" read as an artist and not a song, "Abbey Road" read as a song and not
an album, and "Bach cello suites" read as a song. In every one of them the
words that reach YouTube Music are the same, because the search text is built
from all slots, so the hand-off is unchanged. The 0.6B model also drops words
(it lost "Hotel California" and "Lithium" as songs), which does change the
search, so it was rejected despite being twice as fast.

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
4. The result is a typed `Intent` (`music.play` with artist, song, album,
   playlist, query, or `none`). Skills implement the `Skill` trait; the
   catalog builds both the prompt and the JSON schema from the skills it is
   given, so a new skill does not touch the pipeline.

Spoken replies (`/v1/audio/speech`) are optional: set a speech model in the
settings. Without one the reply is shown as text.

End to end, the test clip "Mr. Manatee, play Nirvana" went from utterance to
resolved action in 2.6 seconds in the
`spoken_mr_manatee_play_nirvana...` test (transcription plus interpretation,
models already loaded for the chat model). All figures in this ADR were
measured on 2026-12-17 (`cargo test -p mrmanatee-engine --test live_llmman --
--ignored --nocapture --test-threads 1`), with llmman 0.1.729 on 16 CPU threads
without a GPU.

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
