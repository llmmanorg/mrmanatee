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
   Metaphone code within two more edits. While the player is silent the phrase must be at the start of
   the utterance: "tell Mr. Manatee to play" does not wake the app (while the
   player plays, see the part below). Phrases
   under four letters or over five words are refused when saved.
4. **After the phrase**: the rest of the transcript is the command. If only the
   phrase was said, the next utterance within 8 seconds is the command.
5. **Changing the phrase**: the settings screen (a `PUT /api/settings` to the
   program) writes the configuration file and the program builds a new engine;
   the listener asks for the current engine for every utterance, so the old
   phrase stops working at once.

## Evidence

Measured on 2026-12-18 (03:12 to 03:15 UTC) with `cargo test -p mrmanatee-engine --test live_llmman -- --ignored`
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

Word error rate of the speech model on these clips was 13 errors in 245 words
(5.3 %), mean transcription time 412 ms per clip. The counts are for clean
synthetic speech from one voice. They say nothing about noise, accents or
distance; real microphones will be worse and the counts must not be read as a
field accuracy. `docs/configuration.md` has the same counts.

## While music plays through loudspeakers

Mr. Manatee plays music inside its page, so the microphone hears the player
through the room. An earlier version of this program, which waited for silence
to end an utterance whatever played, was measured on 2026-12-17 before this
section's design existed (an older measurement, kept here only for comparison
with the results below): with a synthetic voice in the playback, the wake phrase
was detected 6 of 6 times at -40 dB, 4 of 6 and 2 of 6 (two phrases) at -30 dB,
and 0 of 6 at -25 dB and at every louder level, although the speech model had
transcribed the phrase correctly. The cause: the voice gate hears the singing,
never sees the silence that ends an utterance, the phrase is then not the first
thing in one long utterance, and the phrase-first rule ignores it. Most music
has singing, so this had to be fixed inside the program. The program knows when
the player plays (the page reports the player state through the official API),
and uses that.

### Options compared

| Option | Verdict |
|---|---|
| Keep the silence-ended gate | Fails with any continuous voice: the older measurement above. |
| Bounded, overlapping listening windows while the player plays, instead of waiting for silence | Chosen. The cut points are on the audio clock, so a voice that never stops still yields a window every few seconds. |
| Accept the phrase anywhere in a window and take the command from the words after its last occurrence | Chosen, with the guards below. |
| Two stages: hearing the phrase lowers the player first, the command is then captured against quiet playback | Chosen for a bare phrase (the phrase and nothing after it in the window): the music is lowered and the next window, which holds only audio from after that moment, is the command. |
| Send less audio: only windows with voice in them, a long hop for steady voice, a short hop when someone speaks louder over it | Chosen (measured below). |
| Word timestamps from the speech model to cut the command out exactly | Not possible: the Canary model that loads in llmman 0.1.729 takes `response_format=json` only; the models that return word times (Nemotron) do not load. The command is cut at the end of its sentence instead. |
| Cancel the player's own sound from the microphone signal in the program | Not possible from here: it has no copy of what the player plays (reading the player's media is forbidden). See "Echo reduction" below. |
| A second recogniser or a wake word engine | Out of scope: llmman does all speech recognition. |

### Decision

1. **When**: the engine asks the player hub whether the player is playing or
   buffering (`Hub::is_playing`: an active page, not blocked, state playing or
   buffering) and the setting `audio.listen_while_playing` (default on). Otherwise
   the silence-ended gate of the first part of this ADR is used, unchanged.
2. **Windows** (`mrmanatee-audio::window`): the last 6 seconds of audio are the
   window. A window is handed out (a) 600 ms after a voice stops, if there was at
   least 250 ms of new voice, which is the usual end of a spoken request; (b)
   while voice continues, 1.5 s after voice began again, but only while the sound
   is rising above its median level of the last 20 s by 1.8 times in power (2.5 dB)
   for at least 400 ms, which is what a person speaking over steady music does, and when such a rise ends; (c) at the latest every 5 s while
   voice continues. A window needs 320 ms of voice in it and is never handed out
   for silence or for instrumental sound that the voice detector does not take
   for voice. The overlap (4.5 s or more between neighbouring windows) is longer
   than the phrase plus a short command, so one window holds a whole request
   wherever it falls. While llmman is busy the cutter is not waited for: only the
   newest due window is sent (older ones are dropped, so the cost cannot pile up).
3. **Phrase anywhere** (`WakeMatcher::find_anywhere`): the last occurrence of the
   phrase in the window's transcript is taken; the command is the rest, cut at the
   end of its first sentence (`first_sentence`, which knows "Mr.", "Dr." and the
   like), so that lyrics after the request do not become part of it. At the start
   of the transcript the tolerance is that of part 3 of the first decision; inside
   other speech only one edit in seven letters is tolerated and the sound-alike
   rule is off, because that is where singing can produce a match by chance.
4. **Command that may be cut off**: if the window does not end in quiet (a voice
   is still going), the command might have been cut by the end of the window. The
   player is lowered at once and the command is held for one more window, which
   is due 1.5 s after that and holds the whole request; if no further window arrives
   within 4 s the held command runs anyway.
5. **Bare phrase**: the player stays lowered for 8 s, the next windows hold only audio
   from after the phrase, and the first thing in them is the command; with no
   command the music comes back.
6. **False wake guards for a phrase found inside other speech**: the words after
   it must be able to be a request (a cue word check of a few words:
   `looks_like_command`), and the request that llmman reads from them must be a
   music request or a player command; anything else is dropped without a sound,
   without a reply and without lowering the music. A phrase at the very start of
   the transcript is treated as being addressed to the assistant and answered
   like before ("I can only play music for now").
7. **Lowering the player**: it is no longer lowered when the voice gate hears a
   voice while playing (that would keep the music down all the time with singing in
   it), only when the phrase was heard.
8. **Cost visible**: the program counts windows, seconds of audio sent and seconds
   spent waiting for transcription (`listen` in `/api/snapshot`).

### Measurement

`scripts/measure-playback-wake.py` mixes a spoken test clip into a long playback
bed at a given level and runs the file through the real program as it listens
while the player plays (`mrmanatee run --wav FILE --while-playing --dry-run`: the
window cutter, llmman transcription, phrase match anywhere in a window,
command interpretation through llmman; nothing is launched). Nothing is faked
except the audio. The audio clock drives the cutter, so the file is processed
faster than real time; the timers of the hold and bare phrase rules therefore run
on the audio clock in this measurement, and in real time in the program (the
browser check below runs them in real time).

* **Clips**: the 40 phrase clips and 10 negative sentences of
  `tests/fixtures/clips` (one synthetic voice, made with llmman's speech
  endpoint), 10 per phrase (the default phrase, the preset "Alexa", the free-text
  "Sunny Lagoon"), plus the spoken player commands. For a phrase, the
  other phrases' clips and the negative sentences are its negatives, so each
  clip is run against all three phrases.
* **Beds** (all synthetic, none is label music): `chords`, a looping chord
  progression of sine tones with tremolo and pink noise, instrumental; `vocals`, a
  synthetic voice reading sentences, a stand-in for a talk programme or rap;
  `song`, the chords with the voice pitched up and slowed on top, a stand-in
  for a song with a singer. Beds for false wakes, with no user speech in the
  trial: `lyrics-phrase` (sentences that contain a wake phrase and no command),
  `lyrics-near` (words that sound close to a phrase) and `lyrics-command`
  (sentences that contain a phrase followed by a command, read by the
  synthetic voice as part of the bed).
* **Level**: bed RMS relative to the RMS of the spoken clip. -20 dB is quiet
  background, 0 dB is as loud as the speaker, +6 dB is louder than the speaker.
* **Counts**: a positive trial `woke` when the program acted on the phrase
  (a command, or a bare phrase) and was `right` when what it resolved is the
  command in the clip. A false wake is any action on a trial whose clip does
  not hold the phrase, or on a bed alone.
* **Transcriptions**: every program run transcribes its own windows through
  llmman, so each of the three phrase runs on the same file is a separate set of
  transcriptions (the speech model does not return the identical text on every call,
  which is part of the spread in the tables).
* **Sample sizes differ by row** because the time was limited: the cells
  without a voice (none, chords) have 16, 10 and 10 positive trials for the
  three phrases (the default phrase includes 6 spoken player commands), the
  cells with a voice in the playback (vocals, song) have 10, 6 and 6 (4 player
  commands). Every cell lists its N.

### Results

Measured on 2026-12-17 22:20 UTC to 2026-12-18 02:40 UTC with the program built
from this tree (release build), llmman 0.1.729 (speech model Canary 1B v2 Q4_K_M,
chat model Qwen3-1.7B Q4_K_M) on a 16-thread CPU without a GPU. The machine was
shared with other people's jobs (load average from 10 to well over 100 during the
measurement), which slows it but does not change the counts. It had to be shortened because
of that load, so the rows differ in size: the `none` and `chords` rows have N =
16, 10, 10 (all clips of the three phrases, 6 spoken player commands among the 16),
the `vocals` and `song` rows have N = 10, 6, 6 (4 player commands), and only the
levels listed were run. The level -25 and the levels -15 and -5 were run for the
chords only; the song bed was not run at -40, -20 and 0 dB. Each phrase's
count is "woke / right": the program acted on the phrase / what it resolved was
the command in the clip. The false wake count adds up the trials of all three
phrases whose clip does not hold that phrase (other phrases' clips and the ten
negative sentences). The last two columns are the cost of listening in that cell:
windows sent to llmman per trial (a trial is a file of 20 to 25 seconds), and seconds of
audio sent per second of audio played.

| Playback | Level (dB) | Default phrase: woke / right of N | One-word preset: woke / right of N | Free text (Sunny Lagoon): woke / right of N | False wakes, all three phrases (trials) | Windows per trial | Audio sent / audio played |
|---|---|---|---|---|---|---|---|
| none |  | 16 / 16 of 16 | 10 / 10 of 10 | 10 / 10 of 10 | 0 of 102 | 1.7 | 0.56 |
| chords | -40 | 16 / 16 of 16 | 10 / 10 of 10 | 10 / 10 of 10 | 0 of 102 | 1.7 | 0.58 |
| chords | -30 | 16 / 15 of 16 | 10 / 10 of 10 | 10 / 10 of 10 | 0 of 102 | 1.7 | 0.57 |
| chords | -25 | 16 / 16 of 16 | 10 / 10 of 10 | 10 / 10 of 10 | 0 of 102 | 1.7 | 0.58 |
| chords | -20 | 16 / 15 of 16 | 10 / 10 of 10 | 10 / 10 of 10 | 0 of 102 | 1.8 | 0.6 |
| chords | -15 | 16 / 15 of 16 | 10 / 10 of 10 | 10 / 10 of 10 | 0 of 102 | 1.7 | 0.57 |
| chords | -10 | 16 / 16 of 16 | 10 / 10 of 10 | 10 / 10 of 10 | 0 of 102 | 1.7 | 0.58 |
| chords | -5 | 16 / 16 of 16 | 10 / 10 of 10 | 10 / 10 of 10 | 0 of 102 | 1.8 | 0.61 |
| chords | +0 | 16 / 16 of 16 | 10 / 10 of 10 | 10 / 10 of 10 | 0 of 102 | 2.1 | 0.68 |
| chords | +6 | 15 / 15 of 16 | 10 / 9 of 10 | 10 / 10 of 10 | 0 of 102 | 1.8 | 0.58 |
| vocals | -40 | 10 / 10 of 10 | 6 / 6 of 6 | 6 / 6 of 6 | 0 of 62 | 7.4 | 2.06 |
| vocals | -30 | 10 / 9 of 10 | 6 / 6 of 6 | 6 / 5 of 6 | 0 of 62 | 7.4 | 2.02 |
| vocals | -20 | 10 / 10 of 10 | 6 / 6 of 6 | 6 / 6 of 6 | 0 of 62 | 9.1 | 2.61 |
| vocals | -10 | 9 / 9 of 10 | 6 / 6 of 6 | 6 / 6 of 6 | 0 of 62 | 8.9 | 2.49 |
| vocals | +0 | 0 / 0 of 10 | 0 / 0 of 6 | 1 / 0 of 6 | 0 of 62 | 9.1 | 2.63 |
| vocals | +6 | 0 / 0 of 10 | 0 / 0 of 6 | 0 / 0 of 6 | 0 of 62 | 8.2 | 2.3 |
| song | -30 | 10 / 10 of 10 | 6 / 6 of 6 | 6 / 6 of 6 | 0 of 62 | 7.2 | 1.99 |
| song | -10 | 10 / 10 of 10 | 6 / 6 of 6 | 6 / 6 of 6 | 0 of 62 | 7.4 | 2.05 |
| song | +6 | 1 / 1 of 10 | 0 / 0 of 6 | 0 / 0 of 6 | 0 of 62 | 6.0 | 1.59 |

Playback alone, nobody speaking: two runs of each bed at each level, each run
tried with each of the three phrases (so a row is 6 trials; the number of windows is
per run). The `lyrics-*` beds are the ones made to contain phrases:

| Playback alone (nobody speaks) | Level (dB) | runs | false wakes (default / one-word preset / free text) | of which a bare phrase only (music lowered, nothing played or changed) | windows sent per run |
|---|---|---|---|---|---|
| chords | -30 | 2 | 0 / 0 / 0 | n/a | 0 |
| chords | -10 | 2 | 0 / 0 / 0 | n/a | 0 |
| chords | +0 | 2 | 0 / 0 / 0 | n/a | 3 |
| chords | +6 | 2 | 0 / 0 / 0 | n/a | 4 |
| lyrics-command | -20 | 2 | 2 / 2 / 0 | 0 / 0 / 0 | 15 |
| lyrics-command | +0 | 2 | 2 / 2 / 0 | 0 / 0 / 0 | 15 |
| lyrics-command | +6 | 2 | 2 / 2 / 0 | 0 / 0 / 0 | 15 |
| lyrics-near | -20 | 2 | 0 / 1 / 0 | 0 / 0 / 0 | 11 |
| lyrics-near | +0 | 2 | 0 / 1 / 0 | 0 / 0 / 0 | 12 |
| lyrics-near | +6 | 2 | 0 / 2 / 0 | 0 / 0 / 0 | 13 |
| lyrics-phrase | -20 | 2 | 2 / 2 / 2 | 2 / 0 / 0 | 19 |
| lyrics-phrase | +0 | 2 | 2 / 2 / 2 | 1 / 0 / 0 | 20 |
| lyrics-phrase | +6 | 2 | 2 / 2 / 2 | 2 / 0 / 0 | 18 |
| song | -30 | 2 | 0 / 0 / 0 | n/a | 12 |
| song | -10 | 2 | 0 / 0 / 0 | n/a | 12 |
| song | +0 | 2 | 0 / 0 / 0 | n/a | 12 |
| song | +6 | 2 | 0 / 0 / 0 | n/a | 12 |
| vocals | -30 | 2 | 0 / 0 / 0 | n/a | 11 |
| vocals | -10 | 2 | 0 / 0 / 0 | n/a | 20 |
| vocals | +0 | 2 | 0 / 0 / 0 | n/a | 19 |
| vocals | +6 | 2 | 0 / 0 / 0 | n/a | 21 |

Totals over the table above: 558 trials with the phrase in the clip, of which the
program acted in 492 and resolved the right command in 485; 1578 trials with a
clip that does not hold the phrase and 126 trials of a bed alone (72 of them
without lyrics), with 0 false wakes in the 1578 and 0 in the 72, and 34 in the
54 trials of the lyric beds (below). Split by what was playing, for the positives
(woke / right of N): no voice in the playback (none, chords at every level to +6 dB) 359 / 355 of 360;
a voice 10 dB or more quieter than the speaker (vocals from -40 to -10 dB, song
at -30 and -10 dB) 131 / 129 of 132; a voice as loud as the speaker or louder
(vocals at 0 and +6 dB, song at +6 dB) 2 / 1 of 66.

**False wakes.** Singing or talk that does not contain the phrase did not wake
the program in any trial: 0 of 1578 trials with a spoken clip that is not the
phrase over beds from none to +6 dB, and 0 of 72 trials of the chords, vocals and
song beds alone. The beds made to be hard do wake it, and this is the
remaining weakness (6 trials per phrase and bed, 3 levels times 2 runs):

* `lyrics-phrase`, sentences with a phrase and no command ("She sang about Mister
  Manatee swimming in the bay"): the default phrase acted in 6 of 6 trials, in 5 of
  them as a bare phrase only (the music was lowered for up to 8 seconds, then
  restored; nothing was played or changed). "Alexa" and "Sunny Lagoon" acted in 6
  of 6 trials each, as a request: in those windows the transcript began with the
  phrase ("Alexa on the shore and we danced until the morning"), which the program
  takes for someone addressing it, and what followed was answered with "I can only
  play music for now" or read as a music search. The guard for a phrase inside
  other speech (the words after it must be able to be a request) does not apply to
  a phrase at the start of a window or to a bare phrase.
* `lyrics-command`, a phrase followed by a command inside the lyrics ("Mister
  Manatee, pause the music"): the default phrase and "Alexa" acted in 6 of 6 trials
  each and carried the command out; "Sunny Lagoon" does not occur in that bed. A
  recording that says the phrase and a command cannot be told from a person.
* `lyrics-near`, words that sound close to a phrase ("Alex and Alexis", "Mister
  Manning"): "Alexa" acted in 4 of 6 trials, the default phrase and "Sunny Lagoon"
  in none. A short one-word phrase is the weak case; the longer phrases are safer.

What a user can do about it: choose a longer phrase, or set `listen_while_playing`
to false.

**Where it still breaks down, plainly.**

* A voice in the playback that is as loud at the microphone as the person
  speaking, or louder (0 dB and above): 2 of 66 detections. At 0 dB the speech
  model transcribes the window but not the phrase: the two voices overlap
  and the sung or spoken words win. This is the common case for music with
  singing played loudly, or a person speaking quietly from across the room.
  Lowering the music first cannot help because the phrase has to be heard before
  anything is lowered. In the real-time browser check the same happened: at
  0 dB, "pause" was carried out, "set the volume" and "next" were not within 90 s,
  and "previous" could not be tested validly after the failed "next".
* Commands that are cut by the end of a window or whose words are hidden: one
  "go back to the previous song" at -10 dB was not found, and "resume" was
  heard as "CV" or dropped three times against chords at -30, -20 and -15 dB.
  Seven positive trials acted but resolved a different command (the three "resume"
  cases are among them; another was "Alexa, please." in one window and "Alexa, play
  Daphne." in the next). They are 7 of 492 detections, spread over single cells of 6
  to 16 trials, so the table cannot say more than that such errors are rare.
* Time: the command is carried out 3 to 12 s after the end of speech with a
  voice bed (median 5.1 s over the eight real-time checks at -20 and -10 dB),
  against 3.2 to 4.5 s (mean 3.8 s) in the same browser check without a bed.
* Cost: see the next part. Music with a voice in it keeps llmman busy while it
  plays.
* Not measured: real music, a real room, real loudspeakers and microphones, other
  voices, more than one speaker, the song bed at -40, -20 and 0 dB, the vocals bed
  at -25, -15 and -5 dB.

**Cost while music plays** (nobody speaks; `scripts/measure-playback-wake.py`
and a 300 s bed at -10 dB, run through the program against llmman, llmman's CPU
time read from /proc every 2 s; the numbers include other jobs' noise but not
their CPU time, which is not part of llmman's process tree):

| Playback (nobody speaks) | Windows sent in 300 s | Audio sent per second played | llmman waiting time per window | llmman CPU seconds per second played |
|---|---|---|---|---|
| silence or chords | 0 | 0 | | 0 |
| song (chords with a voice) | 69 | 1.36 | 0.83 s | 1.40 |
| vocals (talk programme) | 119 | 2.35 | 0.87 s | 2.56 |
| vocals at -25 dB | 119 | 2.35 | 0.92 s | 2.68 |

In real time in the browser check (60 s of a voice bed at -10 dB, nobody
speaking) the program sent 29 windows (169 s of audio, 2.8 times the playing
time) and spent 24 s of every 66 s waiting for llmman, and llmman's process tree
used 182 CPU seconds, 2.8 cores on average on this 16-thread machine, so a host
that listens while a voice plays needs a llmman that can transcribe two to
three seconds of audio for every second of playing time. Without voice in the
playback the program sends nothing. With `listen_while_playing = false` the
program keeps the silence-ended gate while music plays: with a voice in the
playback that gate sends 15-second utterances in which the phrase is not first and
is ignored (the older measurement above), so the setting trades the cost for
losing the phrase over singing.


### Echo reduction: what exists, what was verified

The music plays in the browser, so the browser is the one place that has a copy
of what is being played. Whether a page that captures the microphone itself, with
the browser's own echo cancellation, would take the player's sound out of the
signal was looked up in the published sources on 2026-12-17:

* The W3C specification "Media Capture and Streams" defines the track constraint
  `echoCancellation` (a boolean, with the capability list `[true, false]` when a
  page may control it) and a capability list for sources that cannot cancel
  echo (`[false]`). MDN lists it under `MediaDevices.getSupportedConstraints()`
  as supported by browsers and as available in secure contexts only.
* The Chromium source (`media/base/media_switches.cc`, `media/media_options.gni`)
  has the feature `kChromeWideEchoCancellation`, enabled by default and built for
  Windows, macOS and Linux. Its comment says that when echo cancellation is
  requested for a microphone signal, "all audio playback going to a specific
  output device" is mixed in the audio service and cancelled. For Chromium on those
  three systems this is the documented reference signal, and it includes the
  page's own embedded player. The Chrome blog post of 2018 ("More native echo
  cancellation") adds that Chrome's software canceller uses an internal loopback
  of what is played out, that native cancellers on macOS and Windows are
  experimental and optional, and that Windows testing "hasn't been very
  promising".
* I found no equivalent statement for Firefox or Safari, and none for the web
  views of Android and iOS in this reading. Their behaviour is not claimed.

What this means for the product:

* It would be an additional capture path, not a replacement: the page asks the
  user for the microphone permission (a secure context: `http://127.0.0.1` counts
  as one), opens the stream with `echoCancellation: true`, and has to send the
  audio to the program, which is a new route and a second microphone user next to
  the program's own capture. The program's own capture has to stay, because it is
  what listens when no page is open, and a page that is closed, in the
  background or without the permission gives nothing.
* Its effect depends on the room, the loudspeakers and the operating system. It
  cannot be measured here: this host has no audio device, so there is no
  loudspeaker or microphone, only files. A simulated echo would measure the
  simulation.

Decision: **not implemented, NOT VERIFIED.** The design above works without it
(see the measurements), and the product does not depend on it. What a user gets
today without any code: a headset, or a speakerphone with its own echo
cancellation as the default input, or the echo-cancel module of PipeWire or
PulseAudio as the default source on Linux. On Android the audio source
`VOICE_COMMUNICATION` with `AcousticEchoCanceler` and on iOS the `voiceChat`
audio session mode exist; the shells here use neither, so neither is claimed.

## Consequences

* Privacy: with always-on listening, every utterance that the gate detects is
  sent to the configured llmman, not only the ones that contain the phrase.
  This is the price of arbitrary phrases without a second recogniser. The app
  shows when the microphone is live, stores no audio, and sends it nowhere
  else. Push to talk and the typed box need no always-on microphone.
* Cost: one transcription per utterance (mean 412 ms per clip in the 2026-12-18
  measurement above), and while the player plays a voice, about 1.4 to 2.4 seconds of
  audio per second played (see "Cost while music plays"), so always-on listening is
  practical only against a llmman that is nearby and fast.
* A phrase that a device's own assistant also listens for will wake both. That
  is stated in the README.
* Very short or common phrases raise the false wake rate; the four letter
  minimum is a guard, not a guarantee.
