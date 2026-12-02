#!/bin/sh
# Put a double-clickable launcher on the desktop (and nothing else). It runs `afterscreen tray --open`:
# the tray icon, the web server and the page, all from the one executable.
#   scripts/make-launcher.sh [--bin PATH]   create it (default executable: target/release/afterscreen)
#   scripts/make-launcher.sh --remove       delete it
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
bin="$here/target/release/afterscreen"
desk=$(xdg-user-dir DESKTOP 2>/dev/null || echo "$HOME/Desktop")
file="$desk/afterscreen-sender.desktop"
case "${1:-}" in
  --remove) rm -f "$file"; echo "removed $file"; exit 0 ;;
  --bin) bin=$(readlink -f "${2:?--bin needs a path}") ;;
esac
[ -x "$bin" ] || { echo "no executable at $bin (cargo build --release first)" >&2; exit 1; }
mkdir -p "$desk"
cat > "$file" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Afterscreen Sender
Comment=Send this desktop to an Afterscreen Receiver
Exec=$bin tray --open
Icon=video-display
Terminal=false
Categories=Utility;
DESKTOP
chmod +x "$file"
# GNOME asks once before running a launcher from the desktop; mark it as trusted.
gio set "$file" metadata::trusted true 2>/dev/null || true
echo "created $file -> $bin tray --open (right-click > Allow Launching if it is shown as a plain file)"
