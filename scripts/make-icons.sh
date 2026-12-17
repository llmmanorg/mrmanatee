#!/usr/bin/env bash
# Renders the app icons from the manatee mark (crates/mrmanatee-server/ui/manatee.svg).
# Run it in the Linux image: scripts/docker-linux.sh scripts/make-icons.sh
set -euo pipefail
cd "$(dirname "$0")/.."
SVG=crates/mrmanatee-server/ui/manatee.svg
RES=android/app/src/main/res
render() {  # render <size> <output>
  convert -background none -density 1200 "$SVG" -resize "${1}x${1}" "$2"
}
for spec in mdpi:48 hdpi:72 xhdpi:96 xxhdpi:144 xxxhdpi:192; do
  d=$RES/mipmap-${spec%%:*}; n=${spec##*:}
  mkdir -p "$d"; rm -f "$d"/ic_launcher_foreground.png
  render "$n" "$d/ic_launcher.png"
  convert "$d/ic_launcher.png" \( -size "${n}x${n}" xc:none -fill white -draw "circle $((n/2)),$((n/2)) $((n/2)),0" \) \
    -compose DstIn -composite "$d/ic_launcher_round.png"
done
render 1024 ios/Resources/Assets.xcassets/AppIcon.appiconset/icon-1024.png
# iOS wants an opaque icon.
convert ios/Resources/Assets.xcassets/AppIcon.appiconset/icon-1024.png -background '#12425f' -alpha remove -alpha off \
  ios/Resources/Assets.xcassets/AppIcon.appiconset/icon-1024.png
