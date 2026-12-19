# Privacy policy

Mr. Manatee is open source software that runs on your device. This page says
what it does with your information, as far as the code does it.

## What the app does

* **Microphone.** The microphone is read by the program that runs on your
  device (`mrmanatee serve` on a computer, the app on a phone) and only while
  the web page shows "Microphone live": hands-free listening, which starts with
  the program unless you pass `--no-listen` or set `listen_on_start = false`
  and which you can switch off on the page, or one **Talk now** request. The
  audio is cut into short pieces in memory, converted to 16 kHz mono and sent
  to the llmman server whose address you entered in the settings, and to
  nobody else. While the embedded player plays sound, the pieces are
  overlapping windows of up to 6 seconds that the voice detector says contain a
  voice, so a song with singing in it sends audio to llmman more often (the
  setting `listen_while_playing` turns this off; the cost is in ADR 0002). The
  app writes no audio to disk. No audio is kept after a request. The browser that shows the page never touches the microphone.
* **Typed commands** go to the same llmman server.
* **llmman.** You choose the server. If it is on another machine, that
  machine's owner can see what you send it. If you use `http` and not `https`
  on a network you do not control, others on that network can see it too. What
  llmman does with the audio and text is up to the server you run.
* **The web page.** The program serves it on the address and port you chose
  (by default only to the same computer). If you let it listen on a network
  address it requires an access key, and anyone who has the key can use the
  microphone, read the settings other than stored keys, and change where audio
  is sent. Plain `http` is not encrypted.
* **Settings.** The wake phrase, the llmman address, model names, the access
  key and any other keys you enter are stored in a configuration file on the
  machine that runs the program (`config.toml` in the application
  configuration directory; owner-only permissions on Linux and macOS). Keys are
  never sent back to the web page. They are not sent anywhere except as
  described here: the llmman key to your llmman server and the YouTube Data
  API key to the YouTube Data API.
* **Playing music.** Music plays inside the Mr. Manatee web page, in YouTube's
  own embedded player (a frame loaded from `https://www.youtube.com/embed/`,
  with its script from `https://www.youtube.com/iframe_api`). The player is
  loaded only when a play request arrives. When it loads, **your browser or
  web view talks to YouTube directly** and YouTube receives the usual request
  data (address, browser, the address of the Mr. Manatee page as Referer) and
  may set cookies in that browser; playback data is shared with YouTube when
  the player starts, which with automatic start happens as soon as it loads.
  Mr. Manatee does not read, store or relay any of it. The app does not see,
  store or handle your Google account, password or cookies; there is no
  sign-in. Videos designated "made for kids" are never put in the queue. The
  YouTube Terms of Service apply to the use of the player, and by accepting
  them once in the page you agree to be bound by them:
  https://www.youtube.com/t/terms . Mr. Manatee uses YouTube API Services; the
  Google Privacy Policy applies: https://policies.google.com/privacy .
  In the playback mode "hand off", the app opens a YouTube Music link instead,
  and that client plays under your own account.
* **YouTube Data API key.** Needed for music search. When you speak a play
  request, the app sends the words of the request (for example "Nirvana"), the
  fixed filters (videos, embeddable, music category) and your key to the
  YouTube Data API (`search.list`), and the ids of the results to
  `videos.list` (status only) to leave out videos that cannot be embedded or
  are made for kids. The answer is kept in memory as the play queue and is
  gone when the program stops; nothing from the API is written to disk. Use of
  the API is governed by the
  [YouTube API Services Terms of Service](https://developers.google.com/youtube/terms/api-services-terms-of-service)
  and the [Google Privacy Policy](https://policies.google.com/privacy).
  Because the key is yours, the quota (about 100 searches a day for a new
  project) and any limits are yours too. Without a key no search is made at
  all.
* **Spoken replies.** When you set a speech model, the text of a short reply
  is sent to the same llmman server to be turned into speech. The reply is
  kept in memory for a few replies so that the page can play it.
* **The page that plays.** Exactly one open page is the active player; other
  pages show the state. The program remembers a random page id for as long as
  the page is open and forgets it when the page closes or goes quiet.
* **Starting with your login.** If you run `mrmanatee autostart enable`, the
  program is registered with your system's login items; `mrmanatee autostart
  disable` removes it.
* **Telemetry.** None. The app makes no analytics, crash report or update
  requests.

## Deleting your data

Delete the configuration file, or uninstall the app. There is nothing else to
delete. If you used `mrmanatee open`, its browser profile folders next to the
configuration file (`browser-profile-chromium`, `browser-profile-firefox`) hold
whatever that browser stored, including YouTube cookies; delete them too. If
you used a YouTube Data API key, you can delete it in the Google Cloud console.

## Contact

Open an issue in the project repository: https://github.com/llmmanorg/mrmanatee
