#!/usr/bin/env bash
# Build dependencies for the Linux packages on Ubuntu 22.04 (the release
# runner): WebKitGTK 4.1 and GTK for the preview (wry), the X11, xkbcommon,
# Wayland and font libraries GPUI links, and the tools tauri-bundler's
# AppImage step uses (patchelf, librsvg for the GTK pixbuf loader, file).
set -euo pipefail

sudo apt-get update
sudo apt-get install -y --no-install-recommends \
  build-essential pkg-config file patchelf \
  libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
  libfontconfig1-dev libfreetype-dev \
  libx11-dev libx11-xcb-dev libxcb1-dev libxext-dev libxrandr-dev libxfixes-dev \
  libxcb-randr0-dev libxcb-shm0-dev libxcb-xfixes0-dev
