# ADR 0004: Legal playback

Status: accepted

This is an engineering reading of published terms and documentation, not legal
advice. Read the sources yourself before relying on any of it.

## Context

"Mr. Manatee, play Nirvana" must end with music starting in YouTube Music, as
far as each platform legally allows. Playback is always done by YouTube Music's
own client under the user's own account: the official app or the official web
player in the user's browser. Mr. Manatee only asks that client to play.

## What each platform does

| Platform | Without a YouTube Data API key | With a user supplied key |
|---|---|---|
| Linux, macOS, Windows | opens `https://music.youtube.com/search?q=<words>` in the default browser | asks the YouTube Data API v3 `search.list` for one match and opens `https://music.youtube.com/watch?v=<id>` (song, artist, free text) or `https://music.youtube.com/playlist?list=<id>` (album, playlist) |
| Android | sends the documented `MEDIA_PLAY_FROM_SEARCH` intent with the artist, album, title and query extras, addressed to the YouTube Music package; if no activity handles it, opens the same search page as an `https` link | opens the `watch` or `playlist` link as an `https` link, which the system hands to the YouTube Music app when it is installed |
| iOS | opens the search page `https` link; the system opens the YouTube Music app for it when it is installed and the web page otherwise | opens the `watch` or `playlist` link the same way |

On desktop the default browser is the one on the machine that runs
`mrmanatee`, even when the web UI is open in a browser on another computer
(playback hand-off happens on the machine that runs the program).

In every row the user may have to press play once: a search page shows results
and does not play by itself, and a browser or the app may refuse to start
audio without a user gesture. Nothing here tries to get around that.

## Sources read (all fetched 2026-12-17)

* Android, common intents, "Play music based on a search query":
  https://developer.android.com/guide/components/intents-common . The
  documented intent is `INTENT_ACTION_MEDIA_PLAY_FROM_SEARCH` with
  `EXTRA_MEDIA_FOCUS` and the focus specific extras; the receiving app
  "performs a search within its inventory ... and starts playing". The page is
  generic. It does not say that the YouTube Music app implements it, so whether
  it does is not verified, which is why the Android hand-off falls back to a
  link.
* Digital Asset Links of the web player, https://music.youtube.com/.well-known/assetlinks.json :
  declares `delegate_permission/common.handle_all_urls` for the package
  `com.google.android.apps.youtube.music`. So an `https` link on
  music.youtube.com is handled by that app on Android when it is installed.
* Apple app site association of the web player,
  https://music.youtube.com/.well-known/apple-app-site-association : the iOS
  app with the identifier `com.google.ios.youtubemusic` (and some internal
  variants) claims all paths except a few account and redirect pages. So the
  same links are universal links on iOS.
* Apple, `UIApplication.open(_:options:completionHandler:)`
  (https://developer.apple.com/documentation/uikit/uiapplication/open(_:options:completionhandler:), read through Apple's documentation data feed):
  "If the specified URL scheme is handled by another app, iOS launches that
  app and passes the URL to it."
* YouTube API Services Terms of Service,
  https://developers.google.com/youtube/terms/api-services-terms-of-service .
* YouTube API Services Developer Policies,
  https://developers.google.com/youtube/terms/developer-policies and the
  compliance guide
  https://developers.google.com/youtube/terms/developer-policies-guide .
* YouTube API Services Branding Guidelines,
  https://developers.google.com/youtube/terms/branding-guidelines .
* YouTube Data API `search.list`,
  https://developers.google.com/youtube/v3/docs/search/list ,
  and the quota page https://developers.google.com/youtube/v3/determine_quota_cost .
* Not found: any official page that specifies the URL shapes of
  music.youtube.com (`/search?q=`, `/watch?v=`, `/playlist?list=`). The help
  page that was tried is rendered by script and had no usable text. The shapes are
  the public web player's own addresses. Their behaviour (what the page does
  when it opens) is NOT VERIFIED here and could change without notice.

Where the documentation does not support a claim, the README says so.

## Obligations these sources put on this app

* **Privacy policy.** The API Terms (section on user privacy and API clients)
  require each API client to provide and adhere to a published privacy
  policy that says what user information it accesses, collects and stores.
  The Developer Policies add that it must link to the Google Privacy Policy.
  `PRIVACY.md` is that policy and the settings screen links the API terms and
  the Google Privacy Policy next to the key field. This applies only when a
  user supplies a key; without one the app makes no YouTube API request.
* **Quota.** The quota page says a project has a default of 100 `search.list`
  calls per day (each costing 1) and 10,000 units for everything else. The key
  is the user's own, so the quota is the user's. A refused request (quota
  exceeded, bad key) is shown in a note and the app falls back to the search
  page.
* **Data storage.** The Developer Policies limit how long API data may be
  kept (30 calendar days for most non-authorised data). Mr. Manatee keeps none:
  the one video or playlist id is used to build a link and dropped.
* **Branding.** The branding guidelines allow the YouTube logos only to
  identify a feature that uses the API and never together with the overall
  name of the application. Mr. Manatee uses no logo or artwork of YouTube or
  Google. Both names appear only as plain text, factually, with the notice
  that the project is not affiliated with or endorsed by Google or YouTube.
* **Playback rules.** The Developer Policies forbid separating the audio or
  video of content obtained through the API, blocking or modifying ads or the
  player, and playing from a background player that the user does not see.
  Mr. Manatee does none of these: it opens a link and the official client
  plays.
* **Google account.** The app never asks for, stores or handles a Google
  password or cookies. There is no sign-in in the app. The API key is the only
  Google related secret; it is stored in the app's configuration file on the
  user's device, sent only to the YouTube Data API, and left out of every
  error message.

## What the app deliberately does not do

* No downloading, extracting, proxying, caching, re-encoding or decrypting of
  audio or video, and no use of yt-dlp, youtube-dl, the NewPipe extractor,
  Invidious, Piped or any similar extractor or front end.
* No private or reverse-engineered endpoints of YouTube or YouTube Music, no
  "innertube" API and no library built on it.
* No scraping of pages. Search results are never parsed; the only structured
  source is the documented Data API, with the user's key.
* No ad blocking or skipping, no background or audio-only playback beyond what
  the official client offers.
* No script injection into, or click automation inside, the official web
  player. The app opens a link; it never controls the page afterwards.
* No transport commands (pause, next, volume). Neither the desktop browser nor
  the platforms' hand-off links offer a sanctioned control interface that was
  implemented and tested, so the app says it only plays music.

## Consequences

* "play Nirvana" on desktop without a key lands on a search page and needs one
  press on play. With a key it opens a specific track; whether the page starts
  audio by itself depends on the browser's autoplay policy (NOT VERIFIED).
* Android behaviour of the play-from-search intent in the YouTube Music app is
  NOT VERIFIED; the fallback link is the dependable path.
* The Data API results are matched by search relevance. They can pick a
  different track than the one meant. The key is optional for that reason.
