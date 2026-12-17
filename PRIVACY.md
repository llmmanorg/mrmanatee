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
  nobody else. The app writes no audio to disk. No audio is kept after a
  request. The browser that shows the page never touches the microphone.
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
* **Playing music.** The app asks YouTube Music, in its app or in your browser,
  to play by opening a link. Playback happens in that client under your own
  account. The app does not see, store or handle your Google account, password
  or cookies.
* **Optional YouTube Data API key.** If you enter a key, the app sends the
  words of your request (for example "Nirvana") and your key to the YouTube
  Data API to find one matching video or playlist. Nothing returned is kept.
  Use of the API is governed by the
  [YouTube API Services Terms of Service](https://developers.google.com/youtube/terms/api-services-terms-of-service)
  and the [Google Privacy Policy](https://policies.google.com/privacy).
  Because the key is yours, the quota and any limits are yours too.
* **Telemetry.** None. The app makes no analytics, crash report or update
  requests.

## Deleting your data

Delete the configuration file, or uninstall the app. There is nothing else to
delete. If you used a YouTube Data API key, you can delete it in the Google
Cloud console.

## Contact

Open an issue in the project repository: https://github.com/llmmanorg/mrmanatee
