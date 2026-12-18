#!/usr/bin/env python3
"""Wake detection and the command that follows, while sound plays (ADR 0002).

Each trial is one WAV file: a spoken test clip (tests/fixtures/clips) mixed
into a long playback bed at a given level, run through the real program as it
listens while the player plays (`mrmanatee run --wav F --while-playing`: the
overlapping-window cutter, llmman transcription, phrase match anywhere in a
window, command interpretation through llmman). Nothing is faked except the
audio, which is synthetic.

Beds (all synthetic; none is label music):
  chords   looping chord progression of sine tones with tremolo and noise
           (instrumental, no voice)
  vocals   a synthetic voice reading sentences (a talk programme or a rap)
  song     the chords with the voice pitched and slowed on top (a stand-in for
           a song with a singer)
  lyrics-* beds for false wakes (no user speech in the trial):
           lyrics-phrase  sentences that contain the wake phrase but no command
           lyrics-near    sentences with words that sound close to the phrase
           lyrics-command sentences that contain the phrase followed by a command

Level: bed RMS relative to the RMS of the spoken clip, in dB (-20 quiet
background, 0 as loud as the speaker, +6 louder).

A positive trial counts as `woke` when the program acted on the phrase and as
`right` when what it resolved is the command in the clip. A false wake is any
action on a trial whose clip does not hold the phrase (the other phrases'
clips, negative sentences and the beds alone).

A small proxy sits between the program and llmman and could keep transcription
answers by the hash of the request body. The multipart boundary of each request
is random, so it never hit in the runs reported in ADR 0002: every number there
comes from a fresh transcription (the proxy is only the place where hits would be counted).

  measure-playback-wake.py --cli target/release/mrmanatee --llmman URL --work DIR --out DIR

Options for a shorter run: --limit, --controls, --levels, --beds, --lyric-beds,
--lyric-levels, --bed-only-runs, --no-cells (only the beds alone), --no-bed-only.
"""
import argparse, array, hashlib, http.server, json, math, os, random, socketserver, subprocess, sys
import threading, time, urllib.request, wave

CLIPS = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "tests", "fixtures", "clips")
PHRASES = {"mr-manatee": "Mr. Manatee", "alexa": "Alexa", "sunny-lagoon": "Sunny Lagoon"}

VOCALS = [
    "And then she told me that the train would be late again tomorrow morning.",
    "The weather over the western coast stays mild with light rain in the evening.",
    "We are going to take a short break and come back with the second half of the show.",
    "I walked down to the harbour and watched the boats come in one by one.",
    "Nobody knew where the river went after it passed the old stone bridge.",
    "Tonight we remember the summer, the long roads and the songs we used to sing.",
]
LYRICS = {
    "lyrics-phrase": [
        "She sang about Mister Manatee swimming in the bay all summer long.",
        "Everybody knows Mr. Manatee is a gentle giant of the warm blue sea.",
        "Sunny Lagoon, oh Sunny Lagoon, the water is calling us home tonight.",
        "I met a girl named Alexa on the shore and we danced until the morning.",
        "Mister Manatee came floating by while the moon was shining on the tide.",
    ],
    "lyrics-near": [
        "Mister Manning said the weather would stay mild until the end of the week.",
        "My mister many tea party starts at noon beside the garden gate.",
        "Alex and Alexis walked along the lagoon on a sunny afternoon.",
        "The manatee is a slow and gentle swimmer in the shallow water.",
        "Mr. Smith sat by the sunny lagoon and counted all the stars.",
    ],
    "lyrics-command": [
        "And the singer cried out Mister Manatee, play it again, baby, play it again.",
        "Oh Alexa, play the next song for me, play the next song tonight.",
        "She whispered Mr. Manatee, pause the music, pause the music now.",
    ],
}
CONTROL = {
    "cmd-pause.wav": "pause", "cmd-resume.wav": "resume", "cmd-next.wav": "next",
    "cmd-previous.wav": "previous", "cmd-volume-up.wav": "volume_up", "cmd-volume-down.wav": "volume_down",
    "cmd-mute.wav": "mute", "cmd-whats-playing.wav": "whats_playing",
}


def read(path):
    with wave.open(path) as w:
        assert w.getframerate() == 16000 and w.getnchannels() == 1 and w.getsampwidth() == 2, path
        a = array.array("h")
        a.frombytes(w.readframes(w.getnframes()))
        return a


def write(path, samples):
    with wave.open(path, "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(16000)
        w.writeframes(array.array("h", samples).tobytes())


def rms(a):
    return math.sqrt(sum(x * x for x in a) / max(1, len(a))) or 1.0


def sox(*args):
    subprocess.run(["sox", *args], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def tts(llmman, model, text, out):
    raw = out + ".raw.wav"
    req = urllib.request.Request(llmman + "/v1/audio/speech",
                                 json.dumps({"model": model, "input": text, "response_format": "wav"}).encode(),
                                 {"content-type": "application/json"})
    open(raw, "wb").write(urllib.request.urlopen(req, timeout=300).read())
    sox(raw, "-r", "16000", "-c", "1", "-b", "16", out)
    os.remove(raw)


def voice_bed(llmman, model, sentences, work, name):
    path = os.path.join(work, "beds", name + ".wav")
    if not os.path.exists(path):
        parts = []
        for i, s in enumerate(sentences):
            p = os.path.join(work, "beds", f"{name}-{i}.wav")
            tts(llmman, model, s, p)
            parts.append(p)
        sox(*parts, path)
    return path


def chords_bed(work):
    path = os.path.join(work, "beds", "chords.wav")
    if os.path.exists(path):
        return path
    d = os.path.join(work, "beds")
    parts = []
    for i, notes in enumerate([("C3", "E3", "G3"), ("A2", "C3", "E3"), ("F2", "A2", "C3"), ("G2", "B2", "D3")]):
        p = os.path.join(d, f"c{i}.wav")
        sox("-n", "-r", "16000", "-c", "1", "-b", "16", p, "synth", "3", "sine", notes[0], "sine", notes[1], "sine",
            notes[2], "tremolo", "5", "30", "fade", "0.2", "3", "0.4", "gain", "-6")
        parts.append(p)
    noise = os.path.join(d, "noise.wav")
    sox("-n", "-r", "16000", "-c", "1", "-b", "16", noise, "synth", "12", "pinknoise", "gain", "-18")
    loop = os.path.join(d, "loop.wav")
    sox(*parts, loop)
    sox("-m", loop, noise, path)
    return path


def song_bed(work, chords_path, vocals_path):
    path = os.path.join(work, "beds", "song.wav")
    if os.path.exists(path):
        return path
    d = os.path.join(work, "beds")
    sung = os.path.join(d, "sung.wav")
    sox(vocals_path, sung, "pitch", "300", "tempo", "-s", "0.8")
    c, v = read(chords_path), read(sung)
    n = max(len(c), len(v))
    gc = 1.0 / rms(c)
    gv = 0.8 / rms(v)
    out = array.array("h", [0] * n)
    for i in range(n):
        x = c[i % len(c)] * gc + v[i % len(v)] * gv
        out[i] = max(-32768, min(32767, int(x * 3000)))
    write(path, out)
    return path


def make_beds(a):
    os.makedirs(os.path.join(a.work, "beds"), exist_ok=True)
    chords = chords_bed(a.work)
    vocals = voice_bed(a.llmman, a.voice_model, VOCALS, a.work, "vocals")
    beds = {"chords": chords, "vocals": vocals, "song": song_bed(a.work, chords, vocals)}
    for k, sentences in LYRICS.items():
        beds[k] = voice_bed(a.llmman, a.voice_model, sentences, a.work, k)
    return {k: read(v) for k, v in beds.items()}


def mix(speech, bed, level_db, rng, lead_s, tail_s):
    """Bed from the start; speech `lead_s` seconds in; bed runs `tail_s` after it."""
    lead = int(lead_s * 16000)
    total = lead + (len(speech) if speech else 0) + int(tail_s * 16000)
    off = rng.randrange(len(bed))
    ref = rms(speech) if speech else 3000.0
    gain = ref * (10 ** (level_db / 20)) / rms(bed) if level_db is not None else None
    out = array.array("h", [0] * total)
    for i in range(total):
        v = 0.0
        if speech and lead <= i < lead + len(speech):
            v += speech[i - lead]
        if gain is not None:
            v += bed[(off + i) % len(bed)] * gain
        out[i] = max(-32768, min(32767, int(v)))
    return out


class Proxy(http.server.BaseHTTPRequestHandler):
    upstream = ""
    cache = ""
    hits = 0
    misses = 0

    def log_message(self, *a):
        pass

    def _send(self, status, body, ctype):
        self.send_response(status)
        self.send_header("content-type", ctype)
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        r = urllib.request.urlopen(urllib.request.Request(self.upstream + self.path), timeout=600)
        self._send(r.status, r.read(), r.headers.get("content-type", "application/json"))

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("content-length", 0)))
        ctype = self.headers.get("content-type", "application/json")
        key = None
        if self.path.endswith("/audio/transcriptions"):
            key = os.path.join(self.cache, hashlib.sha256(body).hexdigest() + ".json")
            if os.path.exists(key):
                Proxy.hits += 1
                self._send(200, open(key, "rb").read(), "application/json")
                return
            Proxy.misses += 1
        req = urllib.request.Request(self.upstream + self.path, body, {"content-type": ctype, **(
            {"authorization": self.headers["authorization"]} if self.headers.get("authorization") else {})})
        try:
            r = urllib.request.urlopen(req, timeout=900)
            data, status = r.read(), r.status
        except urllib.error.HTTPError as e:
            data, status = e.read(), e.code
        if key and status == 200:
            open(key, "wb").write(data)
        self._send(status, data, "application/json")


class Server(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True


FAILED = []


def run_cli(a, wav_path, phrase, url):
    cmd = [a.cli, "--llmman-url", url, "--speech-model", a.speech_model, "--chat-model", a.chat_model,
           "--wake-phrase", phrase, "run", "--wav", wav_path, "--while-playing", "--trace", "--dry-run", *a.cli_extra]
    env = dict(os.environ, MRMANATEE_CONFIG="/nonexistent/none.toml")
    p = subprocess.run(cmd, capture_output=True, text=True, timeout=900, env=env)
    lines = []
    for line in p.stdout.splitlines():
        try:
            lines.append(json.loads(line))
        except Exception:
            pass
    if p.returncode != 0 or not any("stats" in j for j in lines):
        FAILED.append({"wav": os.path.basename(wav_path), "phrase": phrase, "status": p.returncode,
                       "stderr": p.stderr[-500:]})
        print("FAILED TRIAL", json.dumps(FAILED[-1]), file=sys.stderr, flush=True)
        return None
    return lines


GENERIC = {"play", "some", "songs", "album", "music", "playlist"}


def expected_words(command):
    """The words naming what was asked for: the part before "by", so a matching artist alone is not a hit."""
    head = command.split(" by ")[0]
    words = lambda t: [w for w in (w.strip(".,").lower() for w in t.split()) if len(w) >= 4 and w not in GENERIC]
    return words(head) or words(command)


def judge(lines, kind, expect):
    """Returns (acted, right, windows, audio_s, transcripts, kinds); kinds lists "wake_only" (phrase heard, music lowered, no command) and "command" outcomes."""
    acted = right = False
    windows = 0
    audio = 0.0
    texts = []
    kinds = []
    for j in lines:
        if "stats" in j:
            windows = j["stats"]["windows"]
            audio = j["stats"]["audio_seconds"]
            continue
        v = j.get("verdict")
        if not v:
            continue
        o = v["outcome"]
        if "transcript" in o and j.get("verdict"):
            texts.append(o["transcript"])
        if o["outcome"] in ("wake_only", "command"):
            kinds.append(o["outcome"])
        if o["outcome"] == "wake_only":
            acted = True
        elif o["outcome"] == "command":
            acted = True
            intent = o["resolution"].get("intent", {})
            blob = json.dumps(intent).lower()
            if kind == "play":
                if intent.get("skill") == "music.play" and any(w in blob for w in expect):
                    right = True
            elif kind == "control":
                if intent.get("skill") == "playback.control" and intent.get("command") == expect:
                    right = True
    return acted, right, windows, audio, texts, kinds


def main():
    global CLIPS
    ap = argparse.ArgumentParser()
    ap.add_argument("--cli", required=True)
    ap.add_argument("--llmman", default="http://127.0.0.1:17434")
    ap.add_argument("--speech-model", default="hf.co/handy-computer/canary-1b-v2-gguf:Q4_K_M")
    ap.add_argument("--chat-model", default="hf.co/unsloth/Qwen3-1.7B-GGUF:Q4_K_M")
    ap.add_argument("--voice-model", default="hf.co/ggml-org/Soprano-1.1-80M-GGUF:latest")
    ap.add_argument("--work", required=True, help="beds, mixed files and the transcription cache")
    ap.add_argument("--out", required=True)
    ap.add_argument("--limit", type=int, default=10, help="clips per phrase and per negative set")
    ap.add_argument("--controls", type=int, default=6, help="player-command clips (default phrase)")
    ap.add_argument("--levels", default="none,-40,-30,-25,-20,-15,-10,-5,0,6")
    ap.add_argument("--beds", default="chords,vocals,song")
    ap.add_argument("--lyric-beds", default="lyrics-phrase,lyrics-near,lyrics-command")
    ap.add_argument("--lyric-levels", default="-20,-10,0,6")
    ap.add_argument("--bed-only-runs", type=int, default=2, help="runs of each bed without speech, per level")
    ap.add_argument("--cli-extra", nargs="*", default=[], help="extra flags for `run`, e.g. --plain-windows")
    ap.add_argument("--clips", default=CLIPS, help="directory of the test clips")
    ap.add_argument("--no-cells", action="store_true", help="skip the positive-clip cells; only run the beds alone")
    ap.add_argument("--no-bed-only", action="store_true", help="skip the runs of the beds alone")
    ap.add_argument("--seed", type=int, default=7)
    ap.add_argument("--name", default="playback-wake.json")
    a = ap.parse_args()
    CLIPS = a.clips
    os.makedirs(a.out, exist_ok=True)
    os.makedirs(os.path.join(a.work, "mix"), exist_ok=True)
    cache = os.path.join(a.work, "tx-cache")
    os.makedirs(cache, exist_ok=True)

    Proxy.upstream, Proxy.cache = a.llmman, cache
    srv = Server(("127.0.0.1", 0), Proxy)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    url = f"http://127.0.0.1:{srv.server_address[1]}"

    man = json.load(open(os.path.join(CLIPS, "manifest.json")))["clips"]
    clips = []  # (file, phrase slug it holds or None, kind, expect)
    for slug in PHRASES:
        for c in [c for c in man if c.get("phrase_slug") == slug][: a.limit]:
            words = expected_words(c["command"])
            clips.append((c["file"], slug, "play", words))
    for f, t in list(CONTROL.items())[: a.controls]:
        clips.append((f, "mr-manatee", "control", t))
    for c in [c for c in man if c["kind"] == "negative"][: a.limit]:
        clips.append((c["file"], None, "negative", None))

    beds = make_beds(a)
    levels = [None if x == "none" else float(x) for x in a.levels.split(",") if x]
    results, trials = [], open(os.path.join(a.out, a.name.replace(".json", "-trials.jsonl")), "w")
    started = time.time()

    def trial(bed_name, level, speech_file, label):
        rng = random.Random(f"{a.seed}-{bed_name}-{level}-{speech_file}-{label}")
        speech = read(os.path.join(CLIPS, speech_file)) if speech_file else None
        bed = beds[bed_name] if level is not None else array.array("h", [0] * 16000)
        lead = 6 + rng.uniform(0, 3)
        tail = 8 if speech_file else 40
        path = os.path.join(a.work, "mix", f"{bed_name}_{level}_{speech_file or 'none'}_{label}.wav")
        write(path, mix(speech, bed, level, rng, lead, tail))
        return path, lead

    def cell(bed_name, level):
        row = {"bed": bed_name if level is not None else "none", "level_db": level, "phrases": {}, "bed_only": {}}
        per_phrase = {p: {"woke": 0, "right": 0, "of_positive": 0, "false_wakes": 0, "of_negative": 0}
                      for p in PHRASES.values()}
        windows = audio = n_audio = 0.0
        for f, slug, kind, expect in clips:
            path, lead = trial(bed_name, level, f, 0)
            wins = aud = 0
            for slug2, phrase in PHRASES.items():
                lines = run_cli(a, path, phrase, url)
                if lines is None:
                    continue
                acted, right, w, s, texts, kinds = judge(lines, kind if slug2 == slug else "negative", expect)
                wins, aud = w, s
                pp = per_phrase[phrase]
                if slug2 == slug:
                    pp["of_positive"] += 1
                    pp["woke"] += acted
                    pp["right"] += right
                else:
                    pp["of_negative"] += 1
                    pp["false_wakes"] += acted
                trials.write(json.dumps({"bed": row["bed"], "level": level, "clip": f, "phrase": phrase,
                                         "positive": slug2 == slug, "acted": acted, "right": right,
                                         "windows": w, "audio_s": s, "texts": texts, "kinds": kinds}) + "\n")
                trials.flush()
            windows += wins
            audio += aud
            n_audio += (len(read(path)) / 16000.0)
        row["phrases"] = per_phrase
        row["windows_per_trial"] = round(windows / len(clips), 1)
        row["audio_sent_over_audio_played"] = round(audio / max(1.0, n_audio), 2)
        return row

    def bed_only(bed_name, level):
        row = {"bed": bed_name, "level_db": level, "runs": a.bed_only_runs, "false_wakes": {p: 0 for p in PHRASES.values()},
               "wake_only": {p: 0 for p in PHRASES.values()}, "windows": 0}
        for r in range(a.bed_only_runs):
            path, _ = trial(bed_name, level, None, r)
            for phrase in PHRASES.values():
                lines = run_cli(a, path, phrase, url)
                if lines is None:
                    continue
                acted, _, w, s, texts, kinds = judge(lines, "negative", None)
                row["false_wakes"][phrase] += acted
                row["wake_only"][phrase] += kinds.count("wake_only") > 0 and "command" not in kinds
                row["windows"] = w
                trials.write(json.dumps({"bed": bed_name, "level": level, "clip": None, "phrase": phrase,
                                         "positive": False, "acted": acted, "windows": w, "audio_s": s,
                                         "texts": texts, "kinds": kinds}) + "\n")
                trials.flush()
        return row

    for bed_name in [b for b in a.beds.split(",") if b and not a.no_cells]:
        for level in levels:
            if level is None and bed_name != a.beds.split(",")[0]:
                continue
            row = cell(bed_name, level)
            results.append(row)
            print(json.dumps(row), flush=True)
    only = []
    for bed_name in [] if a.no_bed_only else [b for b in a.beds.split(",") if b] + [b for b in a.lyric_beds.split(",") if b]:
        lv = a.lyric_levels if bed_name.startswith("lyrics") else a.levels
        for level in [float(x) for x in lv.split(",") if x and x != "none"]:
            row = bed_only(bed_name, level)
            only.append(row)
            print(json.dumps(row), flush=True)
    json.dump({"note": "synthetic playback mixed into synthetic speech clips; one synthetic voice; counts say nothing about real rooms",
               "seed": a.seed, "seconds": round(time.time() - started), "transcription_cache": {"hits": Proxy.hits, "misses": Proxy.misses},
               "failed_trials": FAILED, "results": results, "bed_only": only}, open(os.path.join(a.out, a.name), "w"), indent=1)
    if FAILED:
        sys.exit(f"{len(FAILED)} trials failed and were not scored")


main()
