#!/usr/bin/env bash
# Builds the program in the Linux image and records the demo.
#   LLMMAN_URL=http://127.0.0.1:17434 OUT=/path/to/out scripts/record-demo.sh
# Needs a running llmman with the default models pulled (see the README).
source "$(dirname "$0")/docker-env.sh"
: "${LLMMAN_URL:=http://127.0.0.1:17434}"
: "${OUT:?set OUT to an output directory}"
mkdir -p "$OUT"
MRMANATEE_TARGET=linux
"$ROOT/scripts/docker-linux.sh" cargo build --release -p mrmanatee
docker run --rm --network host --memory "${MRMANATEE_MEM:-6g}" --shm-size 1g \
  --user "$(id -u):$(id -g)" -v /etc/passwd:/etc/passwd:ro \
  -e LLMMAN_URL="$LLMMAN_URL" -e OUT=/out \
  -v "$ROOT":/work -v "$MRMANATEE_CACHE":/cache -v "$OUT":/out \
  mrmanatee-linux bash /work/scripts/demo-linux.sh
