#!/usr/bin/env python3
"""Synthesises the playback command clips with llmman's own speech endpoint.

  scripts/make-command-clips.py --llmman http://127.0.0.1:17434

Uses sox for the conversion to 16 kHz mono 16 bit (any other converter, such as
`mrmanatee convert`, gives the same result; pass it with --cli).

Writes tests/fixtures/clips/cmd-*.wav (16 kHz mono). Every spoken text is
listed here; nothing is sampled from recordings of people or music.
"""
import argparse, json, os, subprocess, tempfile, urllib.request

COMMANDS = {
    "pause": "Mr. Manatee, pause the music.",
    "resume": "Mr. Manatee, resume.",
    "next": "Mr. Manatee, skip to the next song.",
    "previous": "Mr. Manatee, go back to the previous song.",
    "volume-up": "Mr. Manatee, turn the volume up.",
    "volume-down": "Mr. Manatee, turn the volume down.",
    "set-volume": "Mr. Manatee, set the volume to thirty.",
    "mute": "Mr. Manatee, mute.",
    "unmute": "Mr. Manatee, unmute.",
    "whats-playing": "Mr. Manatee, what is playing?",
    "stop": "Mr. Manatee, stop.",
    "play-fixture": "Mr. Manatee, play some open movie music.",
}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--llmman", default="http://127.0.0.1:17434")
    ap.add_argument("--model", default="hf.co/ggml-org/Soprano-1.1-80M-GGUF:latest")
    ap.add_argument("--cli", default=None)
    ap.add_argument("--out", default=os.path.join(os.path.dirname(__file__), "..", "tests", "fixtures", "clips"))
    a = ap.parse_args()
    manifest = []
    for slug, text in COMMANDS.items():
        req = urllib.request.Request(
            a.llmman + "/v1/audio/speech",
            data=json.dumps({"model": a.model, "input": text, "response_format": "wav"}).encode(),
            headers={"content-type": "application/json"},
        )
        wav = urllib.request.urlopen(req, timeout=180).read()
        with tempfile.NamedTemporaryFile(suffix=".wav") as raw:
            raw.write(wav)
            raw.flush()
            dest = os.path.join(a.out, f"cmd-{slug}.wav")
            if a.cli:
                subprocess.run([a.cli, "convert", raw.name, dest], check=True, stdout=subprocess.DEVNULL)
            else:
                subprocess.run(["sox", raw.name, "-r", "16000", "-c", "1", "-b", "16", dest], check=True)
        manifest.append({"file": f"cmd-{slug}.wav", "text": text})
        print(slug, text)
    with open(os.path.join(a.out, "commands.json"), "w") as f:
        json.dump({"voice": "llmman /v1/audio/speech, model " + a.model, "clips": manifest}, f, indent=1)


main()
