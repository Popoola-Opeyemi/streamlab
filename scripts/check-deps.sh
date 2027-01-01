#!/usr/bin/env bash
set -eu
failed=0
check_tool() {
  local name=$1 option=$2 hint=$3 version
  if command -v "$name" >/dev/null && version=$("$name" "$option" 2>&1); then
    printf '%-18s %s\n' "$name" "${version%%$'\n'*}"
  else
    printf '%-18s unavailable. %s\n' "$name" "$hint" >&2
    if [[ ${4:-required} == required ]]; then failed=1; fi
  fi
}
check_tool rustc --version 'Install Rust from https://rustup.rs/'
check_tool cargo --version 'Install Rust with Cargo from https://rustup.rs/'
check_tool bun --version 'Install Bun from https://bun.sh/'
check_tool "${STREAMLAB_FFMPEG:-ffmpeg}" -version 'Install FFmpeg with x264, x265, libvpx and Opus support.'
check_tool "${STREAMLAB_FFPROBE:-ffprobe}" -version 'Install the FFprobe executable bundled with FFmpeg.'
check_tool "${STREAMLAB_MEDIAMTX:-mediamtx}" --version 'Install MediaMTX from https://github.com/bluenviron/mediamtx/releases'
check_tool gst-launch-1.0 --version 'Optional. Install GStreamer with RTSP and libav plugins.' optional
check_tool python3 --version 'Install Python 3.10+ for tests and benchmarks.' optional
check_tool npm --version 'Install Node.js with npm for Playwright.' optional
exit "$failed"
