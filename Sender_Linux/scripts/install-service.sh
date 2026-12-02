#!/bin/sh
# Install the sender and its systemd user service. Changes nothing outside your home directory.
#   scripts/install-service.sh            copy the binary and the unit, do not start anything
#   scripts/install-service.sh --enable   also start it now and at every login
#   scripts/install-service.sh --remove   stop it, disable it, delete both files
# Pair once by hand first when the link needs a code (Wi-Fi): a service has no keyboard to type one.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
bin="$HOME/.local/bin/afterscreen"
unit="$HOME/.config/systemd/user/afterscreen-sender.service"

case "${1:-}" in
  --remove)
    systemctl --user disable --now afterscreen-sender.service 2>/dev/null || true
    rm -f "$unit" "$bin"
    systemctl --user daemon-reload
    echo "removed"
    exit 0 ;;
esac

[ -x "$here/target/release/afterscreen" ] || { echo "build first: cargo build --release" >&2; exit 1; }
mkdir -p "$HOME/.local/bin" "$HOME/.config/systemd/user"
install -m 755 "$here/target/release/afterscreen" "$bin"
install -m 644 "$here/contrib/afterscreen-sender.service" "$unit"
systemctl --user daemon-reload
echo "installed $bin and $unit"
if [ "${1:-}" = "--enable" ]; then
  systemctl --user enable --now afterscreen-sender.service
  echo "enabled; logs: journalctl --user -u afterscreen-sender -f"
else
  echo "not started. To start it now and at every login: $0 --enable"
fi
