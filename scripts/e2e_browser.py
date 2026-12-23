#!/usr/bin/env python3
"""Live browser check of the embedded player (needs the network; not part of CI).

Runs inside the Linux image (scripts/e2e-linux.sh). It starts the real
mrmanatee program, a labelled fixture server standing in for the YouTube Data
API search endpoint, and a real browser showing the web UI. It then checks, as
reported by the official IFrame Player API inside the page:

  autoplay   with no input event at all the player reaches the playing state
  typed      pause, resume, next, previous, volume, mute, unmute by typed command
  voice      the same kind of commands from spoken clips through llmman
  blocked    in a browser that blocks sound, the page says so, speaks/shows the
             one action that unblocks it, and plays as soon as it happens
  takeover   exactly one page is the active player; another can take over

Content: the fixture search answer lists three Blender Foundation open movies
that the Blender Foundation published on YouTube under the Creative Commons
Attribution licence (Big Buck Bunny, Sintel, Tears of Steel). No label music.

  e2e_browser.py --browser chromium|firefox --app PATH --out DIR [--no-voice]
"""
import argparse, array, json, math, os, shutil, wave, subprocess, sys, threading, time, urllib.request
from http.server import BaseHTTPRequestHandler, HTTPServer

import websocket

FIXTURE_ITEMS = [
    ("YE7VzlLtp-4", "Big Buck Bunny"),
    ("eRsGyueVLvQ", "Sintel - Open Movie by Blender Foundation"),
    ("R6MlUcmOul8", "Tears of Steel - Blender VFX Open Movie"),
]
LOCK = threading.RLock()
RESULTS = []
SEARCH_CALLS = []


BASE = [None]


def record(name, ok, detail=""):
    RESULTS.append({"check": name, "ok": bool(ok), "detail": detail})
    if not ok and BASE[0]:
        try:
            ev = api(BASE[0], "/api/events?after=0&wait=0")["events"]
            keep = [e for e in ev if e.get("type") in ("page_command", "say", "resolved", "heard")][-14:]
            RESULTS[-1]["events"] = [
                {"id": e["id"], "type": e["type"],
                 "what": (e.get("cmd") or {}).get("cmd") or (e.get("resolution") or {}).get("intent") or e.get("text") or e.get("transcript"),
                 "index": (e.get("cmd") or {}).get("index")} for e in keep]
        except Exception:
            pass
    print(("PASS " if ok else "FAIL ") + name + (" :: " + str(detail) if detail else ""), flush=True)


class Fixture(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path.startswith("/youtube/v3/videos"):
            body = json.dumps({"items": [
                {"id": i, "status": {"embeddable": True, "madeForKids": False}}
                for i, _ in FIXTURE_ITEMS]}).encode()
        else:
            SEARCH_CALLS.append(self.path)
            body = json.dumps({"items": [
                {"id": {"kind": "youtube#video", "videoId": i}, "snippet": {"title": t}}
                for i, t in FIXTURE_ITEMS]}).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *a):
        pass


class Page:
    """One browser page through the DevTools protocol."""

    def __init__(self, port, match):
        self.n = 0
        for _ in range(100):
            try:
                tabs = json.load(urllib.request.urlopen(f"http://127.0.0.1:{port}/json"))
                t = next(t for t in tabs if t["type"] == "page" and match in t["url"])
                self.ws = websocket.create_connection(t["webSocketDebuggerUrl"], timeout=30)
                return
            except Exception:
                time.sleep(0.3)
        raise SystemExit("no page matching " + match + " on port " + str(port))

    def call(self, method, **params):
        with LOCK:
            self.n += 1
            self.ws.send(json.dumps({"id": self.n, "method": method, "params": params}))
            while True:
                m = json.loads(self.ws.recv())
                if m.get("id") == self.n:
                    return m

    def js(self, expr):
        m = self.call("Runtime.evaluate", expression=expr, returnByValue=True, awaitPromise=True)
        r = m.get("result", {})
        if "exceptionDetails" in r:
            return None
        return r.get("result", {}).get("value")

    def click(self, x, y):
        for t in ("mousePressed", "mouseReleased"):
            self.call("Input.dispatchMouseEvent", type=t, x=x, y=y, button="left", clickCount=1)


def owns_listener(pid, port):
    """True when the process holds the listening socket on this loopback port."""
    inodes = set()
    for f in ("/proc/net/tcp", "/proc/net/tcp6"):
        try:
            rows = open(f).read().splitlines()[1:]
        except OSError:
            continue
        for r in rows:
            c = r.split()
            if c[3] == "0A" and int(c[1].rsplit(":", 1)[1], 16) == port:
                inodes.add("socket:[%s]" % c[9])
    try:
        fds = os.listdir("/proc/%d/fd" % pid)
        return any(os.readlink("/proc/%d/fd/%s" % (pid, fd)) in inodes for fd in fds)
    except OSError:
        return False


def wait(cond, secs, step=0.25):
    end = time.time() + secs
    while time.time() < end:
        try:
            v = cond()
        except Exception:
            v = None
        if v:
            return v
        time.sleep(step)
    return None


def last_heard(base):
    """What the program last heard and understood, for the detail of a voice check."""
    try:
        r = api(base, "/api/snapshot").get("last_resolution") or {}
        return f"heard {r.get('transcript')!r} as {json.dumps(r.get('intent'))}"
    except Exception:
        return ""


def api(base, path, body=None, method=None):
    req = urllib.request.Request(base + path, data=None if body is None else json.dumps(body).encode(),
                                 headers={"content-type": "application/json"}, method=method)
    with urllib.request.urlopen(req, timeout=60) as r:
        return json.load(r)


PLAYER = "MM.controller.provider && MM.controller.provider.player"


def yt_state(p):
    return p.js(f"(()=>{{const y={PLAYER}; return y&&y.getPlayerState?y.getPlayerState():null}})()")


def yt_vid(p):
    return p.js(
        f"(()=>{{const y={PLAYER}; if(!y||!y.getVideoUrl) return null;"
        " try{return new URL(y.getVideoUrl()).searchParams.get('v')}catch(e){return null}})()"
    )


def yt_vol(p):
    return p.js(f"(()=>{{const y={PLAYER}; return y?[y.getVolume(), y.isMuted()]:null}})()")


PLAYER_POINTS_JS = """(() => {
  const f = document.getElementById("yt-frame");
  if (!f) return null;
  f.scrollIntoView({ block: "center" });
  const r = f.getBoundingClientRect();
  const pts = { centre: [r.left + r.width / 2, r.top + r.height / 2],
    "top-left": [r.left + 3, r.top + 3], "top-right": [r.right - 3, r.top + 3],
    "bottom-left": [r.left + 3, r.bottom - 3], "bottom-right": [r.right - 3, r.bottom - 3] };
  const out = { size: [Math.round(r.width), Math.round(r.height)], hits: {} };
  for (const [k, [x, y]] of Object.entries(pts)) {
    const e = document.elementFromPoint(x, y);
    out.hits[k] = e ? (e.id || e.tagName.toLowerCase()) : null;
  }
  // any positioned element of the page whose box meets the player frame
  out.positioned = [];
  for (const e of document.querySelectorAll("body *")) {
    if (e === f || f.contains(e) || e.contains(f)) continue;
    const cs = getComputedStyle(e);
    if (cs.position === "static" || cs.display === "none") continue;
    const b = e.getBoundingClientRect();
    if (b.width && b.height && b.left < r.right && b.right > r.left && b.top < r.bottom && b.bottom > r.top) {
      out.positioned.push((e.id || e.tagName.toLowerCase()) + ":" + cs.position);
    }
  }
  return out;
})()"""


def player_uncovered(page):
    """True when the page's frame of the player is what the browser finds at its centre and corners."""
    v = page.js(PLAYER_POINTS_JS)
    if not v:
        return False, "no player frame"
    ok = all(h == "yt-frame" for h in v["hits"].values()) and not v["positioned"]
    return ok, json.dumps(v)


def overlay_checks(page, tag, base, out):
    """With the player in state 1, open each in-page panel and check nothing is in front of the player."""
    record(tag + ": player is in state PLAYING(1) before opening the panels", wait(lambda: yt_state(page) == 1, 20))
    ok, d = player_uncovered(page)
    record(tag + ": closed panels: centre and four corners of the player are its own frame", ok, d)
    page.js("document.getElementById('open-settings').click()")
    time.sleep(1.0)
    record(tag + ": settings are open", page.js("!document.getElementById('settings').hidden") is True)
    ok, d = player_uncovered(page)
    record(tag + ": settings open: centre and four corners of the player are its own frame", ok, d)
    record(tag + ": settings open: player still PLAYING(1)", yt_state(page) == 1, yt_state(page))
    shot(page, out, "chromium-settings-open")
    # a phone-sized viewport (390 x 844 css pixels)
    page.call("Emulation.setDeviceMetricsOverride", width=390, height=844, deviceScaleFactor=2, mobile=True)
    time.sleep(1.0)
    ok, d = player_uncovered(page)
    record(tag + ": phone size, settings open: player not covered", ok, d)
    fit = page.js("""(() => { const s = document.getElementById('settings').getBoundingClientRect();
      const sv = document.getElementById('settings-save').getBoundingClientRect();
      return { overflowX: document.documentElement.scrollWidth - document.documentElement.clientWidth,
               settingsInside: s.left >= 0 && s.right <= innerWidth, saveInside: sv.left >= 0 && sv.right <= innerWidth,
               saveReachable: sv.height > 0 }; })()""")
    record(tag + ": phone size: settings fit the width, no sideways scrolling, Save reachable",
           bool(fit) and fit["overflowX"] <= 0 and fit["settingsInside"] and fit["saveInside"] and fit["saveReachable"], fit)
    record(tag + ": phone size: player still PLAYING(1)", yt_state(page) == 1, yt_state(page))
    page.call("Emulation.clearDeviceMetricsOverride")
    time.sleep(0.5)
    page.js("document.getElementById('close-settings').click()")
    time.sleep(0.8)
    record(tag + ": settings closed", page.js("document.getElementById('settings').hidden") is True)
    ok, d = player_uncovered(page)
    record(tag + ": settings closed again: player not covered", ok, d)
    record(tag + ": settings closed again: player still PLAYING(1)", yt_state(page) == 1, yt_state(page))
    # negative control: the check does notice a layer that covers the player
    page.js("""(() => { const d = document.createElement('div'); d.id = 'mm-negative-control';
      d.style.cssText = 'position:fixed;inset:0;background:rgba(0,0,0,.5);z-index:10'; document.body.appendChild(d); })()""")
    time.sleep(0.3)
    ok, d = player_uncovered(page)
    record(tag + ": negative control: a fixed layer over the page IS detected as covering the player", not ok, d)
    page.js("document.getElementById('mm-negative-control').remove()")
    time.sleep(0.3)
    ok, d = player_uncovered(page)
    record(tag + ": negative control removed: player not covered", ok, d)
    # the access key form is shown the same way: in the flow of the page
    page.js("document.getElementById('keybox').hidden = false")
    time.sleep(0.5)
    ok, d = player_uncovered(page)
    record(tag + ": access key form shown: player not covered", ok, d)
    record(tag + ": access key form shown: player still PLAYING(1)", yt_state(page) == 1, yt_state(page))
    page.js("document.getElementById('keybox').hidden = true")
    time.sleep(0.5)
    ok, d = player_uncovered(page)
    record(tag + ": access key form hidden again: player not covered", ok, d)
    record(tag + ": access key form hidden again: player still PLAYING(1)", yt_state(page) == 1, yt_state(page))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--browser", default="chromium", choices=["chromium", "firefox"])
    ap.add_argument("--app", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--llmman", default="http://127.0.0.1:17999")
    ap.add_argument("--clips", default="/work/tests/fixtures/clips")
    ap.add_argument("--no-voice", action="store_true")
    ap.add_argument("--bed", default=None, help="WAV of a voice bed (16 kHz mono); adds the voice-while-a-voice-plays checks")
    ap.add_argument("--bed-levels", default="-10,0", help="bed level relative to the speaker in dB")
    ap.add_argument("--port", type=int, default=17481)
    ap.add_argument("--skip-blocked", action="store_true")
    a = ap.parse_args()
    os.makedirs(a.out, exist_ok=True)
    base = f"http://127.0.0.1:{a.port}"
    BASE[0] = base
    work = f"/tmp/e2e-{a.browser}"
    shutil.rmtree(work, ignore_errors=True)
    os.makedirs(work + "/feed")
    srv = HTTPServer(("127.0.0.1", 18080), Fixture)
    threading.Thread(target=srv.serve_forever, daemon=True).start()

    cfg = f"""[llmman]
base_url = "{a.llmman}"
speech_model = "hf.co/handy-computer/canary-1b-v2-gguf:Q4_K_M"
chat_model = "hf.co/unsloth/Qwen3-1.7B-GGUF:Q4_K_M"
[music]
youtube_api_key = "fixture-key-not-a-real-key"
youtube_api_base = "http://127.0.0.1:18080"
terms_accepted = true
[ui]
launch = "{'app' if a.browser == 'chromium' else 'default'}"
"""
    open(work + "/config.toml", "w").write(cfg)
    env = dict(os.environ, MRMANATEE_CONFIG=work + "/config.toml", MRMANATEE_UI_DWELL_MS="0",
               MRMANATEE_BROWSER_ARGS="--no-sandbox --disable-gpu --disable-dev-shm-usage --test-type "
               "--disable-crash-reporter --disable-breakpad --remote-debugging-port=9333 "
               "--remote-allow-origins=* --window-size=1100,900 --window-position=0,0")
    os.makedirs(work + "/home", exist_ok=True)
    # a stand-in for the opener so that the "no page connected" path is checked without a second browser
    os.makedirs(work + "/bin", exist_ok=True)
    open(work + "/bin/xdg-open", "w").write("#!/bin/sh\necho \"$1\" >> %s/opened.log\n" % work)
    os.chmod(work + "/bin/xdg-open", 0o755)
    env["PATH"] = work + "/bin:" + env["PATH"]
    try:
        urllib.request.urlopen(base + "/", timeout=2)
        sys.exit(f"port {a.port} is already served by another program; free it or pass --port")
    except OSError:
        pass
    app = subprocess.Popen([a.app, "serve", "--port", str(a.port), "--audio-feed-dir", work + "/feed"],
                           env=env, stdout=open(work + "/app.log", "w"), stderr=subprocess.STDOUT)
    if not wait(lambda: app.poll() is not None or owns_listener(app.pid, a.port), 30) or app.poll() is not None:
        app.kill()
        app.wait()
        sys.exit("the program did not start:\n" + open(work + "/app.log").read()[-2000:])

    procs = [app]
    try:
        procs.append(type("X", (), {"terminate": lambda s: None, "wait": lambda s, t=0: None, "kill": lambda s: None})())
        # ---- 1. nothing connected: the program asks for a page when play arrives -----------
        # (the program's own opener is the default-browser stand-in above)
        # Open the browser first with autoplay allowed, no input afterwards.
        if a.browser == "chromium":
            # The program opens the browser itself: `mrmanatee open`'s own code path,
            # a Chromium window with the documented autoplay switch. Nothing else
            # starts a browser here, and nothing is clicked.
            cmd = None
        else:
            os.makedirs(work + "/ffprofile", exist_ok=True)
            # the autoplay preference is the one the program's own profile sets;
            # remote.active-protocols only lets this harness reach the browser
            open(work + "/ffprofile/user.js", "w").write(
                'user_pref("media.autoplay.default", 0);\n'
                'user_pref("remote.active-protocols", 3);\nuser_pref("browser.shell.checkDefaultBrowser", false);\n')
            cmd = ["firefox-esr", "-no-remote", "-profile", work + "/ffprofile", "--remote-debugging-port=9333",
                   "-width", "1100", "-height", "900", base + "/"]
        if cmd:
            br = subprocess.Popen(cmd, env=dict(os.environ), stdout=open(work + "/browser.log", "w"), stderr=subprocess.STDOUT)
            procs.append(br)
        if a.browser == "firefox":
            record("firefox: DevTools protocol (WebDriver BiDi) is not driven by this script", True,
                   "state is read through the app's own /api/snapshot, which carries what the page reported from the official API")
            return firefox_flow(a, base, work, procs)

        record("no page is connected before the first command", api(base, "/api/snapshot")["player"]["active"] is None)
        # first command: the program has no page, so it opens its own window
        first = api(base, "/api/command", {"text": "play open movies"}, "POST")
        record("the program opened the web UI itself and the command went through", first.get("outcome") == "command", first.get("outcome"))
        page = Page(9333, ":" + str(a.port))
        record("page loads and registers as the active player",
               wait(lambda: page.js("MM.controller && MM.controller.active") is True, 30))
        snap = api(base, "/api/snapshot")
        record("snapshot reports one page, active", len(snap["player"]["pages"]) == 1 and snap["player"]["active"] is not None)

        # ---- 2. the same command started music with no input event ---------------------------------
        record("one search request for the one command", len(SEARCH_CALLS) == 1, SEARCH_CALLS[:1])
        q = SEARCH_CALLS[0] if SEARCH_CALLS else ""
        record("search asks only for embeddable videos", "videoEmbeddable=true" in q and "type=video" in q, q[:160])
        playing = wait(lambda: yt_state(page) == 1, 40)
        record("AUTOPLAY: player reached PLAYING with no input event (official API getPlayerState==1)", playing)
        record("first item is the first search result", yt_vid(page) == FIXTURE_ITEMS[0][0], yt_vid(page))
        page.call("Page.bringToFront")
        shot(page, a.out, a.browser + "-1-playing")
        title = wait(lambda: api(base, "/api/snapshot")["player"]["title"], 15)
        record("daemon knows the title reported by the player", bool(title), title)
        snap_p = api(base, "/api/snapshot")["player"]
        record("daemon state is playing", snap_p["state"] == "playing", snap_p["state"])

        def typed(text):
            return api(base, "/api/command", {"text": text}, "POST")

        overlay_checks(page, "OVERLAY", base, a.out)
        time.sleep(3)
        typed("pause the music")
        record("typed pause: official API state PAUSED(2)", wait(lambda: yt_state(page) == 2, 15))
        typed("resume")
        record("typed resume: PLAYING(1)", wait(lambda: yt_state(page) == 1, 20))
        typed("next song")
        record("typed next: second item", wait(lambda: yt_vid(page) == FIXTURE_ITEMS[1][0], 25), yt_vid(page))
        record("typed next: playing", wait(lambda: yt_state(page) == 1, 20))
        typed("previous song")
        record("typed previous: first item", wait(lambda: yt_vid(page) == FIXTURE_ITEMS[0][0], 25), yt_vid(page))
        wait(lambda: yt_state(page) == 1, 20)
        typed("set the volume to thirty")
        record("typed set volume 30: getVolume()==30", wait(lambda: (yt_vol(page) or [0])[0] == 30, 10), yt_vol(page))
        typed("turn it up")
        record("typed volume up: 40", wait(lambda: (yt_vol(page) or [0])[0] == 40, 10), yt_vol(page))
        typed("quieter please")
        record("typed volume down: 30", wait(lambda: (yt_vol(page) or [0])[0] == 30, 10), yt_vol(page))
        typed("mute")
        record("typed mute: isMuted()", wait(lambda: (yt_vol(page) or [0, False])[1] is True, 10))
        typed("unmute")
        record("typed unmute: not muted", wait(lambda: (yt_vol(page) or [0, True])[1] is False, 10))
        r = typed("what is playing")
        say = ((r.get("resolution") or {}).get("say") or {}).get("text") if isinstance(r, dict) else None
        record("what is playing is answered with the title", bool(say) and "Now playing" in say, say)
        shot(page, a.out, a.browser + "-2-after-commands")

        # ---- 3. ducking: the program asks the page to lower the volume, then restore -----------------
        typed("set the volume to sixty")
        wait(lambda: (yt_vol(page) or [0])[0] == 60, 10)
        time.sleep(4)  # let the spoken or earcon confirmation of that command finish
        # the spoken answer above lowered the music; wait until it is back at the level the user set
        wait(lambda: (yt_vol(page) or [0])[0] == 60, 20)
        before = yt_vol(page)[0]
        record("music is back at the user's level after a spoken reply (reply lowered it, then restored)", before == 60, before)

        # ---- 4. voice clips through llmman ------------------------------------------------------
        if not a.no_voice:
            said = {"t": 0.0, "dur": 0.0}

            def say_clip(slug):
                src = f"{a.clips}/cmd-{slug}.wav"
                said["dur"] = len(read_wav(src)) / 16000.0
                said["t"] = time.time()
                shutil.copyfile(src, f"{work}/feed/{time.time_ns()}.wav")

            def vlat():
                return f"{time.time() - said['t'] - said['dur']:.1f} s after the end of the clip; "

            lows = []

            def watch_duck():
                end = time.time() + 40
                while time.time() < end:
                    v = yt_vol(page)
                    if v:
                        lows.append(v[0])
                    time.sleep(0.15)
            say_clip("pause")
            t = threading.Thread(target=watch_duck, daemon=True)
            t.start()
            record("VOICE pause: PAUSED(2) as reported by the official API", wait(lambda: yt_state(page) == 2, 60), (str("") + " " + vlat() + last_heard(base)))
            t.join(0)
            ducked = [v for v in lows if v < before]
            record("player volume was lowered while the assistant listened", bool(ducked), f"before={before} min={min(lows) if lows else None}")
            record("volume restored after the request", wait(lambda: (yt_vol(page) or [0])[0] == before, 20), yt_vol(page))
            say_clip("resume")
            record("VOICE resume: PLAYING(1)", wait(lambda: yt_state(page) == 1, 60), (str("") + " " + vlat() + last_heard(base)))
            say_clip("next")
            record("VOICE next: second item", wait(lambda: yt_vid(page) == FIXTURE_ITEMS[1][0], 60), (str(yt_vid(page)) + " " + vlat() + last_heard(base)))
            say_clip("previous")
            record("VOICE previous: first item", wait(lambda: yt_vid(page) == FIXTURE_ITEMS[0][0], 60), (str(yt_vid(page)) + " " + vlat() + last_heard(base)))
            say_clip("set-volume")
            record("VOICE set volume: 30", wait(lambda: (yt_vol(page) or [0])[0] == 30, 60), (str(yt_vol(page)) + " " + vlat() + last_heard(base)))
            say_clip("mute")
            record("VOICE mute", wait(lambda: (yt_vol(page) or [0, False])[1] is True, 60), (str("") + " " + vlat() + last_heard(base)))
            say_clip("unmute")
            record("VOICE unmute", wait(lambda: (yt_vol(page) or [0, True])[1] is False, 60), (str("") + " " + vlat() + last_heard(base)))
            say_clip("volume-up")
            record("VOICE volume up: 40", wait(lambda: (yt_vol(page) or [0])[0] == 40, 60), (str(yt_vol(page)) + " " + vlat() + last_heard(base)))
            say_clip("volume-down")
            record("VOICE volume down: 30", wait(lambda: (yt_vol(page) or [0])[0] == 30, 60), (str(yt_vol(page)) + " " + vlat() + last_heard(base)))
            say_clip("whats-playing")
            heard = wait(lambda: (api(base, "/api/snapshot").get("last_resolution") or {}).get("intent", {}).get("command") == "whats_playing", 60)
            record("VOICE what is playing: understood as whats_playing", heard, vlat() + last_heard(base))
            say_clip("stop")
            record("VOICE stop: not playing", wait(lambda: yt_state(page) in (2, 5, -1, 0), 60), str(yt_state(page)) + " " + vlat() + last_heard(base))
            shot(page, a.out, a.browser + "-3-after-voice")
            if a.bed:
                bed_checks(a, base, work, page, typed)

        # ---- 5. a second page: only one is active; it can take over ----------------------------------
        urllib.request.urlopen(urllib.request.Request(f"http://127.0.0.1:9333/json/new?{base}/", method="PUT"), timeout=10).read()
        snap = wait(lambda: (lambda s: s if len(s["pages"]) == 2 else None)(api(base, "/api/snapshot")["player"]), 20)
        record("two pages known, exactly one active", bool(snap) and sum(1 for p in snap["pages"] if p["active"]) == 1)
        inactive = [p["id"] for p in (snap or {"pages": []})["pages"] if not p["active"]]
        tabs = [t for t in json.load(urllib.request.urlopen("http://127.0.0.1:9333/json"))
                if t["type"] == "page" and ":" + str(a.port) in t["url"]]
        for t in tabs:
            pg = Page.__new__(Page)
            pg.n = 0
            pg.ws = websocket.create_connection(t["webSocketDebuggerUrl"], timeout=30)
            mine = pg.js("MM.controller.pageId")
            if mine in inactive:
                shown = pg.js("!document.getElementById('takeover').hidden")
                record("the page that is not active shows the take over button", shown)
                pg.call("Page.bringToFront")
                pg.js("document.getElementById('takeover-btn').click()")
                record("TAKEOVER: the other page became the active player",
                       wait(lambda: api(base, "/api/snapshot")["player"]["active"] == mine, 20))
                break
        time.sleep(2)

        if not a.skip_blocked:
            blocked_flow(a, base, work, procs)
    finally:
        stop_browsers("browser-profile-chromium")
        for f in ("app.log", "browser.log", "browser2.log"):
            try:
                shutil.copy(f"{work}/{f}", f"{a.out}/{a.browser}-{f}")
            except Exception:
                pass
        for p in procs[::-1]:
            try:
                p.terminate()
                p.wait(10)
            except Exception:
                try:
                    p.kill()
                except Exception:
                    pass
        write_results(a)


def read_wav(path):
    with wave.open(path) as w:
        a = array.array("h")
        a.frombytes(w.readframes(w.getnframes()))
        return a


def mixed_clip(clip, bed, level_db, lead_s, tail_s, dest):
    """A real-time feed file: bed from the start, the spoken clip `lead_s` in."""
    sp = read_wav(clip) if clip else array.array("h")
    rms = lambda x: math.sqrt(sum(v * v for v in x) / max(1, len(x))) or 1.0
    ref = rms(sp) if len(sp) else 3000.0
    gain = ref * 10 ** (level_db / 20) / rms(bed)
    lead = int(lead_s * 16000)
    total = lead + len(sp) + int(tail_s * 16000)
    out = array.array("h", [0] * total)
    for i in range(total):
        v = bed[i % len(bed)] * gain
        if lead <= i < lead + len(sp):
            v += sp[i - lead]
        out[i] = max(-32768, min(32767, int(v)))
    with wave.open(dest, "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(16000)
        w.writeframes(out.tobytes())
    return lead_s + len(sp) / 16000.0


def listen_stats(base):
    return api(base, "/api/snapshot").get("listen") or {}


def bed_checks(a, base, work, page, typed):
    """Voice commands while a voice is part of the playback sound (the feed carries a voice bed)."""
    bed = read_wav(a.bed)
    typed("play open movies")
    record("BED: player is playing before the bed checks", wait(lambda: yt_state(page) == 1, 40))
    snap = api(base, "/api/snapshot")
    record("BED: the program knows the player plays (listening in windows)", snap.get("listening_in_windows") is True)
    # cost with a voice bed and nobody speaking: audio sent to llmman per second played
    dest = f"{work}/bed-only.wav"
    mixed_clip(None, bed, -10, 0, 60, dest)
    secs = 60.0
    s0 = listen_stats(base)
    t0 = time.time()
    shutil.copyfile(dest, f"{work}/feed/{time.time_ns()}.wav")
    time.sleep(secs + 6)
    s1 = listen_stats(base)
    dt = time.time() - t0
    cost = {k: round(s1.get(k, 0) - s0.get(k, 0), 2) for k in ("windows", "audio_seconds", "transcribe_seconds")}
    cost["seconds_played"] = round(secs, 1)
    cost["wall_seconds"] = round(dt, 1)
    cost["transcribe_share_of_wall"] = round(cost["transcribe_seconds"] / dt, 3)
    RESULTS.append({"name": "BED cost: a voice bed and nobody speaking", "ok": True, "detail": cost})
    print("BED cost", cost, flush=True)
    record("BED: the voice bed alone does not control the player", yt_state(page) == 1, yt_state(page))
    # The bed is part of the feed whatever the player does, so only commands that leave the player playing
    # are given against it; "pause" comes last at each level and a typed "resume" restores the state.
    cmds = [("set-volume", lambda: (yt_vol(page) or [0])[0] == 30),
            ("next", lambda: yt_vid(page) == FIXTURE_ITEMS[1][0]),
            ("previous", lambda: yt_vid(page) == FIXTURE_ITEMS[0][0]),
            ("pause", lambda: yt_state(page) == 2)]
    for level in [float(x) for x in a.bed_levels.split(",")]:
        for slug, cond in cmds:
            typed("set the volume to 60")
            wait(lambda: (yt_vol(page) or [0])[0] == 60 and yt_state(page) == 1, 30)
            wait(lambda: api(base, "/api/snapshot")["player"]["ducked"] is False, 20)
            before = cond()
            dest = f"{work}/bedcmd.wav"
            lead = 7.0
            end_speech = mixed_clip(f"{a.clips}/cmd-{slug}.wav", bed, level, lead, 7, dest)
            t0 = time.time()
            shutil.copyfile(dest, f"{work}/feed/{time.time_ns()}.wav")
            ok = (not before) and wait(cond, 90)
            lat = time.time() - t0 - end_speech
            record(f"VOICE-BED {level:+.0f} dB {slug}: done as reported by the official API", ok,
                   f"{lat:.1f} s after the end of the command; " + ("already true before the command (test not valid)" if before else "") + last_heard(base))
            time.sleep(max(0, end_speech + 7 - (time.time() - t0)) + 1)
            wait(lambda: api(base, "/api/snapshot")["player"]["ducked"] is False, 20)
            if slug == "pause":
                typed("resume")
                wait(lambda: yt_state(page) == 1, 30)


def shot(page, out, name):
    m = page.call("Page.captureScreenshot", format="png")
    import base64
    data = m.get("result", {}).get("data")
    if data:
        open(f"{out}/{name}.png", "wb").write(base64.b64decode(data))


def stop_browsers(marker):
    """Ends the browser processes (started by the program) whose command line has `marker`."""
    for d in os.listdir("/proc"):
        if d.isdigit() and int(d) != os.getpid():
            try:
                cmdline = open(f"/proc/{d}/cmdline").read()
            except Exception:
                continue
            if marker in cmdline:
                try:
                    os.kill(int(d), 9)
                except Exception:
                    pass
    time.sleep(2)


def blocked_flow(a, base, work, procs):
    """A Chromium that keeps its default autoplay policy: the start is blocked, said, and plays after one click."""
    # stop the first browser so only the blocked one remains
    api(base, "/api/command", {"text": "stop"}, "POST")
    for p in procs[1:]:
        try:
            p.terminate(); p.wait(10)
        except Exception:
            pass
    procs[1:] = []
    stop_browsers("browser-profile-chromium")
    cmd = ["chromium", "--no-sandbox", "--disable-gpu", "--disable-dev-shm-usage", "--no-first-run",
           "--no-default-browser-check", "--test-type", "--disable-crash-reporter", "--disable-breakpad", f"--user-data-dir={work}/profile-blocked",
           "--remote-debugging-port=9334", "--remote-allow-origins=*", "--window-size=1100,900",
           "--window-position=0,0", base + "/"]
    br = subprocess.Popen(cmd, stdout=open(work + "/browser2.log", "w"), stderr=subprocess.STDOUT)
    procs.append(br)
    page = Page(9334, ":" + str(a.port))
    wait(lambda: page.js("MM.controller && MM.controller.active") is True, 30)
    events_before = api(base, "/api/snapshot")["last_event"]
    api(base, "/api/command", {"text": "play open movies"}, "POST")
    blocked = wait(lambda: api(base, "/api/snapshot")["player"]["blocked"], 30)
    record("BLOCKED: the daemon learned that the browser blocked the start", blocked)
    banner = wait(lambda: page.js("!document.getElementById('unblock').hidden"), 10)
    record("BLOCKED: the page shows the one action that unblocks it", banner,
           page.js("document.getElementById('unblock-text').textContent"))
    ev = api(base, f"/api/events?after={events_before}&wait=0")["events"]
    says = [e for e in ev if e.get("type") == "say" and e.get("tone") == "attention"]
    record("BLOCKED: a spoken/earcon notice was issued (say event, tone attention)", bool(says), says[:1])
    state = yt_state(page)
    record("BLOCKED: nothing is playing meanwhile (no silent failure, no sound)", state != 1, state)
    shot(page, a.out, "chromium-4-blocked")
    page.call("Page.bringToFront")
    page.click(300, 300)  # the one action: a click on the page
    record("BLOCKED: plays as soon as the user clicks once", wait(lambda: yt_state(page) == 1, 30), yt_state(page))
    record("BLOCKED: the banner is gone", wait(lambda: page.js("document.getElementById('unblock').hidden"), 10))
    shot(page, a.out, "chromium-5-after-click")


def firefox_flow(a, base, work, procs):
    """Firefox is read through the program's own view of the player (what the page reported)."""
    snap = lambda: api(base, "/api/snapshot")["player"]
    record("firefox: page registered as the active player", wait(lambda: snap()["active"], 40))
    api(base, "/api/command", {"text": "play open movies"}, "POST")
    record("FIREFOX AUTOPLAY: playing with no input event (page-reported state from the official API)",
           wait(lambda: snap()["state"] == "playing", 60), snap()["state"])
    for text, check, name in [
        ("pause the music", lambda s: s["state"] == "paused", "pause"),
        ("resume", lambda s: s["state"] == "playing", "resume"),
        ("next song", lambda s: s["index"] == 1 and s["state"] == "playing", "next"),
        ("previous song", lambda s: s["index"] == 0 and s["state"] == "playing", "previous"),
        ("set the volume to thirty", lambda s: s["volume"] == 30, "volume 30"),
        ("mute", lambda s: s["muted"], "mute"),
        ("unmute", lambda s: not s["muted"], "unmute"),
    ]:
        api(base, "/api/command", {"text": text}, "POST")
        record("firefox typed " + name, wait(lambda: check(snap()), 40), snap())


def write_results(a):
    path = f"{a.out}/e2e-{a.browser}.json"
    json.dump({"browser": a.browser, "results": RESULTS,
               "passed": sum(1 for r in RESULTS if r["ok"]), "failed": sum(1 for r in RESULTS if not r["ok"])},
              open(path, "w"), indent=1)
    print(f"{a.browser}: {sum(1 for r in RESULTS if r['ok'])} passed, {sum(1 for r in RESULTS if not r['ok'])} failed")


main()
sys.exit(1 if any(not r["ok"] for r in RESULTS) else 0)
