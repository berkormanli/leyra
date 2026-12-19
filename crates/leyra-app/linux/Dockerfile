# Builds and self-tests the desktop app on Linux, headless: Xvfb (X11) for the display, Mesa's
# software Vulkan (lavapipe) for GPUI's wgpu renderer, WebKitGTK for the inline video player.
#
#   docker build -t leyra-linux crates/leyra-app/linux
#   pwsh crates/leyra-app/linux/run.ps1 -OutDir <dir> [-Release]
FROM rust:1.100.1-bookworm

RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      pkg-config cmake clang \
      libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libx11-xcb-dev libx11-dev libxrandr-dev libxi-dev \
      libwayland-dev libfontconfig1-dev libfreetype-dev libvulkan1 mesa-vulkan-drivers vulkan-tools \
      libgtk-3-dev libwebkit2gtk-4.1-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev \
      libdbus-1-dev libssl-dev libasound2-dev libzstd-dev \
      xvfb xauth x11-utils xclip xdotool dbus-x11 imagemagick procps fonts-dejavu-core fonts-liberation2 fonts-noto-color-emoji \
      gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-libav \
    && rm -rf /var/lib/apt/lists/*

ENV CARGO_TARGET_DIR=/target \
    LIBGL_ALWAYS_SOFTWARE=1 \
    WGPU_BACKEND=vulkan
WORKDIR /src
