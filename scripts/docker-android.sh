#!/usr/bin/env bash
# Runs a command in the Android build image, e.g.
#   scripts/docker-android.sh build                     # build the image
#   scripts/docker-android.sh ./gradlew assembleDebug   # the debug APK
# The APK is written to android/app/build/outputs/apk/debug/.
source "$(dirname "$0")/docker-env.sh"
IMAGE=mrmanatee-android
MRMANATEE_TARGET=android
if [ "${1:-}" = build ]; then
  exec docker build -t "$IMAGE" -f "$ROOT/docker/android/Dockerfile" "$ROOT/docker/android"
fi
mkdir -p "$MRMANATEE_CACHE/gradle"
docker_run "$IMAGE" -e GRADLE_USER_HOME=/cache/gradle -e ANDROID_USER_HOME=/cache/android -w /work/android -- "$@"
