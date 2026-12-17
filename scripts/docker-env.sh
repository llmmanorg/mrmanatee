#!/usr/bin/env bash
# Shared helpers for the docker wrapper scripts. Source it, do not run it.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# Build output and caches live outside the repository.
: "${MRMANATEE_CACHE:=$HOME/.cache/mrmanatee}"
mkdir -p "$MRMANATEE_CACHE/cargo"

# usage: docker_run IMAGE [extra docker args...] -- command...
docker_run() {
  local image="$1"; shift
  local extra=()
  while [ "$1" != "--" ]; do extra+=("$1"); shift; done
  shift
  docker run --rm --memory "${MRMANATEE_MEM:-8g}" \
    --user "$(id -u):$(id -g)" \
    -e HOME=/tmp/home -e CARGO_HOME=/cache/cargo \
    -e CARGO_TARGET_DIR="/cache/target/$MRMANATEE_TARGET" \
    -e CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}" \
    -v "$ROOT":/work \
    -v "$MRMANATEE_CACHE":/cache \
    "${extra[@]}" "$image" "$@"
}
