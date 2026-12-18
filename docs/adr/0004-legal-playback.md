# ADR 0004: Legal playback

Status: accepted (rewritten for embedded playback, 2026-12-17; settings, player methods and check order revised 2026-12-18)

This is an engineering reading of published terms and documentation, not legal
advice. Read the sources yourself before relying on any of it.

## Context

"Mr. Manatee, play Nirvana" must end with music playing, and the person in the
room must be able to control it by voice, with nothing to click in normal use.
A hand-off to another application cannot offer that: after the hand-off
nothing is under the app's control. The music therefore plays inside the Mr.
Manatee web page, in the provider's official embedded player, controlled only
through that player's official API. The hand-off remains as a fallback and as
a selectable mode.

## What was checked, and what it showed

All pages below were fetched on 2026-12-17.

* `https://music.youtube.com/` answers with `x-frame-options: SAMEORIGIN`
  (checked with a plain `HEAD` request). A browser refuses to show it inside
  a frame of another origin. Removing or rewriting that header, proxying the
  page or loading it in a modified web view would be needed to get around the
  refusal, and none of that is done.
* `https://www.youtube.com/embed/<id>` carries no `x-frame-options` header and
  is YouTube's official embedded player, made to be framed. It is controlled
  by the IFrame Player API,
  https://developers.google.com/youtube/iframe_api_reference (last updated
  2026-12-03 per the page). That is the embedded page used.
* Alternatives considered: embedding YouTube Music itself (refused by the
  header above), the YouTube Music app or website through a hand-off (no
  control afterwards, kept as fallback), another provider's embeddable player
  (the page has a small provider interface so one can be added; only YouTube
  is implemented).

## What each platform does now

| Platform | After "play Nirvana" |
|---|---|
| Linux, macOS, Windows | The program searches once with the YouTube Data API, builds a queue, and the Mr. Manatee page (already open, or opened by the program) loads it in the embedded player. Music starts by itself when the browser allows sound without a click (see below); otherwise the page says so by voice and on screen, and one click starts it. Pause, resume, next, previous, volume, mute and "what is playing" act on the player. |
| Android, iOS | The same page and the same player inside the app's web view, which is configured so that media may start without a gesture and plays inline. |
| Any platform, no API key | Search is impossible through an allowed route. The app says so by voice and on screen, tells the user where to set the key, and falls back to the hand-off: a YouTube Music search link (desktop, iOS) or the documented play-from-search intent (Android). This is checked first, whether or not the YouTube terms were accepted, because the hand-off uses neither the embedded player nor the Data API. |
| Playback mode "handoff" in the settings | The previous behaviour: the official YouTube Music client is asked to play; no pause, next or volume afterwards. |

## Sources read and the obligations they put on this app

1. **Required Minimum Functionality**,
   https://developers.google.com/youtube/terms/required-minimum-functionality
   (last updated 2026-12-03).
   * *Identification through the HTTP Referer header.* Clients of the embedded
     player must identify themselves; the browser does it automatically when
     the page does not suppress the Referer. The page sends
     `Referrer-Policy: strict-origin-when-cross-origin` (the first version sent
     `no-referrer`, which makes the player fail with error 153) and the frame
     has `referrerpolicy="strict-origin-when-cross-origin"`; the page address
     is also given as the `origin` player parameter. For web views the document
     asks for the application identifier as the Referer domain. The apps load
     the page from the local server, so the Referer is the local page; the app
     identifier `org.llmman.mrmanatee` is also passed as `widget_referrer`
     (a documented player parameter). Whether that satisfies the identifier
     rule in each web view is NOT VERIFIED (no device).
   * *Size.* Viewport of at least 200 by 200 pixels, 480 by 270 recommended for
     16:9. The player box is never smaller than 270 pixels high and fills the
     card width; the page layout does not shrink it.
   * *Autoplay and scripted playback.* Start automatic playback only when the
     player is visible and more than half of it is in view; no more than one
     automatically playing player per page. The page checks
     `document.visibilityState` and an `IntersectionObserver` (more than 50 %)
     before it starts a queue and holds the start, saying so, until the page is
     in view. One player exists per page and only the active page has one.
   * *No overlays, no hiding.* Nothing is drawn over the player or its
     controls; branding and controls are the provider's own. The settings and
     the access key form are cards in the normal flow of the page: the
     settings open below the player card and are scrolled into view, and the
     access key form sits above the status card. No element of the page is
     `position: fixed`, `absolute` or `sticky`, and the style sheet has no
     `z-index`, so nothing can be stacked in front of any part of the player
     box while it holds a player. The box has no rounded corners and does not
     clip its content, so the player's corners are shown as the provider
     draws them (the surrounding card keeps its own radius and clips nothing).
     `scripts/e2e_browser.py` checks this in a real Chromium while the player
     reports state 1 (playing): with the settings open, on a phone-sized
     viewport with the settings open, with the access key form shown, and
     after each is closed, the browser's `elementFromPoint` at the centre and
     near the four corners of the player frame returns the player's frame, no
     positioned element of the page meets the frame, and the state is still
     1.
   * *WebView type.* The apps use the operating system's own web view (Android
     WebView, WKWebView).
2. **Developer Policies**,
   https://developers.google.com/youtube/terms/developer-policies (last
   updated 2026-11-06).
   * *Background players.* The policies forbid features that play from "a
     background player, meaning a player that is not displayed in the page,
     tab, or screen that the user is viewing". The player is always a visible
     element of the page. If the page is hidden when a start is requested, the
     start waits. A page that is open in a background tab is not a place music
     starts in; the program opens its own window when no page is connected.
     Consequence for "hands-free": the Mr. Manatee page has to be on screen
     (a window of its own is the intended setup); music is not started in a
     tab nobody looks at.
   * *Privacy policy and terms.* Clients must display a link to the YouTube
     Terms of Service, state that users agree to be bound by them, require the
     user to agree to a privacy policy before using the features, make it
     prominent, say that YouTube API Services are used and link the Google
     Privacy Policy. The page shows a one-time agreement before it plays in the
     embedded player (stored as `music.terms_accepted`; `mrmanatee accept-terms`
     records the same decision), keeps the links in the footer and next to the
     player, and `PRIVACY.md` says what is collected, including that YouTube
     may set cookies in the browser when the player loads. Until it is
     accepted, a play request that would use the embedded player (a key is
     set) is answered with a spoken request to accept, and nothing is loaded.
     Without a key nothing is searched and nothing is loaded in the embedded
     player: the app says the key is missing and hands off to YouTube Music, so
     the terms are asked for only when a play in the embedded player would
     otherwise happen.
   * *Data storage.* API data may be stored for no more than 30 days. The app
     keeps the search result only in memory for the running queue; nothing is
     written to disk.
   * *Made for Kids.* Clients must look up the made-for-kids status of each
     embedded video and turn off tracking for those
     (https://developers.google.com/youtube/data/guides/made_for_kids_status).
     The app does not play those videos at all: after the search it makes one
     `videos.list` call with `part=status` for the found ids (one quota unit,
     the 10 000 unit bucket, not a search) and drops items that are made for
     kids or not embeddable.
   * *Credentials.* API keys must not be embedded in open source projects. The
     key is the user's own, kept in their configuration file and never in the
     repository.
   * *Autoplay data.* Autoplay shares playback data with YouTube at page load;
     the privacy notice says so.
3. **API Services Terms of Service**,
   https://developers.google.com/youtube/terms/api-services-terms-of-service
   (last updated 2026-11-06): agreement to the YouTube Terms of Service,
   compliance with the policies above, no scraping or caching of audiovisual
   content, no masking of the client's identity. Met by the points above and
   by the list below.
4. **Quota**, https://developers.google.com/youtube/v3/determine_quota_cost
   (last updated 2026-12-03): a project has a default of 100 `search.list`
   calls per day. The app makes one search per spoken request, no polling and
   no repeated search for the same queue. The README and the settings say
   "about 100 searches a day". A refused request is spoken and shown, and the
   hand-off is used.
5. **search.list**, https://developers.google.com/youtube/v3/docs/search/list :
   `type=video`, `videoEmbeddable=true` and `videoSyndicated=true` ask only for
   items that may be played outside youtube.com, and `videoCategoryId=10`
   limits to music. These are the only filters; the answer is not scraped.
6. **IFrame Player API** (above): `onAutoplayBlocked` is the official signal
   that the browser refused to start playback. Error codes 100, 101, 150
   (removed, private, or embedding disabled by the owner), 2 (invalid
   parameter) and 153 (missing client identification) make the app skip to the
   next queued item at once; code 5 (an HTML5 player error, often transient) is
   retried once for the same item and then skipped. The `autoplay` and
   `playsinline` parameters and the `allow="autoplay"` permission delegation on
   the frame are used. Only methods named in the reference are called on the
   player object. The page (`providers/youtube.js`) uses `new YT.Player` with
   the events `onReady`, `onStateChange`, `onError` and `onAutoplayBlocked`,
   and the methods `loadVideoById`, `cueVideoById`, `playVideo`, `pauseVideo`,
   `stopVideo`, `setVolume`, `getVolume`, `mute`, `unMute`, `isMuted` and
   `destroy`. The title of the current item is the one the Data API answer
   gave for it, kept in the queue; the player is not asked for it. The browser
   checks (`scripts/e2e_browser.py`, `scripts/demo-linux.sh`) read the player
   with `getPlayerState`, `getVolume`, `isMuted` and `getVideoUrl`, all named
   in the reference.
7. **Branding guidelines**,
   https://developers.google.com/youtube/terms/branding-guidelines (updated
   2026-12-15): no logos or artwork are used; the player's own branding is not
   touched. Names appear as plain text with the non-affiliation notice.
8. **Browser autoplay rules**: Chrome,
   https://developer.chrome.com/blog/autoplay (switch
   `--autoplay-policy=no-user-gesture-required`; per-site sound setting;
   permission delegation to cross-origin frames); Firefox, the policy
   documentation https://mozilla.github.io/policy-templates/ (autoplay
   permission, preference `media.autoplay.default`) and
   https://developer.mozilla.org/en-US/docs/Web/Media/Guides/Autoplay ;
   Safari, https://webkit.org/blog/7734/auto-play-policy-changes-for-macos/
   (per-website Auto-Play setting). Used as described in the README.

## What the app deliberately does not do

* No downloading, extracting, proxying, caching, re-encoding or decrypting of
  audio or video, and no extractor or alternative front end of any kind.
* No private or reverse-engineered endpoints; no internal YouTube or YouTube
  Music API. Only the documented Data API (search.list, videos.list) and the
  documented IFrame Player API.
* No scraping of pages.
* No ad blocking or skipping. No change to the player.
* No injection of script into, and no click automation inside, any third-party
  page. The page talks to the embedded player through the official postMessage
  based API only.
* No hidden, zero-size, off-screen, covered or audio-only player; the player is
  always visible at no less than the required size.
* No stripping or rewriting of third-party response headers, no proxying of
  third-party pages, no modified web view that loads music.youtube.com.
* No handling of the user's Google password or cookies.
* The program opens a browser window only with documented switches
  (`--autoplay-policy=no-user-gesture-required` for the Chromium family; for
  Firefox a profile whose `user.js` sets the documented `media.autoplay.default`
  preference to 0, and `browser.shell.checkDefaultBrowser` to false, the
  preference behind the documented DontCheckDefaultBrowser policy, so that no
  default-browser question appears; no other preference) and only for its own
  page. The Firefox end-to-end check shows that sound starts with no input
  event under `media.autoplay.default` alone.

## Where a policy changed what was asked for

* "Hands free with nobody looking" is not allowed to the letter: a player in a
  page that is not displayed must not play. The page must be on screen.
* A one-time agreement to the YouTube terms and the privacy notice is required
  before the first start, so it cannot be skipped by voice.
* Made-for-kids videos are not played, because their tracking cannot be turned
  off from outside the player.

## Consequences

* A YouTube Data API key is needed to search; without it the app says so and
  falls back to the hand-off.
* Some rights holders disable embedded playback; those items are skipped.
* A desktop browser needs sound allowed once for the page unless the program
  opened the window itself.
* Behaviour in the apps' web views and the live search call are NOT VERIFIED;
  docs/PROGRESS.md lists what was run and how.
