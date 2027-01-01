#!/usr/bin/env bash
# Generates the small media fixtures in testdata/media that the engine and
# app tests play (headless libmpv). They are synthetic (testsrc2 and a sine
# tone) and kept tiny; regenerate with this script if they are lost.
#
# usage: tools/test-clips/make-fixtures.sh [FFMPEG]
set -euo pipefail
FFMPEG=${1:-ffmpeg}
OUT=$(cd "$(dirname "$0")/../.." && pwd)/testdata/media
mkdir -p "$OUT"
make() {
    local name=$1 seconds=$2
    "$FFMPEG" -hide_banner -nostdin -loglevel error -y \
        -f lavfi -i "testsrc2=size=96x72:rate=10:duration=$seconds" \
        -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=$seconds" \
        -c:v libx264 -preset veryslow -crf 51 -g 10 -pix_fmt yuv420p \
        -c:a libopus -b:a 6k -ac 1 -metadata title="RVP fixture $seconds s" "$OUT/$name"
}
make fixture-60s.mkv 60
make fixture-3s.mkv 3
# The self-test's orientation check (`rvp --selftest=upright`): four
# coloured quadrants and a white mark at the top left, 160x90 at 24 fps,
# and ffmpeg's decoding of its first frame as the reference.
"$FFMPEG" -hide_banner -nostdin -loglevel error -y \
    -filter_complex "color=c=0xDC2828:s=80x46:r=24:d=10[a];color=c=0x28C83C:s=80x46:r=24:d=10[b];\
color=c=0x2846DC:s=80x46:r=24:d=10[c];color=c=0xE6D228:s=80x46:r=24:d=10[d];\
[a][b][c][d]xstack=inputs=4:layout=0_0|w0_0|0_h0|w0_h0,crop=160:90:0:1,\
drawbox=x=8:y=6:w=20:h=12:color=white:t=fill,format=yuv420p[v];\
sine=frequency=440:sample_rate=48000:duration=10[s]" \
    -map "[v]" -map "[s]" -c:v libx264 -preset veryslow -crf 28 -g 24 \
    -c:a libopus -b:a 6k -ac 1 -metadata title="RVP orientation fixture" "$OUT/fixture-marker.mkv"
"$FFMPEG" -hide_banner -nostdin -loglevel error -y -i "$OUT/fixture-marker.mkv" \
    -frames:v 1 "$OUT/fixture-marker.png"
# A seek that takes long: 30 s of one colour at 3840x2160 after a single
# keyframe, so that an exact seek decodes hundreds of large frames.
"$FFMPEG" -hide_banner -nostdin -loglevel error -y \
    -f lavfi -i "color=0x406080:s=3840x2160:r=24:d=30" \
    -c:v libx264 -preset medium -crf 30 -bf 0 -refs 1 \
    -x264-params "keyint=720:min-keyint=720:scenecut=0:threads=8:mbtree=0" -pix_fmt yuv420p \
    -fflags +bitexact -metadata title="RVP large fixture" "$OUT/fixture-large.mkv"
# A song: 60 s of sound and a cover picture, which mpv takes for a video
# track of one frame. fixture-unknown.mka is a short one whose sound names a
# codec nothing decodes, fixture-damaged.mka one whose decoder does not open
# (Vorbis without its headers).
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
"$FFMPEG" -hide_banner -nostdin -loglevel error -y -f lavfi -i "color=c=0x2846DC:s=64x64:d=1" \
    -frames:v 1 "$WORK/cover.png"
song() {
    "$FFMPEG" -hide_banner -nostdin -loglevel error -y \
        -f lavfi -i "sine=frequency=330:sample_rate=8000:duration=$1" -ac 1 -c:a libmp3lame -b:a 8k \
        -fflags +bitexact -flags:a +bitexact "$2"
}
song 60 "$WORK/60.mp3"
"$FFMPEG" -hide_banner -nostdin -loglevel error -y -i "$WORK/60.mp3" -i "$WORK/cover.png" \
    -map 0:a -map 1:v -c copy -disposition:v:0 attached_pic -id3v2_version 3 -fflags +bitexact \
    -metadata title="RVP song fixture" "$OUT/fixture-song.mp3"
song 3 "$WORK/3.mp3"
"$FFMPEG" -hide_banner -nostdin -loglevel error -y -i "$WORK/3.mp3" -attach "$WORK/cover.png" \
    -metadata:s:t mimetype=image/png -metadata:s:t filename=cover.png -c copy -fflags +bitexact \
    "$WORK/3.mka"
LC_ALL=C sed 's|A_MPEG/L3|A_NOSUCH0|' "$WORK/3.mka" > "$OUT/fixture-unknown.mka"
LC_ALL=C sed 's|A_MPEG/L3|A_VORBIS\x00|' "$WORK/3.mka" > "$OUT/fixture-damaged.mka"
ls -l "$OUT"
