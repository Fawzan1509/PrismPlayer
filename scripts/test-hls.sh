#!/usr/bin/env bash
set -euo pipefail

# Single-command verifier for HDR / Dolby Vision / E-AC-3 Atmos fMP4 HLS playback
# in Safari or QuickTime Player before launching the SwiftUI app.
#
# Usage:
#   ./scripts/test-hls.sh "<stream-url>" [safari|quicktime]

URL="${1:-}"
TARGET="${2:-quicktime}"
PORT="${PORT:-11480}"
PROXY_BASE="http://127.0.0.1:${PORT}"

if [[ -z "$URL" ]]; then
  echo "Usage: $0 \"<mkv-url>\" [safari|quicktime]" >&2
  exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
PROXY_BIN="${REPO_ROOT}/proxy/target/release/mkv-remux-proxy"
PROXY_PID=""
SESSION_ID=""

cleanup() {
  if [[ -n "$SESSION_ID" ]]; then
    curl -fsS -X DELETE "${PROXY_BASE}/session/${SESSION_ID}" >/dev/null 2>&1 || true
  fi
  if [[ -n "$PROXY_PID" ]]; then
    kill "$PROXY_PID" >/dev/null 2>&1 || true
    wait "$PROXY_PID" >/dev/null 2>&1 || true
  fi
}
trap cleanup EXIT INT TERM

if ! curl -fsS "${PROXY_BASE}/health" >/dev/null 2>&1; then
  if [[ ! -x "$PROXY_BIN" ]]; then
    echo "Building mkv-remux-proxy (release)..."
    (cd "${REPO_ROOT}/proxy" && cargo build --release)
  fi
  echo "Starting proxy on ${PROXY_BASE}..."
  "$PROXY_BIN" --port "$PORT" &
  PROXY_PID=$!

  for _ in $(seq 1 40); do
    if curl -fsS "${PROXY_BASE}/health" >/dev/null 2>&1; then
      break
    fi
    sleep 0.15
  done
fi

echo "Probing and creating HLS remux session..."
PAYLOAD=$(python3 -c 'import json, sys; print(json.dumps({"url": sys.argv[1]}))' "$URL")
SESSION_JSON=$(curl -sS -w "\n%{http_code}" -X POST "${PROXY_BASE}/session" \
  -H "Content-Type: application/json" \
  -d "$PAYLOAD")

HTTP_CODE=$(echo "$SESSION_JSON" | tail -n1)
BODY=$(echo "$SESSION_JSON" | sed '$d')

if [[ "$HTTP_CODE" -lt 200 || "$HTTP_CODE" -ge 300 ]]; then
  echo "Error ($HTTP_CODE): $BODY" >&2
  exit 1
fi

SESSION_ID=$(echo "$BODY" | python3 -c 'import json, sys; print(json.load(sys.stdin)["session_id"])')
PLAYLIST_URL=$(echo "$BODY" | python3 -c 'import json, sys; print(json.load(sys.stdin)["stable_playlist_url"])')

echo "$BODY" | python3 -c '
import json, sys
d = json.load(sys.stdin)
p = d["probe"]
v = p["video"]
strat = v["remux_strategy"]
print("\nSession:   " + str(d["session_id"]))
print("Playlist:  " + str(d["stable_playlist_url"]))
print("Video:     %sx%s %s | range=%s | strategy=%s (tag=%s)" % (
    v["width"], v["height"], v["codec"], v["dynamic_range"], strat["mode"], strat["tag"]
))
if v.get("dolby_vision"):
    dv = v["dolby_vision"]
    print("DV Info:   Profile %s.%s (RPU=%s, EL=%s, BL=%s)" % (
        dv["profile"], dv["bl_compat_id"], dv["rpu_present"], dv["el_present"], dv["bl_present"]
    ))
for a in p["audio_streams"]:
    sel = "*" if a["stream_index"] == d.get("selected_audio_stream_index") else " "
    print("Audio [%s]: #%s %s -> %s" % (sel, a["stream_index"], a["display_name"], a["action"]))
for w in p["warnings"]:
    print("Warning:   " + str(w))
print("FFmpeg:    " + str(d["ffmpeg_command"]) + "\n")
'

case "$TARGET" in
  safari)
    echo "Opening in Safari..."
    open -a Safari "$PLAYLIST_URL"
    ;;
  quicktime|qt)
    echo "Opening in QuickTime Player..."
    open -a "QuickTime Player" "$PLAYLIST_URL"
    ;;
  *)
    echo "Unknown target '$TARGET'; playlist ready at: $PLAYLIST_URL"
    ;;
esac

if [[ -n "$PROXY_PID" ]]; then
  echo "Press Ctrl+C to stop the proxy and clean up temp segments."
  wait "$PROXY_PID"
else
  echo "Proxy is already running externally. Leaving session open at: $PLAYLIST_URL"
  SESSION_ID=""
fi
