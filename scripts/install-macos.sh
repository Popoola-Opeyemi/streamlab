#!/usr/bin/env bash
set -euo pipefail
if [[ $(uname -s) != Darwin ]]; then
  echo 'This installer requires macOS.' >&2
  exit 1
fi
if ! command -v brew >/dev/null; then
  echo 'Install Homebrew from https://brew.sh/ and add brew to PATH first.' >&2
  exit 1
fi
if ! command -v cargo >/dev/null || ! command -v rustc >/dev/null; then
  brew install rust
fi
if ! command -v bun >/dev/null; then
  brew install oven-sh/bun/bun
fi
brew install ffmpeg mediamtx python node gstreamer
exec "$(dirname "$0")/check-deps.sh"
