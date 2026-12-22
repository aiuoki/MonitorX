#!/bin/sh
# Keeps the agent running from login on, without the menu bar app.
# usage: launchd.sh install | uninstall     (expects "MonitorX.app" in /Applications)
set -eu
LABEL=local.mac-panel
PLIST="$HOME/Library/LaunchAgents/$LABEL.plist"
AGENT="/Applications/MonitorX.app/Contents/MacOS/mac-panel"
LOG="$HOME/Library/Logs/mac-panel.log"

case "${1:-}" in
install)
  [ -x "$AGENT" ] || { echo "Move MonitorX.app to /Applications first." >&2; exit 1; }
  mkdir -p "$HOME/Library/LaunchAgents"
  cat > "$PLIST" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>$LABEL</string>
  <key>ProgramArguments</key><array><string>$AGENT</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>ThrottleInterval</key><integer>10</integer>
  <key>StandardOutPath</key><string>$LOG</string>
  <key>StandardErrorPath</key><string>$LOG</string>
</dict></plist>
PL
  launchctl bootout "gui/$(id -u)/$LABEL" 2>/dev/null || true
  sleep 1
  if /usr/sbin/lsof -nP -iTCP:4711 -sTCP:LISTEN >/dev/null 2>&1; then
    echo "Port 4711 is in use (an agent started by the app?). Quit that process, then run this again:" >&2
    /usr/sbin/lsof -nP -iTCP:4711 -sTCP:LISTEN >&2
    exit 1
  fi
  launchctl bootstrap "gui/$(id -u)" "$PLIST"
  i=0
  until /usr/bin/curl -fs http://127.0.0.1:4711/api/health >/dev/null; do
    i=$((i + 1))
    [ "$i" -lt 20 ] || { echo "The agent did not start; see $LOG" >&2; exit 1; }
    sleep 0.5
  done
  echo "Installed: http://localhost:4711"
  ;;
uninstall)
  launchctl bootout "gui/$(id -u)/$LABEL" 2>/dev/null || true
  rm -f "$PLIST"
  echo "Removed. Your data stays in ~/Library/Application Support."
  ;;
*)
  echo "usage: $0 install|uninstall" >&2
  exit 2
  ;;
esac
