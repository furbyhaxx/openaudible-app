FROM debian:trixie-slim@sha256:a72b4433de1cf7d6bae0c4cee74d0547f58601a643b3375f070c51600d63b6b2
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    dbus-x11 xvfb xauth xdotool x11-utils openbox scrot fonts-dejavu-core \
    libvulkan1 mesa-vulkan-drivers libxkbcommon-x11-0 libx11-xcb1 libxi6 libxcursor1 libxrandr2 \
    pulseaudio pulseaudio-utils libasound2-plugins sox socat \
    gnome-keyring libsecret-tools xdg-desktop-portal xdg-desktop-portal-gtk \
    at-spi2-core orca speech-dispatcher-espeak-ng espeak-ng python3-pyatspi \
    && rm -rf /var/lib/apt/lists/* && dbus-uuidgen --ensure
RUN apt-get update && apt-get install -y --no-install-recommends libglib2.0-bin \
    && rm -rf /var/lib/apt/lists/* && useradd -u 1000 -d /session -M tester \
    && install -d -o 1000 -g 1000 -m 0700 /session
COPY qa-desktop.sh /usr/local/bin/qa-desktop
USER 1000:1000
ENV HOME=/session XDG_RUNTIME_DIR=/session/run DISPLAY=:99 XDG_CURRENT_DESKTOP=GNOME XDG_SESSION_TYPE=x11 GDK_BACKEND=x11
ENV DBUS_SESSION_BUS_ADDRESS=unix:path=/session/run/bus
WORKDIR /session
ENTRYPOINT ["bash", "/usr/local/bin/qa-desktop", "inside"]
