#!/usr/bin/env bash
set -euo pipefail
out=${1:-${FIXTURES_DIR:-"$(dirname "$0")/../tests/fixtures"}}
mkdir -p "$out"
ffmpeg=${STREAMLAB_FFMPEG:-ffmpeg}

# Seven-segment digits avoid a dependency on local fonts or libfreetype.
digits=(abcdef bc abdeg abcdg bcfg acdfg acdefg abc abcdefg abcdfg)
digit() {
  local x=$1 seg
  for seg in a b c d e f g; do
    [[ ${digits[$2]} == *"$seg"* ]] || continue
    case $seg in
      a) box=$x:16:24:4 ;;
      b) box=$((x+20)):16:4:24 ;;
      c) box=$((x+20)):36:4:24 ;;
      d) box=$x:56:24:4 ;;
      e) box=$x:36:4:24 ;;
      f) box=$x:16:4:24 ;;
      g) box=$x:36:24:4 ;;
    esac
    filter+=",drawbox=$box:white:t=fill"
  done
}

generate() {
  local n=$1 name=$2 codec=$3 audio=$4 filter box
  filter="testsrc2=size=640x360:rate=25:duration=4,hue=h=$((n*31)),drawbox=8:8:72:60:black:t=fill"
  digit 16 "$((n/10))"
  digit 48 "$((n%10))"
  local args=(-f lavfi -i "$filter")
  if [[ $audio != none ]]; then
    args+=(-f lavfi -i "sine=frequency=$((400+20*n)):sample_rate=48000:duration=4" -c:a "$audio")
  fi
  case $codec in
    libx264) args+=(-preset veryfast -bf 0) ;;
    libx265) args+=(-preset ultrafast -x265-params pools=none:frame-threads=1:log-level=error -tag:v hvc1) ;;
    libvpx-vp9) args+=(-deadline realtime -cpu-used 6 -b:v 650k) ;;
  esac
  "$ffmpeg" -nostdin -hide_banner -loglevel error -y "${args[@]}" -c:v "$codec" \
    -pix_fmt yuv420p -threads:v 1 -g 25 -fflags +bitexact "$out/$name"
}
for ((i=1;i<=10;i++)); do
  generate "$i" "$(printf 'cam-%02d.mp4' "$i")" libx264 aac
done
generate 11 video-only.mp4 libx264 none
generate 12 hevc-sample.mp4 libx265 aac
generate 13 vp9-sample.webm libvpx-vp9 libopus
"$ffmpeg" -nostdin -loglevel error -y -f lavfi -i "sine=frequency=440:duration=1" -c:a aac "$out/audio-only.mp4"
printf '\000\000\000\030ftypisom' > "$out/corrupted.mp4"
printf 'This is plain text.\n' > "$out/not-a-video.txt"
