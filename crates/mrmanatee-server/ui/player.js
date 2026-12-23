// The player area: one provider (see providers/youtube.js) shown in the page,
// driven by commands from the program and reporting back what it does.
// Exactly one connected page is the active player; the others show the state
// and can take over.
(() => {
  const MM = (window.MM = window.MM || {});

  const pageId = "p" + Array.from(crypto.getRandomValues(new Uint8Array(9)), (b) => b.toString(16).padStart(2, "0")).join("");
  const $ = (id) => document.getElementById(id);

  const C = {
    pageId,
    api: null,
    snap: null,
    active: false,
    provider: null,
    providerName: "youtube",
    pending: null, // a load waiting until the player is on screen
    loading: null, // the load the provider is getting ready
    resumeLater: false, // a resume waiting until the player is on screen
    epoch: 0, // changes when this page stops being the player
    loadGen: 0, // changes when a newer load or a stop supersedes a load
    mounting: null,
    embedded: false,
    wired: false,
    inView: true,
    blocked: false,
    ducks: new Map(),
    // The volume the user asked for. The player's own getVolume() lags a
    // moment behind setVolume(), so the page keeps its own copy for restoring
    // after the music was lowered.
    volume: 100,
    muted: false,
    lowered: false,
    titleTimer: null,
    heartbeat: null,
    say: { count: 0, playing: new Set() }, // replies played so far, and those still sounding
  };
  MM.controller = C;

  const visible = () => document.visibilityState === "visible";
  const onScreen = () => visible() && C.inView;

  const activated = () => !!(navigator.userActivation && navigator.userActivation.hasBeenActive);

  async function post(path, body) {
    return C.api("POST", path, Object.assign({ page: pageId, activated: activated() }, body || {}));
  }

  function reportState(extra) {
    if (!C.active || !C.provider) return;
    const p = C.provider;
    post("/api/player/report", {
      report: Object.assign(
        {
          kind: "state",
          state: p.state(),
          index: p.index(),
          title: p.title() || null,
          volume: C.volume,
          muted: p.isMuted(),
        },
        extra || {}
      ),
    }).catch(() => {});
  }

  function showBanner(text) {
    C.blocked = true;
    $("unblock").hidden = false;
    $("unblock-text").textContent = text;
  }

  function hideBanner() {
    C.blocked = false;
    $("unblock").hidden = true;
  }

  function reportBlocked(reason, text) {
    showBanner(text);
    if (C.active) post("/api/player/report", { report: { kind: "blocked", reason } }).catch(() => {});
  }

  function ensureProvider() {
    if (C.provider) return Promise.resolve(C.provider);
    if (!C.mounting) {
      const epoch = C.epoch;
      C.mounting = mountProvider(epoch).finally(() => {
        C.mounting = null;
      });
    }
    return C.mounting;
  }

  async function mountProvider(epoch) {
    const make = MM.providers[C.providerName];
    const p = make();
    p.ctx = null;
    const ctx = {
      identity: C.snap && C.snap.app_id ? "https://" + C.snap.app_id : "",
      onState: (s) => {
        if (s === "playing") {
          hideBanner();
          clearTimeout(C.titleTimer);
          // The title is known a moment after playback begins.
          C.titleTimer = setTimeout(() => reportState(), 1500);
        }
        reportState();
        renderNow();
      },
      onItemError: (index, code) => {
        if (C.active) post("/api/player/report", { report: { kind: "item_error", index, code } }).catch(() => {});
      },
      onBlocked: (reason) =>
        reportBlocked(
          reason,
          "Your browser blocked the sound. Click anywhere on this page once and the music starts."
        ),
    };
    await p.mount($("player-box"), ctx);
    if (epoch !== C.epoch) {
      p.stop();
      $("player-box").textContent = "";
      return null;
    }
    C.provider = p;
    return p;
  }

  // The volume to play at now: the user's, or lower while something ducks it.
  const level = () => (C.ducks.size > 0 ? Math.min(C.volume, ...C.ducks.values()) : C.volume);

  // Keeps an autoplayed load until the player is on screen.
  function defer(cmd) {
    C.pending = cmd;
    reportBlocked(
      "hidden",
      "This page is hidden. Bring the Mr. Manatee window to the front and the music starts."
    );
  }

  async function applyLoad(cmd, gen) {
    // Pause and resume change `autoplay` of the load that is on its way.
    C.loading = cmd;
    let p = await ensureProvider();
    // A mount begun before this page last changed owner ends empty.
    if (!p && gen === C.loadGen) p = await ensureProvider();
    if (!p || gen !== C.loadGen) return;
    const autoplay = cmd.autoplay;
    if (autoplay && !onScreen()) return defer(cmd);
    await p.playQueue(cmd.tracks, cmd.index, { autoplay, volume: level(), muted: C.muted });
    if (gen !== C.loadGen) return;
    C.loading = null;
    // Commands that arrived while the player was getting ready.
    p.setVolume(level());
    if (C.muted) p.mute();
    else p.unmute();
    if (autoplay && !cmd.autoplay) p.pause();
    reportState();
    renderNow();
  }

  // The provider's policy: start automatic playback only when the player is
  // on screen (this page visible, more than half of the player in view).
  async function load(cmd) {
    const gen = ++C.loadGen;
    C.resumeLater = false;
    C.volume = cmd.volume;
    C.muted = cmd.muted;
    if (cmd.autoplay && !onScreen()) return defer(cmd);
    C.pending = null;
    await applyLoad(cmd, gen);
  }

  function resumePending() {
    if (!onScreen()) return;
    if (C.pending) {
      const cmd = C.pending;
      C.pending = null;
      C.resumeLater = false;
      if (!cmd.autoplay) hideBanner();
      applyLoad(cmd, C.loadGen).catch((e) => console.error(e));
    } else if (C.resumeLater) {
      C.resumeLater = false;
      C.provider && C.provider.resume();
    }
  }

  function setDuck(source, on, percent) {
    if (on) C.ducks.set(source, percent);
    else C.ducks.delete(source);
    if (C.provider) C.provider.setVolume(level());
  }

  function execute(cmd) {
    const p = C.provider;
    const next = C.pending || C.loading;
    switch (cmd.cmd) {
      case "load":
        load(cmd).catch((e) => console.error(e));
        return;
      case "pause":
        C.resumeLater = false;
        if (next) next.autoplay = false;
        p && p.pause();
        break;
      case "resume":
        if (next) next.autoplay = true;
        if (!onScreen()) {
          C.resumeLater = true;
          return;
        }
        p && p.resume();
        break;
      case "stop":
        C.pending = null;
        C.loading = null;
        C.resumeLater = false;
        C.loadGen++;
        p && p.stop();
        break;
      case "set_volume":
        C.volume = cmd.level;
        if (p) p.setVolume(level());
        break;
      case "mute": C.muted = true; p && p.mute(); break;
      case "unmute": C.muted = false; p && p.unmute(); break;
      case "duck": setDuck("wake", cmd.on, cmd.percent); break;
      case "deactivate":
        setActive(false);
        return;
      default: return;
    }
    setTimeout(() => reportState(), 250);
  }

  // Every change of who plays goes through here, so a page that stops being
  // the player also stops its own sound and drops what was still on its way.
  function setActive(on) {
    if (on) {
      C.active = true;
      renderActive();
      return;
    }
    C.active = false;
    C.epoch++;
    C.loadGen++;
    C.say.playing.forEach((stop) => stop());
    C.pending = null;
    C.loading = null;
    C.resumeLater = false;
    if (C.provider) {
      C.provider.stop();
      C.provider = null;
    }
    $("player-box").textContent = "";
    hideBanner();
    renderActive();
  }

  // Spoken replies and earcons play in the page that plays the music, and
  // the music is lowered while they do.
  async function fetchAudio(path) {
    const headers = {};
    const key = MM.storedKey ? MM.storedKey() : "";
    if (key) headers["Authorization"] = "Bearer " + key;
    const r = await fetch(path, { headers });
    if (!r.ok) throw new Error("no audio");
    return URL.createObjectURL(await r.blob());
  }

  async function playSay(e) {
    const duckPercent = C.snap ? C.snap.config.music.duck_percent : 20;
    const path = e.audio ? "/api/say/" + e.audio_id + ".wav" : "/api/earcon/" + e.tone + ".wav";
    const epoch = C.epoch;
    let url;
    try {
      url = await fetchAudio(path);
    } catch (_) {
      return;
    }
    if (C.epoch !== epoch) {
      URL.revokeObjectURL(url);
      return;
    }
    // Each reply ducks under a key of its own: the music stays lowered until the last one ends.
    const duck = "say" + ++C.say.count;
    setDuck(duck, true, duckPercent);
    const audio = new Audio(url);
    let finished = false;
    const done = () => {
      if (finished) return;
      finished = true;
      clearTimeout(guard);
      URL.revokeObjectURL(url);
      C.say.playing.delete(stop);
      setDuck(duck, false);
    };
    const stop = () => {
      audio.pause();
      done();
    };
    C.say.playing.add(stop);
    // Some outputs never report the end of a short sound: restore the music
    // after the sound's own length (or a short limit) in any case.
    let guard = setTimeout(done, 12000);
    audio.addEventListener("loadedmetadata", () => {
      if (isFinite(audio.duration)) {
        clearTimeout(guard);
        guard = setTimeout(done, audio.duration * 1000 + 1500);
      }
    });
    audio.addEventListener("ended", done);
    audio.addEventListener("error", done);
    try {
      await audio.play();
    } catch (_) {
      if (finished) return;
      done();
      showBanner("Your browser blocked the sound. Click anywhere on this page once to allow it.");
    }
  }

  function onEvent(e) {
    if (e.type === "page_command" && e.target === pageId) {
      execute(e.cmd);
    } else if (e.type === "player") {
      C.snap && (C.snap.player = e.player);
      setActive(e.player.active === pageId);
      renderNow();
    } else if (e.type === "say") {
      $("say-line").textContent = e.text;
      $("say-line").hidden = false;
      clearTimeout(C.sayTimer);
      C.sayTimer = setTimeout(() => ($("say-line").hidden = true), 15000);
      if (C.active) playSay(e);
    }
  }
  MM.onPlayerEvent = onEvent;

  function renderActive() {
    const pl = C.snap && C.snap.player;
    const others = pl ? pl.pages.filter((p) => p.id !== pageId).length : 0;
    $("takeover").hidden = C.active || !(pl && pl.active);
    $("takeover-text").textContent = "Another Mr. Manatee page is playing the music. This page shows its state.";
    $("player-box").hidden = !C.active && !!(pl && pl.active);
    $("pages-note").textContent = others ? others + " other page" + (others > 1 ? "s" : "") + " open." : "";
  }

  function renderNow() {
    const pl = C.snap && C.snap.player;
    const state = (pl && pl.state) || "idle";
    const title = (pl && pl.title) || "";
    const labels = { idle: "Nothing playing", buffering: "Starting", playing: "Playing", paused: "Paused", ended: "Finished", stopped: "Stopped" };
    $("now-state").textContent = labels[state] || state;
    $("now-title").textContent = title;
    $("now-volume").textContent = pl ? (pl.muted ? "muted" : "volume " + pl.volume + "%") : "";
    $("now-queue").textContent = pl && pl.queue_len ? "item " + (pl.index + 1) + " of " + pl.queue_len : "";
  }

  async function register() {
    const r = await post("/api/page/register", { visible: onScreen() });
    C.snap.player = r.player;
    setActive(r.active);
    renderNow();
  }

  function unregister() {
    return fetch("/api/page/unregister", {
      method: "POST",
      keepalive: true,
      headers: Object.assign({ "Content-Type": "application/json" }, MM.authHeader ? MM.authHeader() : {}),
      body: JSON.stringify({ page: pageId }),
    }).catch(() => {});
  }

  // The listeners are added once; each checks C.embedded, so the playback
  // mode can change while the page is open.
  function wire() {
    new IntersectionObserver(
      (entries) => {
        C.inView = entries[0].intersectionRatio > 0.5;
        if (C.embedded) resumePending();
      },
      { threshold: [0, 0.5, 0.51, 1] }
    ).observe($("player-box"));
    document.addEventListener("visibilitychange", () => {
      if (!C.embedded) return;
      resumePending();
      post("/api/page/heartbeat", { visible: onScreen() }).catch(() => {});
    });
    // A click or key press is the user gesture a browser asks for.
    const unlock = () => {
      if (C.blocked && C.provider) C.provider.unlock();
    };
    document.addEventListener("pointerdown", unlock, true);
    document.addEventListener("keydown", unlock, true);
    $("takeover-btn").addEventListener("click", async () => {
      await post("/api/page/claim").catch(() => {});
    });
    window.addEventListener("pagehide", () => {
      if (C.embedded) unregister();
    });
  }

  async function setEmbedded(on) {
    $("player-card").hidden = !on;
    if (on === C.embedded) return;
    C.embedded = on;
    if (!on) {
      clearInterval(C.heartbeat);
      C.heartbeat = null;
      setActive(false);
      await unregister();
      return;
    }
    if (!C.wired) {
      C.wired = true;
      wire();
    }
    await register();
    C.heartbeat = setInterval(async () => {
      try {
        const r = await post("/api/page/heartbeat", { visible: onScreen() });
        if (!r.known) await register();
      } catch (_) { /* the program is gone; the next beat tries again */ }
    }, 8000);
    renderNow();
  }

  MM.initPlayer = function (api, snap) {
    C.api = api;
    C.snap = snap;
    return setEmbedded(snap.config.music.playback === "embedded");
  };

  MM.syncPlayback = function () {
    return C.api ? setEmbedded(C.snap.config.music.playback === "embedded") : Promise.resolve();
  };
})();
