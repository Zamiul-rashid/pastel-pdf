#!/usr/bin/env bash
# Fails unless this OS's build of Pastel talks to the system clipboard.
#
# eframe is used with default-features = false, so its "clipboard" feature must be listed by
# hand. Without it egui keeps copied text in a variable inside the app and nothing reaches other
# programs (Pastel 0.1.5 to 0.2.3 shipped that way). This checks for the backend crates
# themselves, not the feature's name, so a renamed or split feature in a future eframe fails
# here instead of in users' hands.
#   arboard            Windows, macOS, X11
#   smithay-clipboard  Wayland (Linux and the BSDs)
set -euo pipefail
cd "$(dirname "$0")/.."

need=(arboard)
case "$(uname -s)" in
  Linux | *BSD) need+=(smithay-clipboard) ;;
esac

# Ask cargo tree (feature-aware, like the real build; `cargo metadata` is not: it lists optional
# dependencies whose feature is off). First check that cargo works at all, retrying: a network
# hiccup fetching crate data must not read as a missing backend.
ok=""
for attempt in 1 2 3; do
  err=$(mktemp)
  if cargo tree -e normal --depth 0 >/dev/null 2>"$err"; then
    ok=1
    rm -f "$err"
    break
  fi
  echo "cargo tree failed (attempt $attempt of 3):" >&2
  cat "$err" >&2
  rm -f "$err"
  [ "$attempt" -lt 3 ] && sleep $((attempt * 10))
done
if [ -z "$ok" ]; then
  echo "error: couldn't check the clipboard backends: cargo failed (above). This is not a clipboard bug." >&2
  exit 2
fi

# With cargo working, a crate is in the build only if `cargo tree -i` lists it. It prints nothing
# when the crate is in Cargo.lock but not built here, and fails when it isn't in Cargo.lock.
fail=0
for crate in "${need[@]}"; do
  if out=$(cargo tree -e normal -i "$crate" --depth 0 2>/dev/null) && [ -n "$out" ]; then
    echo "ok: $crate"
  else
    echo "error: $crate is not in the build: copied text would never reach the system clipboard." >&2
    echo "       Add \"clipboard\" to eframe's features in Cargo.toml (or its successor feature)." >&2
    fail=1
  fi
done
exit $fail
