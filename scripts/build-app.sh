#!/bin/sh
# Builds dist/MonitorX.app (menu bar icon + agent).
# The app holds only the program: each person's data stays in their own Library folder.
set -eu
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP="$ROOT/dist/MonitorX.app"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)"

# Without this the binary carries the path of the home folder it was built in.
(cd "$ROOT" && RUSTFLAGS="--remap-path-prefix=$HOME=/build" cargo build --release)
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
/usr/bin/swiftc -O -target arm64-apple-macosx14.0 -o "$APP/Contents/MacOS/MonitorX" "$ROOT"/menubar/*.swift
cp "$ROOT/target/release/mac-panel" "$APP/Contents/MacOS/mac-panel"
cp "$ROOT/THIRD-PARTY.txt" "$APP/Contents/Resources/"
# The icon is an Icon Composer file; compiling it needs Xcode.
xcrun actool "$ROOT/menubar/icon/AppIcon.icon" --compile "$APP/Contents/Resources" --app-icon AppIcon --platform macosx \
  --minimum-deployment-target 14.0 --output-partial-info-plist /dev/null >/dev/null
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>local.mac-panel.app</string>
  <key>CFBundleName</key><string>MonitorX</string>
  <key>CFBundleExecutable</key><string>MonitorX</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundleIconName</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>LSUIElement</key><true/>
  <key>NSAppTransportSecurity</key><dict><key>NSAllowsLocalNetworking</key><true/></dict>
</dict></plist>
PLIST
/usr/bin/codesign --force --deep -s - "$APP"
echo "Built $APP"
