#!/usr/bin/env bash
# Runs a command in the Linux build image, e.g.
#   scripts/docker-linux.sh build          # build the image
#   scripts/docker-linux.sh cargo test --workspace
source "$(dirname "$0")/docker-env.sh"
IMAGE=mrmanatee-linux
MRMANATEE_TARGET=linux
if [ "${1:-}" = build ]; then
  exec docker build -t "$IMAGE" -f "$ROOT/docker/linux/Dockerfile" "$ROOT/docker/linux"
fi
docker_run "$IMAGE" -- "$@"
