# Pastel

A minimal, fast PDF reader in Rust, modeled on the simplicity of Edge's PDF viewer. It uses the same engine, PDFium.

- **Browser-style tabs.** Drag a tab out to give it its own window, or drop it onto another window to merge. Tabs can also run down the side, and that sidebar collapses to an icon rail.
- **Smooth at any refresh rate.** Pages render as 512 px tiles on a background thread, and frames are vsync-paced at your display's rate. While you zoom, the current tiles are scaled instantly and sharp ones replace them about 120 ms later.
- **Find with fuzzy matching.** Typo-tolerant search (Myers bit-parallel algorithm) that works in any script, including Bengali.
- **Annotations.** Highlight, pen, eraser and sticky notes, with undo/redo. Saving writes a temporary file and then swaps it in, so a crash can't corrupt your PDF.
- **Copy that pastes clean.** Ctrl+C puts plain text on the system clipboard (Wayland, X11, Windows, macOS): paragraphs rejoined, words hyphenated at line ends made whole, ligatures expanded, and the margin line numbers of a review copy (ACL, `lineno`) left out. Tables and headings keep their line breaks.
- **Follows the file.** When another program rewrites an open PDF (say, LaTeX recompiling), the tab reloads and keeps your place. A tab with unsaved annotations asks first.
- **Pastel themes.** Light and dark, with an outline and page-thumbnail sidebar.

## Install

Downloads for every platform are on the [website](https://zamiul-rashid.github.io/pastel-pdf/) and the [latest release](https://github.com/Zamiul-rashid/pastel-pdf/releases/latest).

- **Debian / Ubuntu**, from the signed apt repository (updates arrive with `apt upgrade`):
  ```sh
  sudo install -d -m 0755 /etc/apt/keyrings
  curl -fsSL https://zamiul-rashid.github.io/pastel-pdf/apt/pastel-archive-keyring.gpg | sudo tee /etc/apt/keyrings/pastel-archive-keyring.gpg > /dev/null
  echo "deb [signed-by=/etc/apt/keyrings/pastel-archive-keyring.gpg] https://zamiul-rashid.github.io/pastel-pdf/apt stable main" | sudo tee /etc/apt/sources.list.d/pastel-pdf.list
  sudo apt update && sudo apt install pastel-pdf
  ```
- **Fedora / openSUSE:** `pastel-pdf.x86_64.rpm`. **Arch:** `pastel-pdf-x86_64.pkg.tar.zst` or the `PKGBUILD`.
- **Windows:** `Pastel-Setup-x64.exe`, or the portable `Pastel-windows-x64.zip`. The installer isn't code-signed, so SmartScreen may ask you to confirm.
- **macOS 11+:** `Pastel-macOS-arm64.dmg` (Apple silicon) or `Pastel-macOS-x64.dmg` (Intel). The app isn't notarized, so on first launch right-click it and choose Open, or allow it in System Settings → Privacy & Security.

## Build and run

```sh
./build/fetch-pdfium.sh          # Windows: ./build/fetch-pdfium.ps1
cargo run --release -- file.pdf
cargo test
tests/e2e/wayland-copy.sh        # Linux with GNOME: copy reaches the Wayland clipboard (not in CI)
```

Linux, to install for your user and optionally make Pastel the default PDF app:

```sh
packaging/install-linux.sh --default
```

## Shortcuts

| Keys | Action |
|---|---|
| Ctrl+O / Ctrl+T | Open PDF(s) |
| Ctrl+W, Ctrl+Shift+T | Close tab, reopen the last closed tab |
| Ctrl+Tab / Ctrl+Shift+Tab | Next / previous tab |
| Ctrl+F, Enter / Shift+Enter, Esc | Find, next / previous match, close Find |
| Ctrl + / Ctrl − / Ctrl+0, Ctrl+wheel, pinch | Zoom |
| Ctrl+] / Ctrl+[ | Rotate |
| Ctrl+B | Contents sidebar (outline / pages) |
| Ctrl+Shift+B | Vertical tabs, then collapse them to a rail |
| Ctrl+Z / Ctrl+Y | Undo / redo annotations |
| Ctrl+S / Ctrl+Shift+S | Save / save as |
| F5, Ctrl+R | Reload from disk |
| F12 | Frame-time overlay |

## Layout

`src/doc.rs` is the PDFium thread (rendering, text, annotations, saving). `src/view.rs` is one document: layout, tiles, scrolling, selection, find, tools. `src/app.rs` holds the windows, tabs, toolbar and session. `src/search.rs` is the search code and `src/theme.rs` the palette and icons.

## License

Pastel is free software under the [GNU GPL v3 or later](LICENSE). You may use, study, share and change it; if you distribute a modified version, you must release its source under the same license. PDFium is BSD-3-Clause and Apache-2.0 (its licenses ship with every package).
