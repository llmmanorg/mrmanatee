#!/usr/bin/env bash
# Records the demo inside the Linux image: the real program serving its web UI,
# a real browser opened by the program itself, spoken test clips standing in for
# the microphone, and a labelled fixture standing in for the YouTube Data API
# search answer (open movies by the Blender Foundation, CC BY). The embedded
# player is YouTube's real one. Run it through scripts/record-demo.sh.
#   LLMMAN_URL  llmman to use          OUT  output directory
set -euo pipefail
: "${LLMMAN_URL:=http://127.0.0.1:17434}"
: "${OUT:=/out}"
APP=/cache/target/linux/release/mrmanatee
CLIPS=/work/tests/fixtures/clips
DRIVE=/work/scripts/drive.py
SPEECH_MODEL=${SPEECH_MODEL:-hf.co/handy-computer/canary-1b-v2-gguf:Q4_K_M}
CHAT_MODEL=${CHAT_MODEL:-hf.co/unsloth/Qwen3-1.7B-GGUF:Q4_K_M}
# Set TTS_MODEL to a llmman speech model to have replies spoken (and shown).
TTS_MODEL=${TTS_MODEL:-}
TTS_LINE=""
[ -n "$TTS_MODEL" ] && TTS_LINE="tts_model = \"$TTS_MODEL\""
export DISPLAY=:99 HOME=/tmp/home XDG_RUNTIME_DIR=/tmp/xdg
mkdir -p /tmp/feed /tmp/home /tmp/xdg /tmp/caps "$OUT"
trap 'cp /tmp/app.log "$OUT/app.log" 2>/dev/null || true; curl -s "http://127.0.0.1:17480/api/events?after=0&wait=0" > "$OUT/events.json" 2>/dev/null || true' EXIT
rm -rf /tmp/feed/* /tmp/caps/* /tmp/chrome /tmp/bg.png /tmp/browser-profile-chromium /tmp/cfg.toml

# Warm the models so that no state in the recording waits for a model load.
curl -s "$LLMMAN_URL/v1/audio/transcriptions" -F file=@$CLIPS/cmd-pause.wav -F model="$SPEECH_MODEL" >/dev/null
curl -s "$LLMMAN_URL/v1/chat/completions" -H 'content-type: application/json' \
  -d "{\"model\":\"$CHAT_MODEL\",\"max_tokens\":8,\"messages\":[{\"role\":\"user\",\"content\":\"hi\"}]}" >/dev/null
[ -z "$TTS_MODEL" ] || curl -s "$LLMMAN_URL/v1/audio/speech" -H 'content-type: application/json' \
  -d "{\"model\":\"$TTS_MODEL\",\"input\":\"Ready.\",\"response_format\":\"wav\"}" >/dev/null

Xvfb :99 -screen 0 1280x800x24 >/tmp/xvfb.log 2>&1 &
sleep 2
convert -size 1280x800 xc:'#071c2a' /tmp/bg.png
(display -window root /tmp/bg.png >/dev/null 2>&1 &)
python3 /work/scripts/fixture_youtube.py 18080 &
FIXPID=$!
cat > /tmp/cfg.toml <<EOT
[llmman]
base_url = "$LLMMAN_URL"
speech_model = "$SPEECH_MODEL"
chat_model = "$CHAT_MODEL"
$TTS_LINE
[music]
youtube_api_key = "demo-fixture-key-not-a-real-key"
youtube_api_base = "http://127.0.0.1:18080"
duck_percent = 20
terms_accepted = true
[ui]
launch = "app"
EOT
# The program opens its own window when it has to: a Chromium window with the
# documented autoplay switch. These extra switches only fit it to a container.
export MRMANATEE_BROWSER_ARGS="--no-sandbox --disable-gpu --disable-dev-shm-usage --test-type --disable-crash-reporter --disable-breakpad --remote-debugging-port=9222 --remote-allow-origins=* --window-position=0,0 --window-size=1280,716"
MRMANATEE_UI_DWELL_MS=3000 MRMANATEE_CONFIG=/tmp/cfg.toml \
  "$APP" serve --audio-feed-dir /tmp/feed >/tmp/app.log 2>&1 &
APPPID=$!
for _ in $(seq 1 50); do curl -s -o /dev/null http://127.0.0.1:17480/ && break; sleep 0.2; done

ffmpeg -y -loglevel error -f x11grab -framerate 15 -draw_mouse 0 -video_size 1280x800 -i :99 \
  -c:v libx264 -preset ultrafast -crf 20 -pix_fmt yuv420p /tmp/raw.mp4 &
FFPID=$!
sleep 1
T0=$(date +%s.%N)
N=0
cap() {  # cap "text": the caption shown from now until the next cap
  local now; now=$(date +%s.%N)
  N=$((N + 1))
  printf '%s' "$1" | fold -s -w 70 > /tmp/caps/$N.txt
  echo "$N $(awk -v a="$now" -v b="$T0" 'BEGIN{printf "%.2f", a-b}')" >> /tmp/caps/times.txt
}
shot() { import -window root -crop 1280x716+0+0 +repage "$OUT/$1.png"; }
drop() { cp "$CLIPS/$1" /tmp/feed/$(date +%s%N).wav; }
pwait() {  # pwait <js expression that must become true> <seconds>
  local end=$(( $(date +%s) + ${2:-60} ))
  while [ "$(date +%s)" -lt "$end" ]; do
    [ "$($DRIVE eval "$1" 2>/dev/null)" = "True" ] && return 0
    sleep 0.5
  done
  echo "timeout waiting for: $1" >&2; return 1
}
YT='MM.controller.provider.player'

cap "Mr. Manatee runs with no window open. It listens by itself."
sleep 8
cap "Say: Mr. Manatee, play some open movie music. A test voice stands in for you."
drop cmd-play-fixture.wav
sleep 3
cap "No page is open, so the program opens its own browser window by itself and plays in it. Nothing is clicked."
pwait "document.readyState==='complete'" 90 || true
pwait "MM.controller && MM.controller.active===true" 60
cap "The page is open. The music plays in YouTube's own embedded player, started with no click or key press."
pwait "${YT}.getPlayerState()===1" 90
sleep 3; shot 02-playing
sleep 6
cap "Demo data: a labelled fixture stands in for the search. Video: Big Buck Bunny, Blender Foundation, CC BY 3.0."
sleep 9

cmd() {  # cmd <clip> <caption> <expected js> <seconds>
  cap "$2"
  drop "$1"
  pwait "$3" "${4:-90}"
  sleep 6
}
cmd cmd-pause.wav "Say: Mr. Manatee, pause the music. The music is lowered while it listens." "${YT}.getPlayerState()===2"
shot 03-paused
cmd cmd-resume.wav "Say: Mr. Manatee, resume." "${YT}.getPlayerState()===1"
cmd cmd-next.wav "Say: Mr. Manatee, skip to the next song. Now Sintel (Blender Foundation, CC BY 3.0)." "new URL(${YT}.getVideoUrl()).searchParams.get('v')==='eRsGyueVLvQ'"
shot 04-next
cmd cmd-set-volume.wav "Say: Mr. Manatee, set the volume to thirty. The reply is shown on screen." "Math.round(MM.controller.volume)===30"
sleep 3; shot 05-volume
cmd cmd-previous.wav "Say: Mr. Manatee, go back to the previous song. Back to Big Buck Bunny." "new URL(${YT}.getVideoUrl()).searchParams.get('v')==='YE7VzlLtp-4'"
cmd cmd-whats-playing.wav "Say: Mr. Manatee, what is playing? The reply is shown; with a speech model it is also spoken." "document.getElementById('say-line').textContent.indexOf('Now playing')>=0"
shot 06-whats-playing
cmd cmd-volume-up.wav "Say: Mr. Manatee, turn the volume up." "Math.round(MM.controller.volume)===40"
cmd cmd-mute.wav "Say: Mr. Manatee, mute." "${YT}.isMuted()===true"
cmd cmd-unmute.wav "Say: Mr. Manatee, unmute." "${YT}.isMuted()===false"
cmd cmd-stop.wav "Say: Mr. Manatee, stop the music." "[2,5,-1,0].includes(${YT}.getPlayerState())"
cap "That is the whole flow: speech to llmman, one search, YouTube's player, controlled by voice."
sleep 8
END=$(awk -v a="$(date +%s.%N)" -v b="$T0" 'BEGIN{printf "%.2f", a-b}')
kill -INT $FFPID; wait $FFPID || true
curl -s http://127.0.0.1:17480/api/snapshot > "$OUT/final-snapshot.json" || true
cp /tmp/app.log "$OUT/app.log" || true
kill $APPPID $FIXPID 2>/dev/null || true

printf '%s' "Demo data: the search answer is a labelled fixture. Videos: Blender Foundation open movies, CC BY 3.0" > /tmp/demo-note.txt
cp /tmp/raw.mp4 "$OUT/raw.mp4"
FILTER="[0:v]drawtext=fontfile=/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf:textfile=/tmp/demo-note.txt:fontcolor=0xffd479:fontsize=17:x=(w-text_w)/2:y=781,"
FONT=/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf
LAST=$N
for i in $(seq 1 $LAST); do
  START=$(awk -v i=$i '$1==i {print $2}' /tmp/caps/times.txt)
  if [ "$i" -lt "$LAST" ]; then STOP=$(awk -v i=$((i+1)) '$1==i {print $2}' /tmp/caps/times.txt); else STOP=$END; fi
  FILTER+="drawtext=fontfile=$FONT:textfile=/tmp/caps/$i.txt:fontcolor=white:fontsize=22:line_spacing=4:x=(w-text_w)/2:y=722:enable='between(t,$START,$STOP)',"
done
FILTER="${FILTER%,}[v]"
ffmpeg -y -loglevel error -ss 1 -i /tmp/raw.mp4 -filter_complex "$FILTER" -map "[v]" -c:v libx264 -preset medium -crf 23 -pix_fmt yuv420p -movflags +faststart "$OUT/mrmanatee-demo-2.mp4"
ffmpeg -y -loglevel error -i "$OUT/mrmanatee-demo-2.mp4" \
  -vf "fps=6,scale=720:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=96[p];[b][p]paletteuse=dither=bayer:bayer_scale=4" \
  "$OUT/mrmanatee-demo-2-preview.gif"
echo "recording length: $END s"
