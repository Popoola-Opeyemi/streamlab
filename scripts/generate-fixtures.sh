#!/usr/bin/env bash
set -euo pipefail

output=${1:?Usage: generate-fixtures.sh OUTPUT_DIRECTORY}
ffmpeg=${STREAMLAB_FFMPEG:-ffmpeg}
mkdir -p "$output"

# Fixed inputs, GOP size, timestamps and single-threaded encoding make each
# source repeatable with the same FFmpeg build. The 24 frames loop every 2 s.
encode() {
    local destination=$1
    shift
    "$ffmpeg" -nostdin -hide_banner -loglevel error -y -filter_threads 1 \
        "$@" -fflags +bitexact -map_metadata -1 "$destination"
}

for index in {0..9}; do
    printf -v name 'camera-%02d' "$((index + 1))"
    frequency=$((440 + index * 55))
    encode "$output/$name.mp4" -f lavfi -i 'testsrc2=size=320x180:rate=12:duration=2' \
        -f lavfi -i "sine=frequency=$frequency:sample_rate=48000:duration=2" \
        -vf "hue=h=$((index * 31))" -c:v libx264 -threads:v 1 -pix_fmt yuv420p \
        -preset ultrafast -tune zerolatency -g 12 -sc_threshold 0 \
        -c:a aac -flags:a +bitexact -movflags +faststart
done

encode "$output/video-only.mp4" -i "$output/camera-01.mp4" -c:v copy -an -movflags +faststart
encode "$output/audio-only.m4a" -i "$output/camera-01.mp4" -c:a copy -vn
encode "$output/conversion.mkv" -i "$output/video-only.mp4" -c:v ffv1 -threads:v 1
printf 'StreamLab corrupt MP4 fixture\n' > "$output/corrupt.mp4"
: > "$output/empty.mp4"
printf 'StreamLab unsupported file fixture\n' > "$output/unsupported.txt"
