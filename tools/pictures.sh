#!/usr/bin/env bash
# Draws the wallpapers in the README, straight from the recordings that the player uses.
# Needs ffmpeg and a release build of xtask. Run it from the repository in Git Bash.
set -euo pipefail

film() { ./target/release/xtask.exe film 1920x1080 "$1.0.51.200.0.0.100." "$2"; }
raw=(-v error -y -f rawvideo -pix_fmt bgr0 -s 1920x1080 -r 10)

loop() { # name, width, quality, piece
    film original "$4" | ffmpeg "${raw[@]}" -i - -vf "scale=$2:-1:flags=area" \
        -c:v libwebp_anim -loop 0 -compression_level 6 -q:v "$3" "docs/$1.webp"
}

loop hero 960 25 sea-torii-sunset
loop black-hole 640 55 black-hole
loop matrix 640 20 matrix-rain
loop alley 640 50 cyberpunk-alley
loop aurora 640 50 northern-lights
loop fuji 640 50 fuji-dawn-lake
loop harbour 640 50 harbour-neon-skyline

# One scene in four looks, side by side, at the size it has on the monitor.
tmp=$(mktemp -d)
trap 'rm -r "$tmp"' EXIT
for look in original dense binary dither; do
    film "$look" kyoto-pagoda-dusk >"$tmp/$look"
done
ffmpeg "${raw[@]}" -i "$tmp/original" "${raw[@]:3}" -i "$tmp/dense" \
    "${raw[@]:3}" -i "$tmp/binary" "${raw[@]:3}" -i "$tmp/dither" \
    -filter_complex "[0]crop=480:540:660:60[a];[1]crop=480:540:660:60[b];[2]crop=480:540:660:60[c];[3]crop=480:540:660:60[d];[a][b][c][d]hstack=4" -frames:v 1 -c:v libwebp -q:v 80 docs/looks.webp
