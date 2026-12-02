#!/usr/bin/env bash
# Read-only environment probe for the Afterscreen Linux Sender (Ubuntu 24.04, Intel/NVIDIA hybrid).
# Changes nothing. Output goes to probe-results/probe-<date>.txt and to the screen.
# Leaves out serial numbers, MAC addresses and the host name on purpose.
set -u
OUT_DIR="$(cd "$(dirname "$0")/.." && pwd)/probe-results"
mkdir -p "$OUT_DIR"
OUT="$OUT_DIR/probe-$(date +%Y%m%d-%H%M).txt"
RECEIVER_IP="${RECEIVER_IP:-192.0.2.10}"   # the iMac (Receiver) on the LAN

sec() { printf '\n===== %s =====\n' "$1"; }
run() { printf '$ %s\n' "$*"; ( "$@" ) 2>&1 | head -${LINES_MAX:-40}; }

{
sec "OS / session"
run lsb_release -ds
run uname -r
echo "XDG_SESSION_TYPE=${XDG_SESSION_TYPE:-?}  XDG_CURRENT_DESKTOP=${XDG_CURRENT_DESKTOP:-?}"
run gnome-shell --version

sec "CPU / GPU"
run bash -c "lscpu | grep -E 'Model name|^CPU\(s\)'"
run bash -c "lspci -nn | grep -Ei 'vga|3d|display'"
run prime-select query
run nvidia-smi --query-gpu=name,driver_version --format=csv,noheader

sec "VA-API (Intel video encode)"
run vainfo
echo "-- look for VAProfileHEVCMain/Main10 and H264 with VAEntrypointEncSlice or EncSliceLP"

sec "PipeWire / portal"
run pipewire --version
run bash -c "wpctl status | head -25"
run busctl --user get-property org.freedesktop.portal.Desktop /org/freedesktop/portal/desktop org.freedesktop.portal.ScreenCast version
run busctl --user get-property org.freedesktop.portal.Desktop /org/freedesktop/portal/desktop org.freedesktop.portal.ScreenCast AvailableSourceTypes
run busctl --user get-property org.freedesktop.portal.Desktop /org/freedesktop/portal/desktop org.freedesktop.portal.ScreenCast AvailableCursorModes
echo "-- AvailableSourceTypes bit 4 (value with 4 set, e.g. 7) means a VIRTUAL monitor source type is offered"

sec "Mutter ScreenCast (virtual monitor)"
run bash -c "busctl --user introspect org.gnome.Mutter.ScreenCast /org/gnome/Mutter/ScreenCast | grep -iE 'RecordVirtual|RecordMonitor|Version'"

sec "Build tools / libraries"
run rustc --version
run cargo --version
run bash -c "dpkg -l | awk '/libpipewire-0.3-dev|libspa-0.2-dev|libva-dev|libdrm-dev|libavahi-client-dev|libclang-dev|pkg-config/{print \$2, \$3}'"

sec "Network to the Receiver ($RECEIVER_IP)"
run ip -br addr
run ping -c 2 -W 2 "$RECEIVER_IP"
run bash -c "timeout 6 avahi-browse -rt _afterscreen._tcp | head -20"
run bash -c "ufw status 2>/dev/null | head -3"
} 2>&1 | tee "$OUT"

echo
echo "Saved: $OUT"
