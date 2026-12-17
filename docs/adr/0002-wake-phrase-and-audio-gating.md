# ADR 0002: Wake phrase and audio gating

Status: accepted

## Context

Requirements:

1. The wake phrase is a setting: "Mr. Manatee" by default, a list of presets,
   and any phrase the user types.
2. A change must take effect without reinstalling, on all five platforms,
   without training or shipping a model per phrase.
3. Natural variants ("Mister Manatee", "Mr Manatee") must work.
4. No SDK that needs a vendor access key or account may detect the phrase,
   because every dependency must be compatible with shipping an Apache-2.0 app.
5. Only llmman may interpret commands; a small on-device gate that decides when
   to send audio to llmman is allowed.

## Options compared

| Option | Arbitrary phrase without training | Licence / cost | Verdict |
|---|---|---|---|
| Vendor wake word SDK with per-phrase models (Picovoice Porcupine and similar) | no, a model per phrase, trained on the vendor's service | needs an access key and account | rejected: breaks requirement 4 |
| Wake word engines trained from recordings (rustpotter 3.0.2, Apache-2.0, and similar) | no, the user would record samples for each phrase | permissive | rejected: contradicts "type a phrase and it works" |
| Open-vocabulary keyword spotting with an on-device speech model (sherpa-onnx 2.0.4, Apache-2.0, Vosk) | yes, with a tokenised keyword list | permissive, but needs an ONNX runtime or a second recogniser plus a model on each of five platforms | not evaluated: it would add a second native inference stack to every platform, and the llmman-based design below met the bar when measured |
| VAD gate, then llmman transcription of every utterance, then text matching of the phrase | yes, it is only text | VAD: earshot 2.0.0 (MIT OR Apache-2.0), phonetic matching: rphonetic 4 (Apache-2.0) | chosen |

## Decision

1. **Gate** (`mrmanatee-audio::gate`): earshot, a pure Rust voice activity
   detector working on 16 ms frames of 16 kHz audio, cuts the microphone
   stream into utterances (pre-roll 320 ms, ends after 700 ms of silence,
   bursts under 250 ms dropped, cut at 15 s). It recognises no words.
2. **Transcription**: each utterance is encoded as 16 kHz mono 16 bit WAV and
   sent to llmman `/v1/audio/transcriptions` (ADR 0003).
3. **Wake matching** (`mrmanatee-core::wake`): the transcript is compared with
   the configured phrase on text. Words are lower-cased and stripped of
   punctuation, "Mr" is read as "Mister" and "OK" as "Okay", leading fillers
   are skipped, and the first N-1 to N+1 words are joined and compared with
   the joined phrase, so a phrase split or joined differently by the
   recogniser still matches. A match needs an edit distance of at most
   length/5 letters, or, for phrases of six letters or more, the same Double
   Metaphone code within two more edits. The phrase must be at the start of
   the utterance: "tell Mr. Manatee to play" does not wake the app. Phrases
   under four letters or over five words are refused when saved.
4. **After the phrase**: the rest of the transcript is the command. If only the
   phrase was said, the next utterance within 8 seconds is the command.
5. **Changing the phrase**: the settings screen (a `PUT /api/settings` to the
   program) writes the configuration file and the program builds a new engine;
   the listener asks for the current engine for every utterance, so the old
   phrase stops working at once.

## Evidence

Measured on 2026-12-17 with `cargo test -p mrmanatee-engine --test live_llmman -- --ignored`
against a real llmman 0.1.729 on a 16-thread CPU without a GPU (speech model
Canary 1B v2, Q4_K_M) on 40 synthetic
clips (10 spoken commands for each of three phrases, plus 10 other
sentences), all made with llmman's own speech endpoint and a single synthetic
voice. Every phrase was scored against all 40 clips, so the other phrases'
clips and the 10 sentences are the negatives:

| Phrase | Woke on spoken phrase | False wakes on the 30 others |
|---|---|---|
| default phrase | 10 of 10 | 0 of 30 |
| first preset (one word) | 10 of 10 | 0 of 30 |
| free-text phrase "Sunny Lagoon" | 10 of 10 | 0 of 30 |

The recogniser wrote "Mr Manatee" for nine of the ten default-phrase clips
and "Mr. Manatee" for one, sometimes with "plays" or "played" after it; all
matched. The counts are for clean synthetic speech from one voice. They say nothing about noise, accents or
distance; real microphones will be worse and the counts must not be read as a
field accuracy. `docs/configuration.md` has the counts and the transcripts.

## Consequences

* Privacy: with always-on listening, every utterance that the gate detects is
  sent to the configured llmman, not only the ones that contain the phrase.
  This is the price of arbitrary phrases without a second recogniser. The app
  shows when the microphone is live, stores no audio, and sends it nowhere
  else. Push to talk and the typed box need no always-on microphone.
* Cost: one transcription per utterance (mean 347 ms per clip in that measurement), so
  always-on listening is practical only against a llmman that is nearby and
  fast.
* A phrase that a device's own assistant also listens for will wake both. That
  is stated in the README.
* Very short or common phrases raise the false wake rate; the four letter
  minimum is a guard, not a guarantee.
