# Pastel

A minimal, fast PDF reader in Rust, modeled on the simplicity of Edge's PDF viewer. It uses the same engine, PDFium.

- **Browser-style tabs.** Drag a tab out to give it its own window, or drop it onto another window to merge. Tabs can also run down the side, and that sidebar collapses to an icon rail.
- **Smooth at any refresh rate.** Pages render as 512 px tiles on a background thread, and frames are vsync-paced at your display's rate. While you zoom, the current tiles are scaled instantly and sharp ones replace them about 120 ms later.
- **Find with fuzzy matching.** Typo-tolerant search (Myers bit-parallel algorithm) that works in any script, including Bengali.
- **Annotations.** Highlight, pen, eraser and sticky notes, with undo/redo. Saving writes a temporary file and then swaps it in, so a crash can't corrupt your PDF.
- **Pastel themes.** Light and dark, with an outline and page-thumbnail sidebar.

## Build and run

```sh
./build/fetch-pdfium.sh          # Windows: ./build/fetch-pdfium.ps1
cargo run --release -- file.pdf
cargo test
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
| F12 | Frame-time overlay |

## Layout

`src/doc.rs` is the PDFium thread (rendering, text, annotations, saving). `src/view.rs` is one document: layout, tiles, scrolling, selection, find, tools. `src/app.rs` holds the windows, tabs, toolbar and session. `src/search.rs` is the search code and `src/theme.rs` the palette and icons.
