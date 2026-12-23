# shortshift-wsl — the dedicated WSL distribution shortshift.exe imports on Windows
# (`wsl --import shortshift …`): Debian trixie-slim with systemd, Docker Engine,
# openFPGALoader (with kmod + udev, so usbipd can attach a board and its udev rule
# lets the user open it; usbip for shortshift.exe's usb-tunnel, the route when a firewall
# blocks `usbipd attach --wsl`), make, nano, neovim and a minimal python3 (for the examples' host-side make steps, e.g.
# openxc7.mk's runtime stamp); compilers and the toolchains live in the toolchain images.
# ~130 MB as a gzipped rootfs. Built as an image, exported to a rootfs tarball by
# release.yml (`docker export` | gzip). The launcher is copied in by setup (it rides in
# shortshift.exe, so a newer exe updates it without a re-import); the Linux user is
# created at setup, named after the Windows user.

FROM debian:trixie-slim
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
      systemd systemd-sysv dbus libpam-systemd dbus-user-session ca-certificates curl \
      docker.io docker-cli containerd iptables \
      openfpgaloader usbutils usbip kmod udev \
      make sudo python3-minimal nano neovim wget git \
    && apt-get clean && rm -rf /var/lib/apt/lists/* /var/cache/apt/* /usr/share/man/* \
    && find /usr/share/doc -type f ! -name copyright -delete  # keep each package's license
# WSL reads this at boot: systemd as PID 1 (so docker.service runs); the default user is
# set by setup once it exists.
# Docker under WSL2 needs the legacy iptables backend: with nftables, dockerd fails to set
# up its chains, and the socket-activated docker.service leaves clients hanging.
RUN update-alternatives --set iptables /usr/sbin/iptables-legacy && \
    update-alternatives --set ip6tables /usr/sbin/ip6tables-legacy
RUN printf '[boot]\nsystemd=true\n\n[interop]\nappendWindowsPath=false\n' > /etc/wsl.conf && \
    systemctl enable docker.service containerd.service && \
    systemctl mask systemd-networkd-wait-online.service getty@tty1.service && \
    mkdir -p /usr/local/bin && \
    printf 'shortshift-wsl\n' > /etc/hostname
# a marker setup checks to tell this distro from a user's own
RUN printf 'SHORTSHIFT_WSL=1\n' > /etc/shortshift-wsl
# `code` and `codium`: Windows' VS Code or VSCodium (the distro has no Windows PATH);
# setup also writes these files.
# VS Code's WSL extension downloads its server into the distro with wget.
COPY code codium /usr/local/bin/
RUN command -v docker && command -v dockerd && command -v wget && command -v openFPGALoader && command -v usbip && command -v python3 && command -v nano && command -v nvim && command -v modprobe && command -v udevadm
