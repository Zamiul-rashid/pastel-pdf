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

fail=0
for crate in "${need[@]}"; do
  # `cargo tree -i` prints nothing (and still exits 0) when the crate isn't in the build.
  if [ -z "$(cargo tree --locked -e normal -i "$crate" --depth 0 2>/dev/null)" ]; then
    echo "error: $crate is not in the build: copied text would never reach the system clipboard." >&2
    echo "       Add \"clipboard\" to eframe's features in Cargo.toml (or its successor feature)." >&2
    fail=1
  else
    echo "ok: $crate"
  fi
done
exit $fail
