#!/bin/sh
# Adds a launcher entry and icon for the current user, pointing at this
# folder. Run it again after moving the folder. Remove with --uninstall.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
data=${XDG_DATA_HOME:-$HOME/.local/share}
apps=$data/applications
icons=$data/icons/hicolor/scalable/apps
if [ "${1:-}" = "--uninstall" ]; then
    rm -f "$apps/rusty-darts.desktop" "$icons/rusty-darts.svg"
    echo "Launcher entry removed. Your data in $data/rusty-darts is kept."
    exit 0
fi
mkdir -p "$apps" "$icons"
cp "$here/rusty-darts.svg" "$icons/rusty-darts.svg"
sed "s|^Exec=.*|Exec=\"$here/rusty-darts\"|" "$here/rusty-darts.desktop" > "$apps/rusty-darts.desktop"
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$apps" || true
echo "Added Rusty Darts to the application menu."
