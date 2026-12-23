// The YouTube provider: YouTube's official embedded player, controlled only
// through its documented IFrame Player API
// (https://developers.google.com/youtube/iframe_api_reference).
//
// Provider interface. Another provider's official embeddable player can be
// added by registering an object with these members in window.MM.providers:
//
//   id, name                       strings
//   mount(box, ctx) -> Promise     prepare the player area `box`; ctx is
//                                  { identity, onState, onItemError, onBlocked }
//   playQueue(tracks, index, opts) load tracks[index] and play it; opts has
//                                  { autoplay, volume, muted }
//   pause(), resume(), stop()
//   next(), previous()             move within the loaded queue
//   setVolume(0..100), getVolume(), mute(), unmute(), isMuted()
//   state()  -> "idle"|"buffering"|"playing"|"paused"|"ended"|"stopped"
//   title()  -> string of the current item, or ""
//   index()  -> position in the queue
//   unlock() called from a user gesture after a blocked start
//   attribution                    { name, termsUrl, privacyUrl }
//
// The player is an ordinary visible element of the page. Nothing here injects
// script into the player's frame, touches its controls, hides, shrinks or
// covers it, or reads its media.
(() => {
  const MM = (window.MM = window.MM || {});
  MM.providers = MM.providers || {};

  const ORIGIN = "https://www.youtube.com";
  const WATCHDOG_MS = 6000;
  // YT.PlayerState: UNSTARTED -1, ENDED 0, PLAYING 1, PAUSED 2, BUFFERING 3, CUED 5.

  function loadApi() {
    return new Promise((resolve, reject) => {
      if (window.YT && window.YT.Player) return resolve();
      const prev = window.onYouTubeIframeAPIReady;
      window.onYouTubeIframeAPIReady = () => {
        if (prev) prev();
        resolve();
      };
      const s = document.createElement("script");
      s.src = ORIGIN + "/iframe_api";
      s.onerror = () => reject(new Error("could not load the YouTube IFrame Player API"));
      document.head.appendChild(s);
    });
  }

  class YouTubeProvider {
    constructor() {
      this.id = "youtube";
      this.name = "YouTube";
      this.attribution = {
        name: "YouTube",
        termsUrl: "https://www.youtube.com/t/terms",
        privacyUrl: "https://policies.google.com/privacy",
      };
      this.box = null;
      this.player = null;
      this.ready = null;
      this.tracks = [];
      this.at = 0;
      this.st = "idle";
      this.ctx = null;
      this.wanted = false; // an autoplayed start is expected
      this.watchdog = null;
      this.reportedBlocked = false;
    }

    async mount(box, ctx) {
      this.box = box;
      this.ctx = ctx;
      await loadApi();
    }

    srcFor(id, autoplay) {
      const q = new URLSearchParams({
        enablejsapi: "1",
        origin: location.origin,
        playsinline: "1",
        autoplay: autoplay ? "1" : "0",
        rel: "0",
      });
      if (this.ctx.identity) q.set("widget_referrer", this.ctx.identity);
      return ORIGIN + "/embed/" + encodeURIComponent(id) + "?" + q.toString();
    }

    ensurePlayer(first, autoplay, opts) {
      if (this.ready) return this.ready;
      this.box.textContent = "";
      const frame = document.createElement("iframe");
      frame.id = "yt-frame";
      frame.title = "YouTube video player";
      frame.width = "100%";
      frame.height = "100%";
      frame.src = this.srcFor(first.id, opts.autoplay !== false);
      frame.setAttribute("allow", "autoplay; encrypted-media; picture-in-picture; fullscreen");
      frame.setAttribute("allowfullscreen", "");
      frame.setAttribute("referrerpolicy", "strict-origin-when-cross-origin");
      frame.setAttribute("frameborder", "0");
      this.box.appendChild(frame);
      this.ready = new Promise((resolve) => {
        // Its methods exist only once it is ready.
        const player = new window.YT.Player("yt-frame", {
          events: {
            onReady: () => {
              this.player = player;
              this.applyVolume(opts);
              resolve(this.player);
            },
            onStateChange: (e) => this.onStateChange(e.data),
            onError: (e) => this.onError(e.data),
            onAutoplayBlocked: () => this.blocked("the browser blocked autoplay"),
          },
        });
      });
      return this.ready;
    }

    applyVolume(opts) {
      if (!this.player || !opts) return;
      if (typeof opts.volume === "number") this.player.setVolume(opts.volume);
      if (opts.muted) this.player.mute();
      else if (opts.muted === false && this.player.isMuted()) this.player.unMute();
    }

    blocked(reason) {
      if (this.reportedBlocked) return;
      this.reportedBlocked = true;
      this.ctx.onBlocked(reason);
    }

    armWatchdog() {
      clearTimeout(this.watchdog);
      if (!this.wanted) return;
      this.watchdog = setTimeout(() => {
        if (this.wanted && this.st !== "playing" && this.st !== "buffering") {
          this.blocked("playback did not start");
        }
      }, WATCHDOG_MS);
    }

    onStateChange(code) {
      const map = { "-1": "buffering", 0: "ended", 1: "playing", 2: "paused", 3: "buffering", 5: "stopped" };
      const next = map[String(code)];
      if (!next) return;
      this.st = next;
      if (next === "playing") {
        this.wanted = false;
        this.reportedBlocked = false;
        clearTimeout(this.watchdog);
      }
      this.ctx.onState(next);
    }

    onError(code) {
      clearTimeout(this.watchdog);
      this.wanted = false;
      this.ctx.onItemError(this.at, code);
    }

    async playQueue(tracks, index, opts) {
      this.tracks = tracks;
      this.at = Math.max(0, Math.min(index, tracks.length - 1));
      const t = this.tracks[this.at];
      if (!t) return;
      const autoplay = opts.autoplay !== false;
      this.wanted = autoplay;
      this.reportedBlocked = false;
      const created = !this.ready;
      const p = await this.ensurePlayer(t, autoplay, opts);
      if (this.tracks !== tracks) {
        // Stopped while the frame loaded: its own autoplay may still start it.
        if (!this.tracks.length) p.stopVideo();
        return;
      }
      this.applyVolume(opts);
      this.st = autoplay ? "buffering" : "stopped";
      if (!created) {
        if (autoplay) p.loadVideoById(t.id);
        else p.cueVideoById(t.id);
      }
      this.armWatchdog();
    }

    next() {
      if (this.at + 1 < this.tracks.length) {
        return this.playQueue(this.tracks, this.at + 1, { autoplay: true });
      }
    }

    previous() {
      return this.playQueue(this.tracks, Math.max(0, this.at - 1), { autoplay: true });
    }

    pause() {
      this.wanted = false;
      if (this.player) this.player.pauseVideo();
    }

    resume() {
      if (!this.player) return;
      this.wanted = true;
      this.armWatchdog();
      this.player.playVideo();
    }

    stop() {
      this.wanted = false;
      this.tracks = [];
      clearTimeout(this.watchdog);
      if (this.player) {
        this.player.stopVideo();
        this.st = "stopped";
      }
    }

    unlock() {
      if (this.player && this.wanted) this.player.playVideo();
    }

    setVolume(n) {
      if (this.player) this.player.setVolume(Math.max(0, Math.min(100, Math.round(n))));
    }

    getVolume() {
      return this.player && this.player.getVolume ? this.player.getVolume() : 100;
    }

    mute() {
      if (this.player) this.player.mute();
    }

    unmute() {
      if (this.player) this.player.unMute();
    }

    isMuted() {
      return !!(this.player && this.player.isMuted && this.player.isMuted());
    }

    state() {
      return this.st;
    }

    title() {
      const t = this.tracks[this.at];
      return (t && t.title) || "";
    }

    index() {
      return this.at;
    }

    destroy() {
      clearTimeout(this.watchdog);
      if (this.player && this.player.destroy) this.player.destroy();
      this.player = null;
      this.ready = null;
      this.firstLoadDone = false;
    }
  }

  MM.providers.youtube = () => new YouTubeProvider();
})();
