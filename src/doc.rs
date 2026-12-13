//! The document thread: owns PDFium (not thread-safe) and every open document.
//! The UI talks to it only through `Cmd` / `Res` channels, so it never blocks on rendering.

use crossbeam_channel::{Receiver, Sender, unbounded};
use egui::{Color32, ColorImage, Pos2, Rect, ViewportId, pos2};
use pdfium_render::prelude::*;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

pub type DocId = u64;
pub const TILE: u32 = 512;

/// Device pixels per PDF point for zoom bucket `q` (steps of √2).
pub fn bucket_scale(q: i32) -> f32 {
    2f32.powf(q as f32 / 2.0)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct TileKey {
    pub page: u32,
    pub q: i32,
    pub rot: u8,
    pub tx: u32,
    pub ty: u32,
    pub ver: u32,
}

/// Page size in points as displayed (intrinsic /Rotate applied), plus the affine map from
/// PDF page space (y up) to display space (origin top-left, y down).
#[derive(Clone, Copy, Debug)]
pub struct PageInfo {
    pub w: f32,
    pub h: f32,
    m: [f32; 6],
}

impl PageInfo {
    fn to_display(&self, x: f32, y: f32) -> Pos2 {
        let [a, b, c, d, e, f] = self.m;
        pos2(a * x + c * y + e, b * x + d * y + f)
    }
    fn to_page(&self, p: Pos2) -> (f32, f32) {
        let [a, b, c, d, e, f] = self.m;
        let det = a * d - b * c;
        let (x, y) = (p.x - e, p.y - f);
        ((d * x - c * y) / det, (a * y - b * x) / det)
    }
    fn rect_to_display(&self, r: &PdfRect) -> Rect {
        Rect::from_two_pos(
            self.to_display(r.left().value, r.bottom().value),
            self.to_display(r.right().value, r.top().value),
        )
    }
    fn rect_to_page(&self, r: Rect) -> PdfRect {
        let (x0, y0) = self.to_page(r.min);
        let (x1, y1) = self.to_page(r.max);
        PdfRect::new_from_values(y0.min(y1), x0.min(x1), y0.max(y1), x0.max(x1))
    }
}

#[derive(Clone, Debug)]
pub struct OutlineItem {
    pub title: String,
    pub depth: u8,
    pub page: Option<u32>,
}

pub struct DocInfo {
    pub pages: Vec<PageInfo>,
    pub outline: Vec<OutlineItem>,
}

#[derive(Clone, Debug)]
pub enum Link {
    Page(u32),
    Uri(String),
}

/// Characters with their boxes in display space, plus links.
#[derive(Default)]
pub struct PageText {
    pub chars: Vec<char>,
    pub boxes: Vec<Rect>,
    pub links: Vec<(Rect, Link)>,
}

#[derive(Clone, Debug)]
pub enum AnnotOp {
    Highlight {
        rects: Vec<Rect>,
        color: Color32,
    },
    Ink {
        strokes: Vec<Vec<Pos2>>,
        color: Color32,
        width: f32,
    },
    Note {
        at: Pos2,
        text: String,
    },
    /// Hide the topmost markup annotation under a point (hidden, not deleted, so indices stay stable for undo).
    Erase {
        at: Pos2,
    },
    SetHidden {
        index: usize,
        hidden: bool,
    },
    DeleteLast,
}

pub enum Cmd {
    Open {
        id: DocId,
        path: PathBuf,
        password: Option<String>,
    },
    Close {
        id: DocId,
    },
    Tile {
        id: DocId,
        key: TileKey,
    },
    Thumb {
        id: DocId,
        page: u32,
        ver: u32,
        rot: u8,
    },
    Text {
        id: DocId,
        page: u32,
    },
    Annot {
        id: DocId,
        page: u32,
        op: AnnotOp,
    },
    Save {
        id: DocId,
        path: PathBuf,
    },
    /// Read the file again (another program changed it) and replace the document.
    Reload {
        id: DocId,
    },
}

pub enum Res {
    Opened {
        id: DocId,
        info: DocInfo,
    },
    OpenFailed {
        id: DocId,
        err: String,
        password: bool,
    },
    Tile {
        id: DocId,
        key: TileKey,
        img: ColorImage,
    },
    Thumb {
        id: DocId,
        page: u32,
        ver: u32,
        rot: u8,
        img: ColorImage,
    },
    Dropped {
        id: DocId,
        key: TileKey,
    },
    Text {
        id: DocId,
        page: u32,
        text: PageText,
    },
    Annot {
        id: DocId,
        page: u32,
        op: AnnotOp,
        result: Result<Option<usize>, String>,
    },
    Saved {
        id: DocId,
        path: PathBuf,
    },
    SaveFailed {
        id: DocId,
        err: String,
    },
    /// Another program changed the file, and it has stopped changing.
    FileChanged {
        id: DocId,
    },
    /// The file was read again; the old document is gone.
    Reloaded {
        id: DocId,
        info: DocInfo,
    },
    /// The new file didn't open (e.g. still being written); the old document stays.
    ReloadFailed {
        id: DocId,
        err: String,
    },
}

impl Res {
    pub fn id(&self) -> DocId {
        match self {
            Res::Opened { id, .. }
            | Res::OpenFailed { id, .. }
            | Res::Tile { id, .. }
            | Res::Thumb { id, .. }
            | Res::Dropped { id, .. }
            | Res::Text { id, .. }
            | Res::Annot { id, .. }
            | Res::Saved { id, .. }
            | Res::SaveFailed { id, .. }
            | Res::FileChanged { id }
            | Res::Reloaded { id, .. }
            | Res::ReloadFailed { id, .. } => *id,
        }
    }
}

/// Repaints every live window when a result is ready.
#[derive(Clone)]
pub struct Waker {
    pub ctx: egui::Context,
    pub viewports: Arc<Mutex<Vec<ViewportId>>>,
}

impl Waker {
    fn wake(&self) {
        for &v in self.viewports.lock().unwrap().iter() {
            self.ctx.request_repaint_of(v);
        }
    }
}

pub fn spawn(waker: Waker) -> (Sender<Cmd>, Receiver<Res>) {
    let (cmd_tx, cmd_rx) = unbounded();
    let (res_tx, res_rx) = unbounded();
    std::thread::Builder::new()
        .name("pdfium".into())
        .spawn(move || Worker::new(cmd_rx, res_tx, waker).run())
        .expect("spawn pdfium thread");
    (cmd_tx, res_rx)
}

/// The process's one PDFium: it can be bound only once per process (a second bind fails).
pub(crate) fn pdfium() -> Result<&'static Pdfium, String> {
    static PDFIUM: std::sync::OnceLock<Result<&'static Pdfium, String>> = std::sync::OnceLock::new();
    PDFIUM
        .get_or_init(|| bind_pdfium().map(|p| &*Box::leak(Box::new(p))))
        .clone()
}

fn bind_pdfium() -> Result<Pdfium, String> {
    let mut dirs: Vec<PathBuf> = vec![];
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
    {
        // Next to the exe first (Windows zip/installer), so a stray ../lib/pdfium.dll can't shadow it.
        dirs.push(exe_dir.clone());
        dirs.push(exe_dir.join("../Frameworks")); // macOS .app bundle
        dirs.push(exe_dir.join("../Resources"));
        dirs.push(exe_dir.join("../lib")); // Linux /usr/bin → /usr/lib/pastel layout
        dirs.push(exe_dir.join("../lib/pastel"));
        dirs.push(exe_dir.join("../lib/pastel-pdf")); // the .deb (package is "pastel-pdf")
        // The repo's pdfium/ only for a binary still inside this repo's target/ (cargo run):
        // a shipped exe must not look in the build machine's paths.
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
        if exe_dir.starts_with(repo.join("target")) {
            dirs.push(repo.join("pdfium/lib"));
            dirs.push(repo.join("pdfium/bin"));
        }
    }
    for d in &dirs {
        if let Ok(b) = Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(d)) {
            return Ok(Pdfium::new(b));
        }
    }
    Pdfium::bind_to_system_library()
        .map(Pdfium::new)
        .map_err(|e| format!("PDFium library not found (run build/fetch-pdfium.sh): {e}"))
}

struct Doc {
    pdf: PdfDocument<'static>,
    pages: Vec<PageInfo>,
    disk: Disk,
}

/// A file's modification time and size: both, so a rewrite within the same mtime tick still shows.
type Stamp = (SystemTime, u64);

fn stamp(p: &Path) -> Option<Stamp> {
    std::fs::metadata(p).ok().and_then(|m| Some((m.modified().ok()?, m.len())))
}

/// The file a document was read from. Save refuses to overwrite a newer file, and the watcher
/// reports a change once the file has stopped changing (LaTeX writes its PDF in pieces).
struct Disk {
    path: PathBuf,
    /// The file's stamp when it was read or last saved by us.
    stamp: Option<Stamp>,
    password: Option<String>,
    /// A new stamp, and when it was first seen: reported once it has held for `SETTLE`.
    seen: Option<(Stamp, Instant)>,
    /// The stamp already reported, so one change is reported once.
    reported: Option<Stamp>,
}

impl Disk {
    fn new(path: PathBuf, stamp: Option<Stamp>, password: Option<String>) -> Self {
        Self {
            path,
            stamp,
            password,
            seen: None,
            reported: None,
        }
    }

    /// Called every `WATCH_EVERY`: true when a settled change should be reported now.
    fn changed(&mut self, now: Option<Stamp>) -> bool {
        // A missing file (deleted before a rewrite) or our own last stamp: nothing to report.
        let Some(now) = now.filter(|&n| Some(n) != self.stamp && Some(n) != self.reported) else {
            self.seen = None;
            return false;
        };
        match self.seen {
            Some((s, at)) if s == now => {
                if at.elapsed() >= SETTLE {
                    self.seen = None;
                    self.reported = Some(now);
                    return true;
                }
            }
            _ => self.seen = Some((now, Instant::now())),
        }
        false
    }
}

/// How often open files are checked for changes by other programs.
const WATCH_EVERY: Duration = Duration::from_millis(300);
/// How long a changed file must stay unchanged before it is reloaded.
const SETTLE: Duration = Duration::from_millis(400);

struct Worker {
    rx: Receiver<Cmd>,
    tx: Sender<Res>,
    waker: Waker,
    pdfium: Result<&'static Pdfium, String>,
    docs: HashMap<DocId, Doc>,
    ctrl: VecDeque<Cmd>,
    tiles: Vec<(DocId, TileKey)>, // stack: newest first = what the user is looking at now
    thumbs: Vec<(DocId, u32, u32, u8)>,
    texts: VecDeque<(DocId, u32)>,
}

const MAX_QUEUED_TILES: usize = 96;

impl Worker {
    fn new(rx: Receiver<Cmd>, tx: Sender<Res>, waker: Waker) -> Self {
        // Leaked once: documents borrow PDFium for the life of the process.
        let pdfium = pdfium();
        Self {
            rx,
            tx,
            waker,
            pdfium,
            docs: HashMap::new(),
            ctrl: VecDeque::new(),
            tiles: vec![],
            thumbs: vec![],
            texts: VecDeque::new(),
        }
    }

    fn send(&self, r: Res) {
        let _ = self.tx.send(r);
    }

    fn idle(&self) -> bool {
        self.ctrl.is_empty() && self.tiles.is_empty() && self.thumbs.is_empty() && self.texts.is_empty()
    }

    fn run(mut self) {
        let mut watched = Instant::now();
        loop {
            if self.idle() {
                match self.rx.recv_timeout(WATCH_EVERY.saturating_sub(watched.elapsed())) {
                    Ok(c) => self.push(c),
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                    Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return,
                }
            }
            while let Ok(c) = self.rx.try_recv() {
                self.push(c);
            }
            let mut woke = false;
            if watched.elapsed() >= WATCH_EVERY {
                watched = Instant::now();
                woke = self.watch();
            }
            if !self.idle() {
                self.step();
                woke = true;
            }
            if woke {
                self.waker.wake();
            }
        }
    }

    /// Reports files another program changed. True if anything was reported.
    fn watch(&mut self) -> bool {
        let mut changed = vec![];
        for (&id, d) in self.docs.iter_mut() {
            if d.disk.changed(stamp(&d.disk.path)) {
                changed.push(id);
            }
        }
        for &id in &changed {
            self.send(Res::FileChanged { id });
        }
        !changed.is_empty()
    }

    fn push(&mut self, c: Cmd) {
        match c {
            Cmd::Tile { id, key } => {
                self.tiles.push((id, key));
                if self.tiles.len() > MAX_QUEUED_TILES {
                    let (id, key) = self.tiles.remove(0);
                    self.send(Res::Dropped { id, key });
                }
            }
            Cmd::Thumb { id, page, ver, rot } => self.thumbs.push((id, page, ver, rot)),
            Cmd::Text { id, page } => self.texts.push_back((id, page)),
            Cmd::Close { id } => {
                // Drop queued rendering now, but close in order so a pending Save still runs first.
                self.tiles.retain(|t| t.0 != id);
                self.thumbs.retain(|t| t.0 != id);
                self.texts.retain(|t| t.0 != id);
                self.ctrl.push_back(Cmd::Close { id });
            }
            other => self.ctrl.push_back(other),
        }
    }

    fn step(&mut self) {
        if let Some(c) = self.ctrl.pop_front() {
            match c {
                Cmd::Open { id, path, password } => self.open(id, &path, password),
                Cmd::Reload { id } => self.reload(id),
                Cmd::Annot { id, page, op } => {
                    let result = match self.docs.get(&id) {
                        Some(d) => apply_annot(d, page, &op).map_err(|e| e.to_string()),
                        None => Err("document closed".into()),
                    };
                    self.send(Res::Annot {
                        id,
                        page,
                        op,
                        result,
                    });
                }
                Cmd::Save { id, path } => {
                    let r = match self.docs.get_mut(&id) {
                        Some(d) if d.disk.path == path && d.disk.stamp.is_some() && stamp(&path).is_some_and(|m| Some(m) != d.disk.stamp) => {
                            Err("another program changed the file since it was opened (use Save As)".into())
                        }
                        Some(d) => d
                            .pdf
                            .save_to_bytes()
                            .map_err(|e| e.to_string())
                            .and_then(|b| atomic_write(&path, &b).map_err(|e| e.to_string()))
                            .map(|()| d.disk = Disk::new(path.clone(), stamp(&path), d.disk.password.take())),
                        None => Err("document closed".into()),
                    };
                    self.send(match r {
                        Ok(()) => Res::Saved { id, path },
                        Err(err) => Res::SaveFailed { id, err },
                    });
                }
                Cmd::Close { id } => {
                    self.docs.remove(&id);
                }
                _ => {}
            }
        } else if let Some((id, key)) = self.tiles.pop() {
            // Batch every queued tile of the same page so the page is loaded once.
            let mut batch = vec![key];
            self.tiles.retain(|&(i, k)| {
                let same = i == id && k.page == key.page;
                if same {
                    batch.push(k);
                }
                !same
            });
            let Some(doc) = self.docs.get(&id) else {
                return;
            };
            let page = doc.pdf.pages().get(key.page as PdfPageIndex);
            for k in batch {
                let img = page
                    .as_ref()
                    .ok()
                    .and_then(|p| render_tile(p, &doc.pages[k.page as usize], &k).ok());
                self.send(match img {
                    Some(img) => Res::Tile { id, key: k, img },
                    None => Res::Dropped { id, key: k },
                });
            }
        } else if let Some((id, page, ver, rot)) = self.thumbs.pop() {
            let Some(doc) = self.docs.get(&id) else {
                return;
            };
            if let Some(img) = doc
                .pdf
                .pages()
                .get(page as PdfPageIndex)
                .ok()
                .and_then(|p| render_thumb(&p, &doc.pages[page as usize], rot).ok())
            {
                self.send(Res::Thumb {
                    id,
                    page,
                    ver,
                    rot,
                    img,
                });
            }
        } else if let Some((id, page)) = self.texts.pop_front() {
            let Some(doc) = self.docs.get(&id) else {
                return;
            };
            let text = doc
                .pdf
                .pages()
                .get(page as PdfPageIndex)
                .map(|p| extract_text(&p, &doc.pages[page as usize]))
                .unwrap_or_default();
            self.send(Res::Text { id, page, text });
        }
    }

    fn open(&mut self, id: DocId, path: &Path, password: Option<String>) {
        let pdfium = match &self.pdfium {
            Ok(p) => *p,
            Err(e) => {
                return self.send(Res::OpenFailed {
                    id,
                    err: e.clone(),
                    password: false,
                });
            }
        };
        let stamp = stamp(path);
        // Read into memory: the file is not held open, so saving over it works on every OS.
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) => {
                return self.send(Res::OpenFailed {
                    id,
                    err: e.to_string(),
                    password: false,
                });
            }
        };
        match pdfium.load_pdf_from_byte_vec(bytes, password.as_deref()) {
            Ok(pdf) => {
                let pages: Vec<PageInfo> = pdf.pages().iter().map(|p| page_info(&p)).collect();
                let mut outline = vec![];
                walk_outline(pdf.bookmarks().root(), 0, &mut outline);
                self.send(Res::Opened {
                    id,
                    info: DocInfo {
                        pages: pages.clone(),
                        outline,
                    },
                });
                let disk = Disk::new(path.to_path_buf(), stamp, password);
                self.docs.insert(id, Doc { pdf, pages, disk });
            }
            Err(PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError)) => {
                self.send(Res::OpenFailed {
                    id,
                    err: "This PDF is password protected.".into(),
                    password: true,
                })
            }
            Err(e) => self.send(Res::OpenFailed {
                id,
                err: open_error(e),
                password: false,
            }),
        }
    }

    /// Replaces a document with the file's current contents. On failure (a half-written or
    /// deleted file) the old document stays, and the next change is reported again.
    fn reload(&mut self, id: DocId) {
        let (Ok(pdfium), Some(d)) = (&self.pdfium, self.docs.get_mut(&id)) else {
            return;
        };
        let stamp = stamp(&d.disk.path);
        let loaded = std::fs::read(&d.disk.path)
            .map_err(|e| e.to_string())
            .and_then(|b| {
                pdfium
                    .load_pdf_from_byte_vec(b, d.disk.password.as_deref())
                    .map_err(open_error)
            });
        match loaded {
            Ok(pdf) => {
                let pages: Vec<PageInfo> = pdf.pages().iter().map(|p| page_info(&p)).collect();
                let mut outline = vec![];
                walk_outline(pdf.bookmarks().root(), 0, &mut outline);
                d.pdf = pdf;
                d.pages = pages.clone();
                d.disk.stamp = stamp;
                d.disk.seen = None;
                // Queued work was asked of the old document.
                self.tiles.retain(|t| t.0 != id);
                self.thumbs.retain(|t| t.0 != id);
                self.texts.retain(|t| t.0 != id);
                self.send(Res::Reloaded {
                    id,
                    info: DocInfo { pages, outline },
                });
            }
            Err(err) => self.send(Res::ReloadFailed { id, err }),
        }
    }
}

fn open_error(e: PdfiumError) -> String {
    match e {
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::FormatError) => {
            "This file isn't a PDF, or it is damaged.".into()
        }
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::FileError) => {
            "This file couldn't be read.".into()
        }
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::SecurityError) => {
            "This PDF uses an encryption Pastel can't open.".into()
        }
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => {
            "This PDF now needs a different password.".into()
        }
        e => format!("Couldn't open this PDF ({e})."),
    }
}

fn page_info(p: &PdfPage) -> PageInfo {
    let (w, h) = (p.width().value, p.height().value);
    // Ask PDFium for its page→device mapping (handles /Rotate and odd media boxes) at 100x scale.
    const S: f32 = 100.0;
    let cfg = PdfRenderConfig::new().scale_page_by_factor(S);
    let dev = |x: f32, y: f32| {
        p.points_to_pixels(PdfPoints::new(x), PdfPoints::new(y), &cfg)
            .ok()
    };
    let mb = p
        .boundaries()
        .media()
        .map(|b| b.bounds)
        .unwrap_or(PdfRect::new_from_values(0.0, 0.0, h, w));
    let (x0, y0) = (mb.left().value, mb.bottom().value);
    let m = match (dev(x0, y0), dev(x0 + 100.0, y0), dev(x0, y0 + 100.0)) {
        (Some(o), Some(px), Some(py)) => {
            let k = 100.0 * S;
            let (a, b) = ((px.0 - o.0) as f32 / k, (px.1 - o.1) as f32 / k);
            let (c, d) = ((py.0 - o.0) as f32 / k, (py.1 - o.1) as f32 / k);
            let (e, f) = (
                o.0 as f32 / S - a * x0 - c * y0,
                o.1 as f32 / S - b * x0 - d * y0,
            );
            [a, b, c, d, e, f]
        }
        _ => [1.0, 0.0, 0.0, -1.0, 0.0, h],
    };
    PageInfo { w, h, m }
}

fn walk_outline(mut cur: Option<PdfBookmark>, depth: u8, out: &mut Vec<OutlineItem>) {
    while let Some(b) = cur {
        if out.len() >= 5000 || depth > 16 {
            return; // malformed (cyclic) outlines exist in the wild
        }
        let page = b
            .destination()
            .and_then(|d| d.page_index().ok())
            .or_else(|| {
                b.action().and_then(|a| {
                    a.as_local_destination_action()
                        .and_then(|l| l.destination().ok())
                        .and_then(|d| d.page_index().ok())
                })
            })
            .map(|i| i as u32);
        out.push(OutlineItem {
            title: b.title().unwrap_or_default().trim().to_string(),
            depth,
            page,
        });
        walk_outline(b.first_child(), depth + 1, out);
        cur = b.next_sibling();
    }
}

fn rotation(rot: u8) -> PdfPageRenderRotation {
    match rot % 4 {
        1 => PdfPageRenderRotation::Degrees90,
        2 => PdfPageRenderRotation::Degrees180,
        3 => PdfPageRenderRotation::Degrees270,
        _ => PdfPageRenderRotation::None,
    }
}

pub fn rotated_size(info: &PageInfo, rot: u8) -> (f32, f32) {
    if rot % 2 == 1 {
        (info.h, info.w)
    } else {
        (info.w, info.h)
    }
}

/// Size of the whole page in device pixels at bucket `q`.
pub fn page_px(info: &PageInfo, rot: u8, q: i32) -> (u32, u32) {
    let (w, h) = rotated_size(info, rot);
    let s = bucket_scale(q);
    (
        ((w * s).round() as u32).max(1),
        ((h * s).round() as u32).max(1),
    )
}

fn render_tile(page: &PdfPage, info: &PageInfo, key: &TileKey) -> Result<ColorImage, PdfiumError> {
    let (pw, ph) = page_px(info, key.rot, key.q);
    let (x0, y0) = (key.tx * TILE, key.ty * TILE);
    if x0 >= pw || y0 >= ph {
        return Err(PdfiumError::ImageSizeOutOfBounds);
    }
    let (w, h) = (TILE.min(pw - x0), TILE.min(ph - y0));
    let mut cfg = PdfRenderConfig::new()
        .scale_page_by_factor(bucket_scale(key.q))
        .set_origin(-(x0 as Pixels), -(y0 as Pixels));
    if key.rot % 4 != 0 {
        cfg = cfg.rotate(rotation(key.rot), true);
    }
    let mut bmp = PdfBitmap::empty(w as Pixels, h as Pixels, PdfBitmapFormat::BGRA)?;
    page.render_into_bitmap_with_config(&mut bmp, &cfg)?;
    Ok(ColorImage::from_rgba_unmultiplied(
        [w as usize, h as usize],
        &bmp.as_rgba_bytes(),
    ))
}

pub const THUMB_W: f32 = 180.0;

fn render_thumb(page: &PdfPage, info: &PageInfo, rot: u8) -> Result<ColorImage, PdfiumError> {
    let (w, h) = rotated_size(info, rot);
    // Cap the height too: a 1:50 page would become a 180 x 9000 texture, over wgpu's 8192 limit (panic).
    let mut cfg = PdfRenderConfig::new().scale_page_by_factor((THUMB_W / w).min(4.0 * THUMB_W / h));
    if rot % 4 != 0 {
        cfg = cfg.rotate(rotation(rot), true);
    }
    let bmp = page.render_with_config(&cfg)?;
    Ok(ColorImage::from_rgba_unmultiplied(
        [bmp.width() as usize, bmp.height() as usize],
        &bmp.as_rgba_bytes(),
    ))
}

fn extract_text(page: &PdfPage, info: &PageInfo) -> PageText {
    let mut out = PageText::default();
    if let Ok(text) = page.text() {
        for ch in text.chars().iter() {
            out.chars.push(ch.unicode_char().unwrap_or('\u{FFFD}'));
            out.boxes.push(
                ch.loose_bounds()
                    .map(|r| info.rect_to_display(&r))
                    .unwrap_or(Rect::NOTHING),
            );
        }
    }
    for link in page.links().iter() {
        let Ok(r) = link.rect() else { continue };
        let target = link
            .action()
            .and_then(|a| {
                a.as_uri_action()
                    .and_then(|u| u.uri().ok())
                    .map(Link::Uri)
                    .or_else(|| {
                        a.as_local_destination_action()
                            .and_then(|l| l.destination().ok())
                            .and_then(|d| d.page_index().ok())
                            .map(|i| Link::Page(i as u32))
                    })
            })
            .or_else(|| {
                // A bare /Dest only: a GoToR action's destination is a page of another file.
                link.action()
                    .is_none()
                    .then(|| link.destination())
                    .flatten()
                    .and_then(|d| d.page_index().ok())
                    .map(|i| Link::Page(i as u32))
            });
        if let Some(t) = target {
            out.links.push((info.rect_to_display(&r), t));
        }
    }
    out
}

fn pdf_color(c: Color32, alpha: u8) -> PdfColor {
    PdfColor::new(c.r(), c.g(), c.b(), alpha)
}

/// Returns the affected annotation index for `Erase`.
fn apply_annot(doc: &Doc, page_idx: u32, op: &AnnotOp) -> Result<Option<usize>, PdfiumError> {
    let info = &doc.pages[page_idx as usize];
    let mut page = doc.pdf.pages().get(page_idx as PdfPageIndex)?;
    // Annotation edits live in the document; never rewrite the page's content stream.
    page.set_content_regeneration_strategy(PdfPageContentRegenerationStrategy::Manual);
    let annots = page.annotations_mut();
    match op {
        AnnotOp::Highlight { rects, color } => {
            let mut a = annots.create_highlight_annotation()?;
            a.set_stroke_color(pdf_color(*color, 255))?;
            a.set_fill_color(pdf_color(*color, 255))?;
            let mut bounds = Rect::NOTHING;
            for r in rects {
                bounds = bounds.union(*r);
                // Viewers expect QuadPoints as TL, TR, BL, BR (PdfQuadPoints::from_rect is counter-clockwise).
                let q = info.rect_to_page(*r);
                let (l, b, rt, t) = (
                    q.left().value,
                    q.bottom().value,
                    q.right().value,
                    q.top().value,
                );
                a.attachment_points_mut().create_attachment_point_at_end(
                    PdfQuadPoints::new_from_values(l, t, rt, t, l, b, rt, b),
                )?;
            }
            a.set_bounds(info.rect_to_page(bounds))?;
            Ok(None)
        }
        AnnotOp::Ink {
            strokes,
            color,
            width,
        } => {
            let mut a = annots.create_ink_annotation()?;
            // Bounds first: PDFium sizes the appearance stream when objects are appended.
            let mut bounds = Rect::NOTHING;
            for p in strokes.iter().flatten() {
                bounds = bounds.union(Rect::from_center_size(*p, egui::vec2(*width, *width)));
            }
            a.set_bounds(info.rect_to_page(bounds.expand(*width)))?;
            for s in strokes.iter().filter(|s| !s.is_empty()) {
                let (x, y) = info.to_page(s[0]);
                let mut path = PdfPagePathObject::new(
                    &doc.pdf,
                    PdfPoints::new(x),
                    PdfPoints::new(y),
                    Some({
                        // Color32 is premultiplied; PDF wants straight alpha (the marker is translucent).
                        let [r, g, b, a] = color.to_srgba_unmultiplied();
                        PdfColor::new(r, g, b, a)
                    }),
                    Some(PdfPoints::new(*width)),
                    None,
                )?;
                for p in &s[1..] {
                    let (x, y) = info.to_page(*p);
                    path.line_to(PdfPoints::new(x), PdfPoints::new(y))?;
                }
                if s.len() == 1 {
                    path.line_to(PdfPoints::new(x + 0.1), PdfPoints::new(y))?; // a dot
                }
                a.objects_mut().add_path_object(path)?;
            }
            // No a.set_stroke_color() here: pdfium-render 0.9.6 forwards it to the annotation's
            // path objects through handles PDFium no longer owns (segfault). Paths carry the color.
            Ok(None)
        }
        AnnotOp::Note { at, text } => {
            let mut a = annots.create_text_annotation(text)?;
            a.set_bounds(info.rect_to_page(Rect::from_min_size(*at, egui::vec2(20.0, 20.0))))?;
            a.set_fill_color(pdf_color(Color32::from_rgb(0xFF, 0xE9, 0x8A), 255))?;
            a.set_stroke_color(pdf_color(Color32::from_rgb(0xFF, 0xE9, 0x8A), 255))?;
            Ok(None)
        }
        AnnotOp::Erase { at } => {
            let (x, y) = info.to_page(*at);
            let n = annots.len();
            for i in (0..n).rev() {
                let mut a = annots.get(i)?;
                let erasable = matches!(
                    a.annotation_type(),
                    PdfPageAnnotationType::Highlight
                        | PdfPageAnnotationType::Ink
                        | PdfPageAnnotationType::Text
                        | PdfPageAnnotationType::FreeText
                        | PdfPageAnnotationType::Square
                        | PdfPageAnnotationType::Circle
                        | PdfPageAnnotationType::Underline
                        | PdfPageAnnotationType::Strikeout
                        | PdfPageAnnotationType::Squiggly
                        | PdfPageAnnotationType::Stamp
                );
                if erasable && !a.is_hidden() {
                    let b = a.bounds()?;
                    if x >= b.left().value
                        && x <= b.right().value
                        && y >= b.bottom().value
                        && y <= b.top().value
                    {
                        a.set_is_hidden(true)?;
                        return Ok(Some(i));
                    }
                }
            }
            Ok(None)
        }
        AnnotOp::SetHidden { index, hidden } => {
            annots.get(*index)?.set_is_hidden(*hidden)?;
            Ok(Some(*index))
        }
        AnnotOp::DeleteLast => {
            let last = annots.last()?;
            annots.delete_annotation(last)?;
            Ok(None)
        }
    }
}

/// Write to a temp file in the same directory, fsync, then rename over the target:
/// a crash mid-save can never leave a half-written PDF.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind, Write};
    // Save through a symlink to its target instead of replacing the link with a copy.
    let real = std::fs::canonicalize(path).ok();
    let path = real.as_deref().unwrap_or(path);
    let meta = std::fs::metadata(path).ok();
    if meta.as_ref().is_some_and(|m| m.permissions().readonly()) {
        return Err(Error::new(ErrorKind::PermissionDenied, "the file is read-only"));
    }
    // create_new = O_EXCL: never follows a planted symlink or reuses someone else's file.
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut n = 0;
    let (tmp, mut f) = loop {
        let tmp = path.with_file_name(format!(".{name}.{}-{n}.pastel-tmp", std::process::id()));
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        match o.open(&tmp) {
            Ok(f) => break (tmp, f),
            Err(e) if e.kind() == ErrorKind::AlreadyExists && n < 20 => n += 1,
            Err(e) => return Err(e),
        }
    };
    let r = meta // keep the original's mode (a 0600 file stays private)
        .map_or(Ok(()), |m| f.set_permissions(m.permissions()))
        .and_then(|_| f.write_all(bytes))
        .and_then(|_| f.sync_all());
    drop(f); // closed before the rename: Windows can't rename an open file
    let r = r.and_then(|_| std::fs::rename(&tmp, path));
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A review copy (tests/corpus/latex_review.tex: `lineno` numbers in the gutter under a
    /// full-width abstract): the numbers are left out, paragraphs rejoin, and a table's own
    /// numbered rows keep their numbers and line breaks.
    #[test]
    fn copy_from_a_review_copy() {
        let Ok(pdfium) = pdfium() else {
            return eprintln!("skipped: PDFium not available");
        };
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/latex_review.pdf");
        let pdf = pdfium.load_pdf_from_byte_vec(std::fs::read(path).unwrap(), None).unwrap();
        let page = pdf.pages().get(0).unwrap();
        let t = extract_text(&page, &page_info(&page));
        let sel = crate::copytext::PageSel { chars: &t.chars, boxes: &t.boxes, from: 0, to: t.chars.len() - 1 };
        let text = crate::copytext::copy_text(&[sel]).replace("\r\n", "\n");
        for n in 1..=23 {
            assert!(!text.contains(&format!("{n:03}")), "line number {n:03} left in:\n{text}");
        }
        for whole in [
            "1 Introduction\nLow-rank adaptation is the common way to teach a multimodal model something new.",
            "Retraining with replay is the usual remedy, but it needs labelled data of the old skill before training starts.\nOur contribution",
            "Our contribution is a repair that works after training. It is one linear solve per layer,",
            "the characteristically uncharacteristic phenomenon persists across heterogeneous configurations.\n1 Alpha 0.91\n2 Beta 0.88\n3 Gamma 0.79\n4 Delta 0.70\n5 Epsilon 0.61\nAfter the table",
            "so that joining can be checked below the table too.",
        ] {
            assert!(text.contains(whole), "missing {whole:?} in:\n{text}");
        }
    }

    /// Copying a whole LaTeX page (tests/corpus/latex_twocol.tex, built with pdflatex): words
    /// hyphenated at line ends come back whole, a paragraph is one line, and nothing invisible
    /// is left inside the words.
    #[test]
    fn copy_from_a_latex_page() {
        let Ok(pdfium) = pdfium() else {
            return eprintln!("skipped: PDFium not available");
        };
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/latex_twocol.pdf");
        let pdf = pdfium.load_pdf_from_byte_vec(std::fs::read(path).unwrap(), None).unwrap();
        let page = pdf.pages().get(0).unwrap();
        let t = extract_text(&page, &page_info(&page));
        let sel = crate::copytext::PageSel { chars: &t.chars, boxes: &t.boxes, from: 0, to: t.chars.len() - 1 };
        let text = crate::copytext::copy_text(&[sel]).replace("\r\n", "\n");
        assert!(!text.chars().any(|c| c.is_control() && c != '\n'), "control characters: {text:?}");
        for whole in [
            "1 Introduction\nThe efficient final configuration of affine flows offers significant benefits for first-order classification.",
            "We find that the officially fluffy baseline suffers from insufficiently calibrated representations, particularly in multilingual1 settings.",
            "Our contribution is threefold: (i) a differentiable reparameterization;",
            "across seventeen benchmarks; and (iii) state-of-the-art results whose improvements are statistically significant",
            "Internationalization and counterrevolutionary misunderstandings notwithstanding, the characteristically uncharacteristic phenomenon persists across heterogeneous configurations.",
        ] {
            assert!(text.contains(whole), "missing {whole:?} in:\n{text}");
        }
    }

    /// LaTeX rewriting the open PDF: a half-written file is reported but never swapped in, the
    /// finished file replaces the document (and renders), and our own Save is not reported.
    #[test]
    fn reloads_a_file_another_program_rewrote() {
        if pdfium().is_err() {
            return eprintln!("skipped: PDFium not available");
        }
        let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
        let dir = std::env::temp_dir().join(format!("pastel-reload-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("main.pdf");
        std::fs::copy(corpus.join("tall_skinny.pdf"), &path).unwrap();

        let waker = Waker {
            ctx: egui::Context::default(),
            viewports: Arc::new(Mutex::new(vec![])),
        };
        let (tx, rx) = spawn(waker);
        let next = || rx.recv_timeout(Duration::from_secs(10)).expect("worker answered");
        tx.send(Cmd::Open { id: 1, path: path.clone(), password: None }).unwrap();
        let info = match next() {
            Res::Opened { info, .. } => info,
            Res::OpenFailed { err, .. } => panic!("not opened: {err}"),
            _ => panic!("not opened"),
        };
        let before = info.pages.len();

        std::fs::write(&path, b"%PDF-1.").unwrap(); // LaTeX mid-write
        assert!(matches!(next(), Res::FileChanged { id: 1 }));
        tx.send(Cmd::Reload { id: 1 }).unwrap();
        assert!(matches!(next(), Res::ReloadFailed { id: 1, .. }));

        std::fs::copy(corpus.join("mixed_sizes_rotate.pdf"), &path).unwrap();
        assert!(matches!(next(), Res::FileChanged { id: 1 }));
        tx.send(Cmd::Reload { id: 1 }).unwrap();
        let Res::Reloaded { info, .. } = next() else { panic!("not reloaded") };
        assert_ne!(info.pages.len(), before);
        let key = TileKey { page: 0, q: 0, rot: 0, tx: 0, ty: 0, ver: 1 };
        tx.send(Cmd::Tile { id: 1, key }).unwrap();
        assert!(matches!(next(), Res::Tile { id: 1, .. }));

        tx.send(Cmd::Save { id: 1, path: path.clone() }).unwrap();
        assert!(matches!(next(), Res::Saved { id: 1, .. }));
        assert!(rx.recv_timeout(SETTLE + WATCH_EVERY * 3).is_err(), "our own save was reported");

        drop(tx);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every file in tests/corpus (broken, encrypted, huge, tiny, rotated, multilingual, cyclic
    /// outlines, zero pages...) must open or fail cleanly, render, give text, take annotations and
    /// keep them through save + reopen. CI runs this on Linux, Windows and macOS.
    #[test]
    fn corpus_survives_everything() {
        let Ok(pdfium) = pdfium() else {
            return eprintln!("skipped: PDFium not available");
        };
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
        let mut opened = 0;
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "pdf") {
                continue;
            }
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let pw = name.starts_with("pw_user").then_some("user123");
            let Ok(pdf) = pdfium.load_pdf_from_byte_vec(std::fs::read(&path).unwrap(), pw) else {
                continue; // a clean refusal is the right outcome for broken files
            };
            opened += 1;
            let pages: Vec<PageInfo> = pdf.pages().iter().map(|p| page_info(&p)).collect();
            let mut outline = vec![];
            walk_outline(pdf.bookmarks().root(), 0, &mut outline);
            for (i, page) in pdf.pages().iter().enumerate().take(12) {
                for rot in 0..4 {
                    if let Ok(t) = render_thumb(&page, &pages[i], rot) {
                        assert!(t.size[0] <= 8192 && t.size[1] <= 8192, "{name}: thumbnail {:?} over the GPU limit", t.size);
                    }
                }
                for q in [-6, -2, 0, 3] {
                    let key = TileKey { page: i as u32, q, rot: 0, tx: 0, ty: 0, ver: 0 };
                    let _ = render_tile(&page, &pages[i], &key);
                }
                // Copying the whole page must work on every file too (never a panic).
                let t = extract_text(&page, &pages[i]);
                let to = t.chars.len().saturating_sub(1);
                let _ = crate::copytext::copy_text(&[crate::copytext::PageSel { chars: &t.chars, boxes: &t.boxes, from: 0, to }]);
            }
            let doc = Doc { pdf, pages, disk: Disk::new(path.clone(), None, None) };
            if doc.pages.is_empty() {
                continue;
            }
            let before = doc.pdf.pages().get(0).unwrap().annotations().len();
            let ops = [
                AnnotOp::Highlight { rects: vec![Rect::from_min_size(pos2(20.0, 20.0), egui::vec2(60.0, 10.0))], color: Color32::YELLOW },
                AnnotOp::Ink { strokes: vec![vec![pos2(20.0, 40.0), pos2(60.0, 50.0)]], color: Color32::BLUE, width: 2.0 },
                AnnotOp::Note { at: pos2(30.0, 30.0), text: "corpus".into() },
            ];
            for op in &ops {
                apply_annot(&doc, 0, op).unwrap_or_else(|e| panic!("{name}: annotate: {e}"));
            }
            let saved = doc.pdf.save_to_bytes().unwrap_or_else(|e| panic!("{name}: save: {e}"));
            let again = pdfium.load_pdf_from_byte_vec(saved, pw).unwrap_or_else(|e| panic!("{name}: reopen: {e}"));
            let after = again.pages().get(0).unwrap().annotations().len();
            assert!(after >= before + 3, "{name}: annotations lost on save ({before} -> {after})");
        }
        assert!(opened >= 20, "only {opened} corpus files opened");
    }

    /// The highlighter's freehand marker is translucent ink: text must show through it.
    #[test]
    fn marker_ink_is_translucent() {
        let Ok(pdfium) = pdfium() else {
            return eprintln!("skipped: PDFium not available");
        };
        let mut pdf = pdfium.create_new_pdf().unwrap();
        pdf.pages_mut().create_page_at_end(PdfPagePaperSize::a4()).unwrap();
        let pages: Vec<PageInfo> = pdf.pages().iter().map(|p| page_info(&p)).collect();
        let doc = Doc { pdf, pages, disk: Disk::new(PathBuf::new(), None, None) };
        let butter = crate::theme::HL[0].1; // #FFE98A: opaque blue channel 138
        let marker = Color32::from_rgba_unmultiplied(butter.r(), butter.g(), butter.b(), 110);
        let op = AnnotOp::Ink { strokes: vec![vec![pos2(100.0, 200.0), pos2(240.0, 200.0)]], color: marker, width: 14.0 };
        apply_annot(&doc, 0, &op).unwrap();
        let page = doc.pdf.pages().get(0).unwrap();
        let key = TileKey { page: 0, q: 2, rot: 0, tx: 0, ty: 0, ver: 1 };
        let img = render_tile(&page, &doc.pages[0], &key).unwrap(); // 2 px/pt
        let c = img.pixels[400 * img.width() + 340]; // display (170, 200), the stroke's middle
        assert!(c.b() > 175 && c.b() < 235 && c.r() > 240, "marker should be a light tint over white, got {c:?}");
    }

    #[cfg(unix)]
    #[test]
    fn atomic_write_keeps_mode_and_refuses_read_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("pastel-aw-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("private.pdf");
        std::fs::write(&f, b"old").unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600)).unwrap();
        atomic_write(&f, b"new").unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"new");
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o444)).unwrap();
        assert!(atomic_write(&f, b"x").is_err());
        assert_eq!(std::fs::read(&f).unwrap(), b"new");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no temp file left behind");
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Opens a real PDF through PDFium, adds a highlight, ink and a note, hides/unhides,
    /// deletes, and saves — the whole annotation path without a UI.
    #[test]
    fn annotate_and_save() {
        let Ok(pdfium) = pdfium() else {
            return eprintln!("skipped: PDFium not available");
        };
        let src = Path::new("/usr/share/doc/asymptote/CAD.pdf");
        let Ok(bytes) = std::fs::read(src) else {
            return eprintln!("skipped: sample PDF missing");
        };
        let pdf = pdfium.load_pdf_from_byte_vec(bytes, None).unwrap();
        let pages: Vec<PageInfo> = pdf.pages().iter().map(|p| page_info(&p)).collect();
        let doc = Doc { pdf, pages, disk: Disk::new(PathBuf::new(), None, None) };
        let hl = AnnotOp::Highlight {
            rects: vec![Rect::from_min_size(
                pos2(100.0, 100.0),
                egui::vec2(120.0, 14.0),
            )],
            color: Color32::YELLOW,
        };
        let ink = AnnotOp::Ink {
            strokes: vec![vec![
                pos2(100.0, 200.0),
                pos2(150.0, 210.0),
                pos2(200.0, 205.0),
            ]],
            color: Color32::BLUE,
            width: 2.0,
        };
        let note = AnnotOp::Note {
            at: pos2(300.0, 300.0),
            text: "hello".into(),
        };
        for op in [&hl, &ink, &note] {
            apply_annot(&doc, 0, op).unwrap();
        }
        assert_eq!(
            apply_annot(
                &doc,
                0,
                &AnnotOp::Erase {
                    at: pos2(150.0, 106.0)
                }
            )
            .unwrap(),
            Some(0)
        );
        apply_annot(
            &doc,
            0,
            &AnnotOp::SetHidden {
                index: 0,
                hidden: false,
            },
        )
        .unwrap();
        apply_annot(&doc, 0, &AnnotOp::DeleteLast).unwrap();
        // The annotations must actually render: yellow under the highlight, blue along the ink.
        {
            let page = doc.pdf.pages().get(0).unwrap();
            let img = render_tile(
                &page,
                &doc.pages[0],
                &TileKey {
                    page: 0,
                    q: 2,
                    rot: 0,
                    tx: 0,
                    ty: 0,
                    ver: 1,
                },
            )
            .unwrap(); // 2 px/pt
            let px = |x: usize, y: usize| img.pixels[y * img.width() + x];
            let hl = px(320, 214); // display (160,107)
            assert!(
                hl.r() > 200 && hl.g() > 200 && hl.b() < 120,
                "highlight not rendered: {hl:?}"
            );
            let ink = (396..424)
                .map(|y| px(250, y))
                .find(|c| c.b() > 150 && c.r() < 120); // display x=125 near y≈206
            assert!(ink.is_some(), "ink not rendered");
        }
        let out = doc.pdf.save_to_bytes().unwrap();
        let s = String::from_utf8_lossy(&out);
        assert!(s.contains("/Highlight") && s.contains("/Ink"));
        // tile rendering of an annotated page
        let page = doc.pdf.pages().get(0).unwrap();
        let img = render_tile(
            &page,
            &doc.pages[0],
            &TileKey {
                page: 0,
                q: 2,
                rot: 1,
                tx: 0,
                ty: 0,
                ver: 1,
            },
        )
        .unwrap();
        assert!(img.width() > 0);
    }
}
