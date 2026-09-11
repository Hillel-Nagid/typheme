#!/usr/bin/env bash
# Launches the typheme GUI on an X display using software rendering.
# Prefers the platform-provided display (:1, used for computer-use); if no X
# server is reachable there, it starts a headless Xvfb on :99.
set -euo pipefail

cd "$(dirname "$0")/.."

TARGET_DISPLAY="${DISPLAY:-:1}"

if ! xdpyinfo -display "$TARGET_DISPLAY" >/dev/null 2>&1; then
  TARGET_DISPLAY=":99"
  if ! xdpyinfo -display "$TARGET_DISPLAY" >/dev/null 2>&1; then
    echo "Starting headless Xvfb on ${TARGET_DISPLAY}..."
    Xvfb "$TARGET_DISPLAY" -screen 0 1280x800x24 >/tmp/xvfb.log 2>&1 &
    # Give the X server a moment to come up.
    for _ in $(seq 1 20); do
      xdpyinfo -display "$TARGET_DISPLAY" >/dev/null 2>&1 && break
      sleep 0.25
    done
  fi
fi

echo "Running typheme on DISPLAY=${TARGET_DISPLAY}"
# Force CPU rendering so the app works on machines without a GPU.
exec env DISPLAY="$TARGET_DISPLAY" LIBGL_ALWAYS_SOFTWARE=1 \
  RUST_LOG="${RUST_LOG:-typheme=info}" \
  cargo run --bin typheme
