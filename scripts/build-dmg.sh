#!/bin/sh
# Builds the installers to share, dist/MonitorX-en.dmg and dist/MonitorX-es.dmg, from dist/MonitorX.app
# (run build-app.sh first). Same app; only the window text and the read-me change.
# Finder lays out the window, so it opens for a moment.
set -eu
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP="$ROOT/dist/MonitorX.app"
NAME=MonitorX
[ -d "$APP" ] || { echo "Run scripts/build-app.sh first." >&2; exit 1; }
WANT="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)"
[ "$(defaults read "$APP/Contents/Info" CFBundleShortVersionString)" = "$WANT" ] || { echo "dist/MonitorX.app is not version $WANT; run scripts/build-app.sh." >&2; exit 1; }
[ ! -e "/Volumes/$NAME" ] || { echo "Eject the $NAME disk first." >&2; exit 1; }

TMP="$(mktemp -d)"
trap 'hdiutil detach -quiet "/Volumes/$NAME" 2>/dev/null || true; rm -rf "$TMP"' EXIT
# build <language> <text in the window> <name of the Applications shortcut> <read-me>
build() {
lang="$1" text="$2" folder="$3" readme="$4"
rm -rf "$TMP"/*
mkdir -p "$TMP/disk/.background"
/usr/bin/ditto "$APP" "$TMP/disk/MonitorX.app"
ln -s /Applications "$TMP/disk/$folder"
cp "$ROOT/docs/$readme" "$TMP/disk/$readme"
swift "$ROOT/scripts/dmg-background.swift" "$TMP/disk/.background/background.tiff" "$text"

hdiutil create -quiet -volname "$NAME" -srcfolder "$TMP/disk" -fs HFS+ -format UDRW "$TMP/rw.dmg"
hdiutil attach -quiet -noautoopen "$TMP/rw.dmg"
osascript >/dev/null <<OSA
tell application "Finder"
  tell disk "$NAME"
    open
    set w to container window
    set current view of w to icon view
    set toolbar visible of w to false
    set statusbar visible of w to false
    set the bounds of w to {200, 140, 840, 660}
    set o to the icon view options of w
    set arrangement of o to not arranged
    set icon size of o to 112
    set text size of o to 13
    set background picture of o to file ".background:background.tiff"
    set position of item "MonitorX.app" to {170, 170}
    set position of item "$folder" to {470, 170}
    set position of item "$readme" to {320, 325}
    -- Out of sight for people whose Finder shows hidden files.
    repeat with n in {".background", ".fseventsd", ".DS_Store", ".Trashes"}
      try
        set position of item n to {320, 1200}
      end try
    end repeat
    update without registering applications
    delay 1
    close
  end tell
end tell
OSA
rm -rf "/Volumes/$NAME/.fseventsd"
sync
hdiutil detach -quiet "/Volumes/$NAME"
rm -f "$ROOT/dist/MonitorX-$lang.dmg"
hdiutil convert -quiet "$TMP/rw.dmg" -format UDZO -imagekey zlib-level=9 -o "$ROOT/dist/MonitorX-$lang.dmg"
echo "Built $ROOT/dist/MonitorX-$lang.dmg"
}
build en "Drag MonitorX to Applications" Applications ReadMe.txt
build es "Arrastra MonitorX a Aplicaciones" Aplicaciones Leeme.txt
