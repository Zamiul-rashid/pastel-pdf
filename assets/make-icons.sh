#!/usr/bin/env sh
# Regenerates icon-256.png, icon.ico and icon.icns from icon.svg (needs ImageMagick + python3).
# Renders with Chrome/Chromium when available: ImageMagick's built-in SVG renderer drops gradients.
set -eu
cd "$(dirname "$0")"
T=$(mktemp -d) && trap 'rm -rf "$T"' EXIT
CHROME=$(command -v google-chrome || command -v chromium || command -v chromium-browser || true)
if [ -n "$CHROME" ]; then
  sed 's/width="256" height="256"/width="1024" height="1024"/' icon.svg > "$T/icon.svg"
  "$CHROME" --headless=new --disable-gpu --no-sandbox --hide-scrollbars --default-background-color=00000000 \
    --window-size=1024,1024 --screenshot="$T/master.png" "file://$T/icon.svg" >/dev/null 2>&1
else
  convert -background none -density 1536 icon.svg -resize 1024x1024 "PNG32:$T/master.png"
fi
for s in 16 24 32 48 64 128 256 512 1024; do
  convert "$T/master.png" -filter Lanczos -resize ${s}x${s} -depth 8 "PNG32:$T/$s.png"
done
cp "$T/256.png" icon-256.png
convert "$T/16.png" "$T/24.png" "$T/32.png" "$T/48.png" "$T/64.png" "$T/128.png" "$T/256.png" icon.ico
# .icns = "icns" + total length, then (type, length, PNG) entries; PNG payloads work on macOS 10.7+.
python3 - "$T" <<'PY'
import struct, sys
d = sys.argv[1]
body = b""
for t, s in [(b"icp5", 32), (b"icp6", 64), (b"ic07", 128), (b"ic08", 256), (b"ic09", 512), (b"ic10", 1024)]:
    png = open(f"{d}/{s}.png", "rb").read()
    body += t + struct.pack(">I", len(png) + 8) + png
open("icon.icns", "wb").write(b"icns" + struct.pack(">I", len(body) + 8) + body)
PY
