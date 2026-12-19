#!/usr/bin/env bash
# Live browser check of the embedded player in the Linux image. Needs the
# network (the official YouTube player is loaded) and a llmman for the voice
# part. Not run by CI.
#   LLMMAN_URL=http://127.0.0.1:17434 OUT=/path/to/out scripts/e2e-linux.sh [chromium|firefox] [--no-voice]
source "$(dirname "$0")/docker-env.sh"
: "${LLMMAN_URL:=http://127.0.0.1:17434}"
: "${OUT:?set OUT to an output directory}"
BROWSER=${1:-chromium}; shift || true
mkdir -p "$OUT"
MRMANATEE_TARGET=linux
"$ROOT/scripts/docker-linux.sh" cargo build --release -p mrmanatee
docker run --rm --network host --memory "${MRMANATEE_MEM:-6g}" --shm-size 1g \
  --user "$(id -u):$(id -g)" -v /etc/passwd:/etc/passwd:ro \
  -e DISPLAY=:98 -e HOME=/tmp/home \
  -v "$ROOT":/work -v "$MRMANATEE_CACHE":/cache -v "$OUT":/out \
  mrmanatee-linux bash -c '
    mkdir -p /tmp/home
    Xvfb :98 -screen 0 1280x960x24 >/tmp/xvfb.log 2>&1 &
    sleep 2
    python3 /work/scripts/e2e_browser.py --browser '"$BROWSER"' --app /cache/target/linux/release/mrmanatee \
      --out /out --llmman '"$LLMMAN_URL"' '"$*"'
  '
