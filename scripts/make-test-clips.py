#!/usr/bin/env python3
"""Synthesises the test clips with llmman's own speech endpoint.

Needs a running llmman with a text to speech model pulled (default
hf.co/ggml-org/Soprano-1.1-80M-GGUF) and the mrmanatee binary for the
conversion to 16 kHz mono.

  scripts/make-test-clips.py --llmman http://127.0.0.1:17434 --cli path/to/mrmanatee

Writes tests/fixtures/clips/*.wav and manifest.json. Every spoken text is
written here; nothing is sampled from recordings of people or music.
"""
import argparse, json, os, subprocess, tempfile, urllib.request

PHRASES = {"mr-manatee": "Mr. Manatee", "alexa": "Alexa", "sunny-lagoon": "Sunny Lagoon"}

COMMANDS = [
    "play Nirvana",
    "play Bohemian Rhapsody by Queen",
    "play the album Rumours by Fleetwood Mac",
    "play some relaxing jazz",
    "play my workout playlist",
    "play songs by Taylor Swift",
    "play Daft Punk",
    "play Blue in Green by Miles Davis",
    "play some classical piano",
    "play Abbey Road by The Beatles",
]

NEGATIVES = [
    "What is the weather like today",
    "play Nirvana",
    "Turn off the kitchen lights",
    "I think we should leave at noon",
    "Please pass the salt",
    "Dinner will be ready in ten minutes",
    "Did you see the match last night",
    "The manatee is a gentle animal",
    "Hello there, how are you",
    "Can you play some music",
]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--llmman", default="http://127.0.0.1:17434")
    ap.add_argument("--model", default="hf.co/ggml-org/Soprano-1.1-80M-GGUF:latest")
    ap.add_argument("--cli", required=True)
    ap.add_argument("--out", default=os.path.join(os.path.dirname(__file__), "..", "tests", "fixtures", "clips"))
    a = ap.parse_args()
    os.makedirs(a.out, exist_ok=True)
    items = []
    for slug, phrase in PHRASES.items():
        for i, cmd in enumerate(COMMANDS):
            items.append((f"pos-{slug}-{i:02d}", f"{phrase}, {cmd}.", {"kind": "positive", "phrase_slug": slug, "phrase": phrase, "command": cmd}))
    for i, text in enumerate(NEGATIVES):
        items.append((f"neg-{i:02d}", f"{text}.", {"kind": "negative"}))
    manifest = []
    for name, text, meta in items:
        req = urllib.request.Request(
            a.llmman + "/v1/audio/speech",
            data=json.dumps({"model": a.model, "input": text, "response_format": "wav"}).encode(),
            headers={"content-type": "application/json"},
        )
        wav = urllib.request.urlopen(req, timeout=120).read()
        with tempfile.NamedTemporaryFile(suffix=".wav") as raw:
            raw.write(wav)
            raw.flush()
            subprocess.run([a.cli, "convert", raw.name, os.path.join(a.out, name + ".wav")], check=True, stdout=subprocess.DEVNULL)
        manifest.append({"file": name + ".wav", "text": text, **meta})
        print(name, text)
    with open(os.path.join(a.out, "manifest.json"), "w") as f:
        json.dump({"voice": "llmman /v1/audio/speech, model " + a.model, "clips": manifest}, f, indent=1)


main()
