#!/usr/bin/env bash
# Records the demo inside the Linux image: the real program serving its web UI
# on a port, a real browser showing it, test clips standing in for the
# microphone and a recording stand-in for the default browser's opener.
# Run it through scripts/record-demo.sh. Environment:
#   LLMMAN_URL  llmman to use          OUT  output directory
set -euo pipefail
: "${LLMMAN_URL:=http://127.0.0.1:17434}"
: "${OUT:=/out}"
APP=/cache/target/linux/release/mrmanatee
CLIPS=/work/tests/fixtures/clips
DRIVE=/work/scripts/drive.py
SPEECH_MODEL=${SPEECH_MODEL:-hf.co/handy-computer/canary-1b-v2-gguf:Q4_K_M}
CHAT_MODEL=${CHAT_MODEL:-hf.co/unsloth/Qwen3-1.7B-GGUF:Q4_K_M}
export DISPLAY=:99 HOME=/tmp/home XDG_RUNTIME_DIR=/tmp/xdg
mkdir -p /tmp/feed /tmp/home /tmp/bin /tmp/xdg /tmp/caps "$OUT"
rm -rf /tmp/feed/* /tmp/caps/* /tmp/opened-urls.log /tmp/chrome

# Warm the models so that no state in the recording waits for a model load.
curl -s "$LLMMAN_URL/v1/audio/transcriptions" -F file=@$CLIPS/pos-mr-manatee-00.wav -F model="$SPEECH_MODEL" >/dev/null
curl -s "$LLMMAN_URL/v1/chat/completions" -H 'content-type: application/json' \
  -d "{\"model\":\"$CHAT_MODEL\",\"max_tokens\":8,\"messages\":[{\"role\":\"user\",\"content\":\"hi\"}]}" >/dev/null

Xvfb :99 -screen 0 1280x800x24 >/tmp/xvfb.log 2>&1 &
sleep 2
convert -size 1280x800 xc:'#071c2a' /tmp/bg.png && (display -window root /tmp/bg.png &) 
printf '#!/bin/sh\necho "$1" >> /tmp/opened-urls.log\n' > /tmp/bin/xdg-open
chmod +x /tmp/bin/xdg-open
export PATH=/tmp/bin:$PATH
cat > /tmp/cfg.toml <<EOT
[llmman]
base_url = "$LLMMAN_URL"
speech_model = "$SPEECH_MODEL"
chat_model = "$CHAT_MODEL"
EOT
MRMANATEE_UI_DWELL_MS=3500 MRMANATEE_CONFIG=/tmp/cfg.toml \
  "$APP" serve --audio-feed-dir /tmp/feed >/tmp/app.log 2>&1 &
APPPID=$!
for _ in $(seq 1 50); do curl -s -o /dev/null http://127.0.0.1:17480/ && break; sleep 0.2; done

chromium --no-sandbox --disable-gpu --disable-dev-shm-usage --no-first-run --no-default-browser-check --test-type \
  --disable-features=Translate,TranslateUI --user-data-dir=/tmp/chrome \
  --remote-debugging-port=9222 --remote-allow-origins='*' \
  --window-position=0,0 --window-size=1280,716 http://127.0.0.1:17480/ >/tmp/chrome.log 2>&1 &
CHROMEPID=$!
sleep 6
$DRIVE wait mic-pill "Microphone live" 20

ffmpeg -y -loglevel error -f x11grab -framerate 15 -draw_mouse 0 -video_size 1280x800 -i :99 \
  -c:v libx264 -preset ultrafast -crf 20 -pix_fmt yuv420p /tmp/raw.mp4 &
FFPID=$!
sleep 1
T0=$(date +%s.%N)
N=0
cap() {  # cap "text": the caption shown from now until the next cap
  local now; now=$(date +%s.%N)
  N=$((N + 1))
  printf '%s' "$1" | fold -s -w 62 > /tmp/caps/$N.txt
  echo "$N $(awk -v a="$now" -v b="$T0" 'BEGIN{printf "%.2f", a-b}')" >> /tmp/caps/times.txt
}
shot() { import -window root -crop 1280x716+0+0 +repage "$OUT/$1.png"; }
state() { $DRIVE wait state-name "$1" "${2:-30}"; }
drop() { cp "$CLIPS/$1" /tmp/feed/$(date +%s%N).wav; }

cap "Mr. Manatee is a program with no window of its own. This page is its web UI, served on port 17480."
sleep 8; shot 01-idle
cap "It listens by itself. The red label shows the microphone is live. Here the audio comes from a test clip folder, not a microphone."
sleep 8

# One spoken request. The page keeps each state on screen for a few seconds,
# so the captions follow that schedule.
flow() {  # flow <clip> <say caption> <final caption> <shot prefix> <outcome: handoff|ignored>
  cap "$2"
  drop "$1"
  state Listening
  cap "Listening: the program hears speech and keeps it in memory."
  sleep 1.5; shot "$4-listening"; sleep 2
  state Interpreting
  cap "Interpreting: llmman turns the speech into text, then into a request."
  sleep 1.5; shot "$4-interpreting"; sleep 2
  if [ "$5" = handoff ]; then
    state "Handing off to YouTube Music"
    cap "Handing off: the program asks YouTube Music to play. The address it opens is shown."
    sleep 1.5; shot "$4-handing-off"; sleep 2
  fi
  state Idle
  cap "$3"
  sleep 4; shot "$4-done"
  sleep 3
}

flow pos-mr-manatee-00.wav \
  "Say: Mr. Manatee, play Nirvana. A test clip plays here in place of a voice." \
  "Done. Here the address went to a stand-in for the default browser." 02 handoff
cat /tmp/opened-urls.log || true

cap "You can also type a command. No wake phrase is needed for typed text."
sleep 3
$DRIVE type typed-input "play Daft Punk"
sleep 2
$DRIVE submit typed
state "Handing off to YouTube Music"
cap "Typed requests go through llmman the same way."
sleep 5; state Idle; sleep 3

cap "Part two: the wake phrase is a setting. Open Settings."
$DRIVE click open-settings
sleep 7; shot 03-settings
cap "Pick one of the presets, or type any phrase of your own."
sleep 5
cap "Here a phrase of our own is typed: Sunny Lagoon."
$DRIVE type phrase "Sunny Lagoon"
sleep 6
cap "Save. It applies at once and is kept in the configuration file."
$DRIVE click settings-save
sleep 5

flow pos-mr-manatee-00.wav \
  "The old phrase no longer works. Say: Mr. Manatee, play Nirvana." \
  "Ignored: the speech did not start with the new phrase." 04 ignored
flow pos-sunny-lagoon-00.wav \
  "The new phrase works. Say: Sunny Lagoon, play Nirvana." \
  "The new phrase woke the program and the request went through." 05 handoff

cap "Back to the default. Open Settings, choose Mr. Manatee, Save."
$DRIVE click open-settings; sleep 3
$DRIVE chip "Mr. Manatee"; sleep 4
$DRIVE click settings-save; sleep 4
flow pos-mr-manatee-00.wav \
  "Say: Mr. Manatee, play Nirvana. The default phrase wakes the program again." \
  "Done. The default phrase is back." 06 handoff
cap "That is the whole flow: speech to llmman, a typed request, a hand-off to YouTube Music."
sleep 7
END=$(awk -v a="$(date +%s.%N)" -v b="$T0" 'BEGIN{printf "%.2f", a-b}')
kill -INT $FFPID; wait $FFPID || true
cp /tmp/opened-urls.log "$OUT/opened-urls.log" || true
curl -s http://127.0.0.1:17480/api/snapshot > "$OUT/final-snapshot.json" || true
cp /tmp/cfg.toml "$OUT/final-config.toml"
kill $CHROMEPID $APPPID 2>/dev/null || true
wait $APPPID 2>/dev/null || true
cp /tmp/app.log "$OUT/app.log" || true

# Captions go on the strip under the browser.
FILTER="[0:v]"
FONT=/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf
LAST=$N
for i in $(seq 1 $LAST); do
  START=$(awk -v i=$i '$1==i {print $2}' /tmp/caps/times.txt)
  if [ "$i" -lt "$LAST" ]; then STOP=$(awk -v i=$((i+1)) '$1==i {print $2}' /tmp/caps/times.txt); else STOP=$END; fi
  FILTER+="drawtext=fontfile=$FONT:textfile=/tmp/caps/$i.txt:fontcolor=white:fontsize=27:line_spacing=8:x=(w-text_w)/2:y=724:enable='between(t,$START,$STOP)',"
done
FILTER="${FILTER%,}[v]"
ffmpeg -y -loglevel error -ss 1 -i /tmp/raw.mp4 -filter_complex "$FILTER" -map "[v]" -c:v libx264 -preset medium -crf 23 -pix_fmt yuv420p -movflags +faststart "$OUT/mrmanatee-demo.mp4"
# An animated preview that GitHub renders in a README.
ffmpeg -y -loglevel error -i "$OUT/mrmanatee-demo.mp4" \
  -vf "fps=6,scale=720:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=96[p];[b][p]paletteuse=dither=bayer:bayer_scale=4" \
  "$OUT/mrmanatee-demo-preview.gif"
echo "recording length: $END s"
