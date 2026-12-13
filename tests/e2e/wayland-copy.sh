#!/usr/bin/env bash
# End-to-end check that copying in Pastel reaches the Wayland clipboard: a headless GNOME Shell
# with its own home, runtime dir and D-Bus session (nothing touches your desktop), Pastel on
# Wayland only, real Ctrl+A / Ctrl+C, and the text read back through the compositor.
#
#   tests/e2e/wayland-copy.sh [path/to/pastel]     (default: target/debug/pastel)
#
# Needs gnome-shell (46+), dbus-run-session and python3-gi. Not run in CI (no GNOME there);
# run it before a release on a GNOME machine. build/check-clipboard.sh covers the build in CI.
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
pastel=$(realpath "${1:-$repo/target/debug/pastel}")
for tool in gnome-shell dbus-run-session python3; do
  command -v "$tool" >/dev/null || { echo "skipped: $tool not installed" >&2; exit 77; }
done
python3 -c 'import gi' 2>/dev/null || { echo "skipped: python3-gi not installed" >&2; exit 77; }

work=$(mktemp -d)
cleanup() {
  # The private session's helpers (portals, gvfs) can outlive it briefly: stop the ones that
  # still use our runtime dir, unmount the document portal, then delete.
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    left=$(for p in $(pgrep -u "$(id -u)"); do
      { tr '\0' '\n' < "/proc/$p/environ"; } 2>/dev/null | grep -qx "XDG_RUNTIME_DIR=$work/run" && echo "$p"
    done || true)
    [ -z "$left" ] && break
    [ "$_" = 5 ] && kill $left 2>/dev/null || true
    sleep 0.5
  done
  if mountpoint -q "$work/run/doc" 2>/dev/null; then
    fusermount3 -uz "$work/run/doc" 2>/dev/null || fusermount -uz "$work/run/doc" 2>/dev/null || true
  fi
  rm -rf "$work"
}
trap cleanup EXIT
mkdir -p "$work/home" "$work/run"
chmod 700 "$work/run"
# A line break in the name makes Pastel run on its own instead of handing the file to a Pastel
# you already have open (single-instance messages are one path per line).
pdf="$work/review
copy.pdf"
cp "$repo/tests/corpus/latex_review.pdf" "$pdf"
# PDFium: next to a repo build it is found in pdfium/; else use an installed copy if there is one.
lib=$( [ -d /usr/lib/pastel-pdf ] && echo /usr/lib/pastel-pdf || true )

env -i PATH=/usr/bin:/bin HOME="$work/home" XDG_RUNTIME_DIR="$work/run" LANG=C.UTF-8 \
  XDG_CONFIG_HOME="$work/home/.config" XDG_DATA_HOME="$work/home/.local/share" XDG_CACHE_HOME="$work/home/.cache" \
  LD_LIBRARY_PATH="$lib" \
  dbus-run-session -- bash -c '
    gnome-shell --headless --wayland --no-x11 --virtual-monitor 1100x800 >"$1/shell.log" 2>&1 &
    shell=$!
    python3 -I "$2" "$1" "$3" "$4" "1 Introduction
Low-rank adaptation is the common way to teach a multimodal model something new." >"$1/result.txt"
    status=$?
    kill $shell; wait $shell 2>/dev/null
    exit $status' _ "$work" "$repo/tests/e2e/wayland_copy.py" "$pastel" "$pdf" >"$work/session.log" 2>&1 || {
  status=$?
  cat "$work/result.txt" 2>/dev/null
  echo "--- last lines of the GNOME session log:" >&2
  tail -n 15 "$work/session.log" >&2
  exit $status
}
cat "$work/result.txt"
