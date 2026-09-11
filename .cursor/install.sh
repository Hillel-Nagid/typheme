#!/usr/bin/env bash
# Idempotent Cloud Agent bootstrap for the typheme workspace.
# Installs the system libraries that the iced 0.14 GUI stack needs to build and
# render (software rendering via Mesa lavapipe), then compiles the workspace.
set -euo pipefail

export DEBIAN_FRONTEND=noninteractive

APT_PACKAGES=(
  # Build-time toolchain for native crates (wayland-sys, xkbcommon, etc.).
  build-essential
  pkg-config
  # X11 / Wayland / input development + runtime libraries for winit + wgpu.
  libx11-dev
  libxkbcommon-dev
  libxkbcommon-x11-0
  libxkbcommon-x11-dev
  libwayland-dev
  libxcursor1
  libxrandr2
  libxi6
  # Headless display + screenshotting utilities.
  xvfb
  x11-xserver-utils
  xauth
  # Software rendering: Mesa lavapipe gives wgpu a CPU Vulkan adapter, and the
  # DRI drivers provide an OpenGL (llvmpipe) fallback. No GPU required.
  mesa-vulkan-drivers
  vulkan-tools
  libgl1-mesa-dri
  libglu1-mesa
  # Fonts, including CJK + broad Unicode coverage for the bilingual sample.
  fonts-dejavu-core
  fonts-noto-core
  fonts-noto-cjk
)

sudo apt-get update -qq
sudo apt-get install -y -qq --no-install-recommends "${APT_PACKAGES[@]}"

# Build the whole workspace so a fresh agent has warm target artifacts.
cargo build --workspace
