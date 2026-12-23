(() => {
  const MM = (window.MM = window.MM || {});
  const $ = (id) => document.getElementById(id);

  const LABELS = {
    idle: "Idle",
    listening: "Listening",
    interpreting: "Interpreting",
    handing_off: "Working on it",
    error: "Error",
  };

  const KEY_STORE = "mrmanatee.access-key:" + location.host;
  const model = { snap: null, heard: "", resolution: null, shown: null, queue: [], timer: null, shownAt: 0, pttOn: false, note: "" };

  // Talking to the program ------------------------------------------------

  function storedKey() {
    try { return localStorage.getItem(KEY_STORE) || ""; } catch (_) { return ""; }
  }
  function storeKey(k) {
    try { k ? localStorage.setItem(KEY_STORE, k) : localStorage.removeItem(KEY_STORE); } catch (_) { /* private mode */ }
  }

  // A link such as http://host:17480/#key=... carries the key in the fragment,
  // which the browser never sends anywhere.
  (function takeKeyFromFragment() {
    const m = /(?:^#|&)key=([^&]*)/.exec(location.hash);
    if (m) {
      storeKey(decodeURIComponent(m[1]));
      history.replaceState(null, "", location.pathname + location.search);
    }
  })();

  let keyWaiters = [];
  function askForKey(message) {
    $("keybox").hidden = false;
    $("key-error").textContent = message || "";
    $("keybox").scrollIntoView({ block: "start" });
    $("key-input").focus({ preventScroll: true });
    return new Promise((resolve) => keyWaiters.push(resolve));
  }
  $("key-form").addEventListener("submit", (ev) => {
    ev.preventDefault();
    storeKey($("key-input").value.trim());
    $("key-input").value = "";
    $("keybox").hidden = true;
    const w = keyWaiters;
    keyWaiters = [];
    w.forEach((r) => r());
  });

  function authHeader() {
    const key = storedKey();
    return key ? { Authorization: "Bearer " + key } : {};
  }

  async function api(method, path, body, as) {
    for (let attempt = 0; attempt < 3; attempt++) {
      const headers = Object.assign({ "Content-Type": "application/json" }, authHeader());
      const resp = await fetch(path, {
        method,
        headers,
        body: method === "GET" ? undefined : JSON.stringify(body || {}),
      });
      if (resp.status === 401) {
        await askForKey(storedKey() ? "That key was not accepted." : "");
        continue;
      }
      if (as === "blob" && resp.ok) return resp.blob();
      const data = await resp.json().catch(() => ({}));
      if (!resp.ok) throw new Error(data.error || "request failed (" + resp.status + ")");
      return data;
    }
    throw new Error("the access key was not accepted");
  }

  // Rendering ---------------------------------------------------------------

  function describeAction(a) {
    if (!a) return "";
    if (a.kind === "play_queue") return "Playing " + a.items.length + " items for \"" + a.query + "\" in the embedded player";
    if (a.kind === "transport") return "Player command: " + String(a.command.command || "").replace(/_/g, " ") + (a.command.level != null ? " " + a.command.level : "");
    if (a.kind === "open_url") return "Opening " + a.url;
    if (a.kind === "android_play_from_search")
      return 'Android intent: play from search "' + a.query + '" (' + a.media_focus + ") sent to " + a.package;
    if (a.kind === "reply") return a.text;
    return JSON.stringify(a);
  }

  function describeIntent(i) {
    if (!i) return "";
    if (i.skill === "music.play") {
      const parts = ["artist", "song", "album", "playlist", "query"]
        .filter((k) => i[k])
        .map((k) => k + ": " + i[k]);
      return "Play music (" + (parts.join(", ") || "nothing specific") + ")";
    }
    if (i.skill === "playback.control") return "Control the player (" + i.command.replace(/_/g, " ") + (i.level != null ? " " + i.level : "") + ")";
    return "Not a music request";
  }

  function renderMic(live) {
    const p = $("mic-pill");
    p.textContent = live ? "Microphone live" : "Microphone off";
    p.className = "pill " + (live ? "on" : "off");
  }

  function renderListenButton() {
    $("listen").textContent = model.listening ? "Stop listening" : "Start listening";
  }

  function renderPtt() {
    $("ptt").textContent = model.pttOn ? "Send now" : "Talk now";
    $("ptt").classList.toggle("active", model.pttOn);
  }

  function renderState(s) {
    const box = $("status");
    box.className = "card state-" + s.state;
    $("state-name").textContent = LABELS[s.state] || s.state;
    let detail = "";
    const phrase = model.snap ? model.snap.wake_phrase : "";
    if (s.state === "idle") {
      detail = model.note ? model.note : model.listening
        ? 'Waiting for "' + phrase + '".'
        : "Press Start listening, press Talk now, or type a command.";
      if (!model.note && model.snap && !model.snap.config.music.terms_accepted && model.snap.config.music.playback === "embedded") {
        detail = "Accept the YouTube terms below once, then ask for music.";
      }
    } else if (s.state === "listening") {
      detail = "Hearing you. Keep talking, then pause.";
    } else if (s.state === "interpreting") {
      detail = model.heard ? 'Heard: "' + model.heard + '". Asking llmman what you mean.' : "Sending your words to llmman.";
    } else if (s.state === "handing_off") {
      detail = model.resolution ? describeAction(model.resolution.action) : "Working on it.";
    } else if (s.state === "error") {
      detail = s.reason;
    }
    $("state-detail").textContent = detail;
    if (s.state === "handing_off" || (s.state === "idle" && model.resolution)) renderResult();
    model.shown = s;
    model.shownAt = Date.now();
    if (s.state !== "listening" && model.pttOn) {
      model.pttOn = false;
      renderPtt();
    }
    document.title = "Mr. Manatee: " + (LABELS[s.state] || s.state);
  }

  function renderResult() {
    const r = model.resolution;
    if (!r) return;
    $("result").hidden = false;
    $("r-heard").textContent = r.transcript || model.heard || "";
    $("r-intent").textContent = describeIntent(r.intent);
    $("r-action").textContent = describeAction(r.action);
    const note = r.note || "";
    $("r-note").hidden = $("r-note-label").hidden = !note;
    $("r-note").textContent = note;
  }

  // The program can pass through states faster than a person can read them;
  // each one stays on screen for at least dwell_ms.
  function pump() {
    if (model.timer || !model.queue.length) return;
    const dwell = model.snap ? model.snap.dwell_ms : 900;
    const wait = Math.max(0, model.shownAt + dwell - Date.now());
    const next = () => {
      model.timer = null;
      const s = model.queue.shift();
      if (s) renderState(s);
      pump();
    };
    if (!model.shown || wait === 0) next();
    else model.timer = setTimeout(next, wait);
  }

  function enqueue(s) {
    model.queue.push(s);
    pump();
  }

  function escapeHtml(t) {
    return t.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
  }

  function applySnapshot(snap, first) {
    model.snap = snap;
    model.listening = snap.mic_live;
    renderMic(snap.mic_live);
    renderListenButton();
    $("hint").innerHTML = 'Say <b>"' + escapeHtml(snap.wake_phrase) + ', play Nirvana"</b>';
    $("server-set").hidden = snap.platform !== "desktop";
    $("terms").hidden = snap.config.music.terms_accepted || snap.config.music.playback !== "embedded";
    $("empty-hint").textContent = '"' + snap.wake_phrase + ', play Nirvana"';
    $("terms-gate").hidden = snap.config.music.terms_accepted || snap.config.music.playback !== "embedded";
    if (MM.controller && MM.controller.snap) {
      MM.controller.snap = Object.assign(MM.controller.snap, snap);
      if (MM.syncPlayback) MM.syncPlayback().catch((e) => console.error(e));
    }
    const src = $("source");
    src.hidden = snap.mic_source === "device";
    src.textContent = snap.mic_source === "feed"
      ? "Audio comes from WAV files in a folder, not from a microphone."
      : snap.mic_source === "none" ? "This build has no microphone support. Type commands instead." : "";
    if (first && snap.last_resolution) {
      model.resolution = snap.last_resolution;
      model.heard = snap.last_resolution.transcript || "";
    }
    if (!model.shown) renderState(snap.state);
    else if (model.queue.length === 0 && model.shown.state === "idle") renderState(model.shown);
  }

  function onEvent(e) {
    if (e.type === "state") {
      if (e.state.state === "listening") {
        model.note = "";
        model.heard = "";
      }
      enqueue(e.state);
    } else if (e.type === "mic") {
      model.listening = e.live;
      renderMic(e.live);
      renderListenButton();
    } else if (e.type === "heard") {
      model.heard = e.transcript;
      if (!e.woke) {
        model.note = 'Heard "' + e.transcript + '". It did not start with "' + model.snap.wake_phrase + '", so I ignored it.';
        if (model.shown && model.shown.state === "idle" && !model.queue.length) renderState(model.shown);
      }
      if (model.shown && model.shown.state === "interpreting") renderState(model.shown);
    } else if (e.type === "resolved") {
      model.resolution = e.resolution;
    }
    if (MM.onPlayerEvent) MM.onPlayerEvent(e);
  }

  async function follow(after) {
    let last = after;
    for (;;) {
      try {
        const r = await api("GET", "/api/events?after=" + last + "&wait=25");
        r.events.forEach(onEvent);
        last = r.last;
      } catch (_) {
        await new Promise((res) => setTimeout(res, 2000));
      }
    }
  }

  // Controls --------------------------------------------------------------

  $("listen").addEventListener("click", async () => {
    try {
      applySnapshot(await api("POST", "/api/listening", { on: !model.listening }));
    } catch (_) { /* the error state event already shows the reason */ }
  });

  $("ptt").addEventListener("click", async () => {
    try {
      if (!model.pttOn) {
        model.pttOn = true;
        renderPtt();
        await api("POST", "/api/ptt/start");
      } else {
        model.pttOn = false;
        renderPtt();
        await api("POST", "/api/ptt/stop");
      }
    } catch (_) {
      model.pttOn = false;
      renderPtt();
    }
  });

  $("typed").addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const input = $("typed-input");
    const text = input.value.trim();
    if (!text) return;
    input.value = "";
    model.heard = text;
    try { await api("POST", "/api/command", { text }); } catch (_) { /* shown as error state */ }
  });

  $("accept-terms").addEventListener("click", async () => {
    try {
      applySnapshot(await api("PUT", "/api/settings", { music: { terms_accepted: true } }));
    } catch (err) {
      $("state-detail").textContent = err.message;
    }
  });

  $("status").addEventListener("click", () => {
    if (model.shown && model.shown.state === "error") api("POST", "/api/dismiss").catch(() => {});
  });

  // Settings --------------------------------------------------------------

  function fillSettings() {
    const snap = model.snap;
    const c = snap.config;
    const box = $("presets");
    box.innerHTML = "";
    for (const p of snap.presets) {
      const b = document.createElement("button");
      b.type = "button";
      b.className = "chip";
      b.textContent = p;
      b.dataset.phrase = p;
      b.addEventListener("click", () => {
        $("phrase").value = p;
        syncPreset();
      });
      box.appendChild(b);
    }
    $("phrase").value = c.wake.phrase;
    syncPreset();
    $("llm-url").value = c.llmman.base_url;
    $("llm-key").value = "";
    $("llm-key").placeholder = snap.secrets.llmman_api_key ? "A key is stored. Type to replace it." : "";
    $("llm-key-clear").checked = false;
    $("speech-model").value = c.llmman.speech_model;
    $("chat-model").value = c.llmman.chat_model;
    $("tts-model").value = c.llmman.tts_model || "";
    $("yt-key").value = "";
    $("yt-key").placeholder = snap.secrets.youtube_api_key ? "A key is stored. Type to replace it." : "";
    $("yt-key-clear").checked = false;
    $("listen-start").checked = !!c.audio.listen_on_start;
    $("listen-playing").checked = c.audio.listen_while_playing !== false;
    $("open-start").checked = !!c.ui.open_on_start;
    $("ui-launch").value = c.ui.launch;
    $("playback").value = c.music.playback;
    $("terms").checked = !!c.music.terms_accepted;
    $("vol-step").value = c.music.volume_step;
    $("duck").value = c.music.duck_percent;
    $("srv-bind").value = c.server.bind;
    $("srv-port").value = c.server.port;
    $("srv-key").value = "";
    $("srv-key").placeholder = snap.secrets.access_key ? "A key is stored. Type to replace it." : "";
    $("srv-hosts").value = (c.server.allowed_hosts || []).join(", ");
    $("settings-error").textContent = "";
    $("check-result").textContent = "";
  }

  function syncPreset() {
    const v = $("phrase").value.trim().toLowerCase();
    for (const b of $("presets").children) {
      b.setAttribute("aria-pressed", String(b.dataset.phrase.toLowerCase() === v));
    }
  }

  $("phrase").addEventListener("input", syncPreset);

  $("open-settings").addEventListener("click", () => {
    fillSettings();
    $("settings").hidden = false;
    $("settings").scrollIntoView({ block: "start" });
    $("settings-title").focus({ preventScroll: true });
  });
  function closeSettings() {
    $("settings").hidden = true;
    $("open-settings").scrollIntoView({ block: "nearest" });
  }
  $("close-settings").addEventListener("click", closeSettings);

  $("check").addEventListener("click", async () => {
    $("check-result").textContent = "Checking...";
    try {
      const r = await api("POST", "/api/llmman/check");
      $("check-result").textContent = "Connected. " + r.models.length + " models available.";
    } catch (err) {
      $("check-result").textContent = err.message;
    }
  });

  $("settings-form").addEventListener("submit", async (ev) => {
    ev.preventDefault();
    const patch = {
      wake: { phrase: $("phrase").value.trim() },
      llmman: {
        base_url: $("llm-url").value,
        speech_model: $("speech-model").value,
        chat_model: $("chat-model").value,
        tts_model: $("tts-model").value,
      },
      music: {
        playback: $("playback").value,
        terms_accepted: $("terms").checked,
        volume_step: parseInt($("vol-step").value, 10) || 10,
        duck_percent: Math.min(100, Math.max(0, parseInt($("duck").value, 10) || 0)),
      },
      ui: { open_on_start: $("open-start").checked, launch: $("ui-launch").value },
      audio: { listen_on_start: $("listen-start").checked, listen_while_playing: $("listen-playing").checked },
      server: {
        bind: $("srv-bind").value,
        allowed_hosts: $("srv-hosts").value.split(",").map((h) => h.trim()).filter(Boolean),
      },
    };
    const port = parseInt($("srv-port").value, 10);
    if (port > 0) patch.server.port = port;
    // A secret that was left empty is not sent, so it stays as it is.
    if ($("llm-key-clear").checked) patch.llmman.api_key = "";
    else if ($("llm-key").value) patch.llmman.api_key = $("llm-key").value;
    if ($("yt-key-clear").checked) patch.music.youtube_api_key = "";
    else if ($("yt-key").value) patch.music.youtube_api_key = $("yt-key").value;
    if ($("srv-key").value) patch.server.access_key = $("srv-key").value;
    try {
      applySnapshot(await api("PUT", "/api/settings", patch));
      closeSettings();
    } catch (err) {
      $("settings-error").textContent = err.message;
    }
  });

  (async () => {
    try {
      const snap = await api("GET", "/api/snapshot");
      applySnapshot(snap, true);
      MM.authHeader = authHeader;
      MM.storedKey = storedKey;
      if (MM.initPlayer) await MM.initPlayer(api, snap);
      follow(snap.last_event);
    } catch (err) {
      $("state-name").textContent = "Error";
      $("state-detail").textContent = err.message;
    }
  })();
})();
