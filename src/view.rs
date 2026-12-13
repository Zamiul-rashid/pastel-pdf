//! One open document in a tab: layout, tiled rendering, scroll/zoom physics, selection,
//! find, and annotation tools.

use crate::doc::{
    self, AnnotOp, Cmd, DocId, Link, OutlineItem, PageInfo, PageText, Res, TILE, TileKey,
};
use crate::search;
use crate::theme::{self, Pal};
use crossbeam_channel::Sender;
use egui::{
    Align2, Area, Color32, Context, CursorIcon, Event, FontId, Frame, Key, Modifiers,
    MouseWheelSource, Order, PointerButton, Pos2, Rect, Sense, Stroke, TextEdit, TextureHandle,
    TextureOptions, TouchPhase, Ui, Vec2, pos2, vec2,
};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;

static BENCH: std::sync::LazyLock<bool> =
    std::sync::LazyLock::new(|| std::env::var_os("PASTEL_BENCH").is_some());

/// Layout units: 1 PDF point = 4/3 screen points at 100% zoom (real size at 96 dpi).
pub const PX_PER_PT: f32 = 4.0 / 3.0;
const GAP: f32 = 14.0;
const MARGIN: f32 = 24.0;
const IDLE_TILE_BUDGET: usize = 8 << 20;

/// User preferences the canvas needs each frame.
#[derive(Clone, Copy)]
pub struct Prefs {
    pub scroll_speed: f32,
    pub smooth: bool,
    pub cache_bytes: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tool {
    #[default]
    Select,
    Highlight,
    Pen,
    Eraser,
    Note,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    Width,
    Page,
}

pub enum Load {
    Loading,
    Failed(String),
    Password { input: String, wrong: bool },
    Ready,
}

struct Tile {
    tex: TextureHandle,
    used: u64,
    bytes: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Caret {
    page: u32,
    idx: usize,
}

#[derive(Default)]
pub struct Find {
    pub open: bool,
    pub query: String,
    pub fuzzy: bool,
    hits: Vec<FHit>,
    cur: usize,
    dirty_at: Option<f64>,
    pat: Vec<char>,
    k: u32,
    focus: bool,
}

#[derive(Clone, Copy)]
struct FHit {
    page: u32,
    a: usize, // source char range, inclusive
    b: usize,
    dist: u32,
}

enum Undo {
    Add { page: u32, op: AnnotOp },
    Hide { page: u32, index: usize },
}

/// Why the reload bar is up.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ReloadAsk {
    /// Another program changed the file, and this tab has unsaved work (or auto-reload is off).
    Changed,
    /// F5 with unsaved work.
    Manual,
}

struct Overlay {
    page: u32,
    pts: Vec<Pos2>,
    color: Color32,
    width: f32,
    min_ver: u32,
}

pub struct Tab {
    pub id: DocId,
    pub path: PathBuf,
    pub title: String,
    pub load: Load,
    pages: Vec<PageInfo>,
    pub outline: Vec<OutlineItem>,
    ver: Vec<u32>,
    pub rot: u8,
    pub two_page: bool,
    pub zoom: f32,
    pub fit: Option<Fit>,
    scroll: Vec2,
    target: Option<Vec2>,
    momentum: Vec2,
    velocity: Vec2,
    render_q: i32,
    zoom_changed_at: f64,
    layout: Vec<Rect>,
    layout_key: (u8, bool, usize),
    content: Vec2,
    keep_page: Option<u32>,
    tiles: BTreeMap<TileKey, Tile>,
    tile_bytes: usize,
    pending: HashSet<TileKey>,
    frame: u64,
    thumbs: HashMap<u32, (u32, u8, TextureHandle)>,
    thumb_pending: HashSet<(u32, u32, u8)>,
    text: HashMap<u32, PageText>,
    norm: HashMap<u32, search::Normalized>,
    text_pending: HashSet<u32>,
    sel: Option<(Caret, Caret)>,
    selecting: bool,
    sel_popup: bool,
    pub find: Find,
    pub tool: Tool,
    pub hl_color: usize,
    /// Highlighter snaps to text (default); off = a freehand marker that also works on scans.
    pub hl_text_only: bool,
    pub ink_color: usize,
    pub ink_width: f32,
    /// A one-finger touch drag in Select mode scrolls instead of selecting text.
    touch_pan: bool,
    stroke: Vec<Pos2>,
    stroke_page: u32,
    overlays: Vec<Overlay>,
    undo: Vec<Undo>,
    redo: Vec<Undo>,
    annot_inflight: VecDeque<bool>,
    pub dirty: bool,
    /// The last save failed (the close prompt then keeps the tab open).
    pub save_failed: bool,
    note: Option<(u32, Pos2, String)>,
    pub current_page: u32,
    goto_after_load: Option<u32>,
    pw_attempt: bool,
    pub page_input: String,
    pub toast: Option<(String, f64)>,
    pub canvas_rect: Rect,
    /// The bar that offers to reload from disk.
    pub reload_ask: Option<ReloadAsk>,
    /// A reload is in flight; true if the user asked for it (then a failure is shown).
    reloading: Option<bool>,
    /// A copy waiting for selected pages' text: the selection it was asked for.
    copy_pending: Option<(Caret, Caret)>,
    /// Ctrl+A on a page whose text hasn't arrived, and whether Ctrl+C followed it.
    select_all_pending: Option<u32>,
    copy_after_select_all: bool,
}

impl Tab {
    pub fn new(
        id: DocId,
        path: PathBuf,
        tx: &Sender<Cmd>,
        start_page: Option<u32>,
        zoom: Option<f32>,
    ) -> Self {
        let _ = tx.send(Cmd::Open {
            id,
            path: path.clone(),
            password: None,
        });
        let title = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".into());
        Tab {
            id,
            path,
            title,
            load: Load::Loading,
            pages: vec![],
            outline: vec![],
            ver: vec![],
            rot: 0,
            two_page: false,
            zoom: zoom.unwrap_or(1.0),
            fit: if zoom.is_some() {
                None
            } else {
                Some(Fit::Width)
            },
            scroll: Vec2::ZERO,
            target: None,
            momentum: Vec2::ZERO,
            velocity: Vec2::ZERO,
            render_q: i32::MIN,
            zoom_changed_at: 0.0,
            layout: vec![],
            layout_key: (0, false, 0),
            content: Vec2::ZERO,
            keep_page: None,
            tiles: BTreeMap::new(),
            tile_bytes: 0,
            pending: HashSet::new(),
            frame: 0,
            thumbs: HashMap::new(),
            thumb_pending: HashSet::new(),
            text: HashMap::new(),
            norm: HashMap::new(),
            text_pending: HashSet::new(),
            sel: None,
            selecting: false,
            sel_popup: false,
            find: Find {
                fuzzy: true,
                ..Default::default()
            },
            tool: Tool::Select,
            hl_color: 0,
            hl_text_only: true,
            ink_color: 0,
            ink_width: 2.0,
            touch_pan: false,
            stroke: vec![],
            stroke_page: 0,
            overlays: vec![],
            undo: vec![],
            redo: vec![],
            annot_inflight: VecDeque::new(),
            dirty: false,
            save_failed: false,
            note: None,
            current_page: 0,
            goto_after_load: start_page,
            pw_attempt: false,
            page_input: String::new(),
            toast: None,
            canvas_rect: Rect::NOTHING,
            reload_ask: None,
            reloading: None,
            copy_pending: None,
            select_all_pending: None,
            copy_after_select_all: false,
        }
    }

    pub fn is_ready(&self) -> bool {
        matches!(self.load, Load::Ready)
    }
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    fn say(&mut self, ctx: &Context, msg: impl Into<String>) {
        self.toast = Some((msg.into(), ctx.input(|i| i.time)));
    }

    // ---------------------------------------------------------------- results

    /// Returns true if a texture was uploaded (the caller budgets uploads per frame).
    pub fn on_result(&mut self, r: Res, ctx: &Context, tx: &Sender<Cmd>) -> bool {
        match r {
            Res::Opened { info, .. } => {
                self.ver = vec![0; info.pages.len()];
                self.pages = info.pages;
                self.outline = info.outline;
                self.load = Load::Ready;
                self.layout.clear();
                if let Some(p) = self.goto_after_load {
                    self.keep_page = Some(p.min(self.pages.len().saturating_sub(1) as u32));
                }
            }
            Res::OpenFailed { err, password, .. } => {
                self.load = if password {
                    Load::Password {
                        input: String::new(),
                        wrong: self.pw_attempt,
                    }
                } else {
                    Load::Failed(err)
                };
            }
            Res::Tile { key, img, .. } => {
                self.pending.remove(&key);
                if key.rot != self.rot || key.page as usize >= self.ver.len() {
                    return false;
                }
                let bytes = img.width() * img.height() * 4;
                let tex = ctx.load_texture(
                    format!("{}:{:?}", self.id, key),
                    img,
                    TextureOptions::LINEAR,
                );
                if let Some(old) = self.tiles.insert(
                    key,
                    Tile {
                        tex,
                        used: self.frame,
                        bytes,
                    },
                ) {
                    self.tile_bytes -= old.bytes;
                }
                self.tile_bytes += bytes;
                return true;
            }
            Res::Dropped { key, .. } => {
                self.pending.remove(&key);
            }
            Res::Thumb {
                page,
                ver,
                rot,
                img,
                ..
            } => {
                self.thumb_pending.remove(&(page, ver, rot));
                let tex = ctx.load_texture(
                    format!("{}:thumb{page}", self.id),
                    img,
                    TextureOptions::LINEAR,
                );
                self.thumbs.insert(page, (ver, rot, tex));
                return true;
            }
            Res::Text { page, text, .. } => {
                self.text_pending.remove(&page);
                self.norm.insert(page, search::normalize(&text.chars));
                self.text.insert(page, text);
                self.finish_select_all(ctx, tx);
                // A copy waiting for this page: finish it if the selection is still the same.
                if self.copy_pending.is_some() {
                    if self.copy_pending != self.sel {
                        self.copy_pending = None;
                    } else if let Some(t) = self.selected_text() {
                        self.copy_pending = None;
                        if !t.is_empty() {
                            ctx.copy_text(t);
                        }
                    }
                }
                if !self.find.pat.is_empty() {
                    let keep = self.find.hits.get(self.find.cur).map(|h| (h.page, h.a));
                    self.search_page(page);
                    self.sort_hits();
                    if let Some(k) = keep {
                        self.find.cur = self
                            .find
                            .hits
                            .iter()
                            .position(|h| (h.page, h.a) == k)
                            .unwrap_or(0);
                    } else if !self.find.hits.is_empty() {
                        self.find.cur = self.first_hit_from(self.current_page);
                        self.jump_to_hit();
                    }
                }
            }
            Res::Annot {
                page, op, result, ..
            } => {
                let record = self.annot_inflight.pop_front().unwrap_or(false);
                match result {
                    Ok(idx) => {
                        if let Some(v) = self.ver.get_mut(page as usize) {
                            *v += 1;
                        }
                        self.dirty = true;
                        if record {
                            match (&op, idx) {
                                (AnnotOp::Erase { .. }, Some(index)) => {
                                    self.push_undo(Undo::Hide { page, index })
                                }
                                (AnnotOp::Erase { .. }, None) => {}
                                _ => self.push_undo(Undo::Add { page, op }),
                            }
                        }
                    }
                    Err(e) => self.say(ctx, format!("Annotation failed: {e}")),
                }
            }
            Res::Saved { path, .. } => {
                self.dirty = false;
                self.title = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.path = path;
                self.say(ctx, "Saved");
            }
            Res::SaveFailed { err, .. } => {
                self.save_failed = true;
                self.say(ctx, format!("Save failed: {err}"));
            }
            // The app routes this through file_changed() with the auto-reload setting.
            Res::FileChanged { .. } => self.file_changed(false, tx),
            Res::Reloaded { info, .. } => {
                if self.reloading.take() == Some(true) {
                    self.say(ctx, "Reloaded");
                }
                self.replace_document(info);
            }
            Res::ReloadFailed { err, .. } => {
                if self.reloading.take() == Some(true) {
                    self.say(ctx, format!("Couldn't reload: {err}"));
                }
            }
        }
        false
    }

    /// Another program changed the file. A tab with nothing to lose reloads at once; otherwise
    /// the bar asks first, so unsaved annotations are never thrown away silently.
    pub fn file_changed(&mut self, auto: bool, tx: &Sender<Cmd>) {
        if !self.is_ready() {
            return;
        }
        if auto && !self.has_unsaved() && self.reload_ask.is_none() {
            self.reload(tx, false);
        } else {
            self.reload_ask = Some(ReloadAsk::Changed);
        }
    }

    /// F5: read the file again. Asks first if that would discard unsaved work; retries a file
    /// that failed to open (e.g. opened while LaTeX was still writing it).
    pub fn reload_now(&mut self, tx: &Sender<Cmd>) {
        match self.load {
            Load::Ready if self.has_unsaved() => self.reload_ask = Some(ReloadAsk::Manual),
            Load::Ready => self.reload(tx, true),
            Load::Failed(_) => {
                self.load = Load::Loading;
                let _ = tx.send(Cmd::Open {
                    id: self.id,
                    path: self.path.clone(),
                    password: None,
                });
            }
            Load::Loading | Load::Password { .. } => {}
        }
    }

    fn reload(&mut self, tx: &Sender<Cmd>, manual: bool) {
        self.reload_ask = None;
        self.reloading = Some(manual || self.reloading == Some(true));
        let _ = tx.send(Cmd::Reload { id: self.id });
    }

    /// Swap in the re-read file, keeping the scroll position and zoom. Cached pictures of pages
    /// whose size didn't change stay on screen until the new ones are drawn, so nothing flickers.
    fn replace_document(&mut self, info: doc::DocInfo) {
        // Where we are, as a page and an offset into it (layout units).
        let anchor = (self.current_page, self.layout.get(self.current_page as usize).map(|r| self.scroll.y - r.top()));
        let old = std::mem::replace(&mut self.pages, info.pages);
        let n = self.pages.len();
        let same = |p: u32| {
            let i = p as usize;
            i < n && old.get(i).is_some_and(|o| doc::rotated_size(o, 0) == doc::rotated_size(&self.pages[i], 0))
        };
        let mut freed = 0;
        self.tiles.retain(|k, t| {
            let keep = same(k.page);
            if !keep {
                freed += t.bytes;
            }
            keep
        });
        self.tile_bytes -= freed;
        self.thumbs.retain(|&p, _| same(p));
        // A new version for every page: everything is drawn again from the new file.
        let next = self.ver.iter().copied().max().unwrap_or(0) + 1;
        self.ver = vec![next; n];
        self.outline = info.outline;
        self.layout.clear();
        self.pending.clear();
        self.thumb_pending.clear();
        self.text.clear();
        self.norm.clear();
        self.text_pending.clear();
        self.sel = None;
        self.selecting = false;
        self.sel_popup = false;
        self.copy_pending = None;
        self.select_all_pending = None;
        self.copy_after_select_all = false;
        self.stroke.clear();
        self.overlays.clear();
        // Undo entries point at annotations of the old file.
        self.undo.clear();
        self.redo.clear();
        self.annot_inflight.clear();
        self.note = None;
        self.dirty = false;
        self.save_failed = false;
        self.reload_ask = None;
        self.current_page = self.current_page.min(n.saturating_sub(1) as u32);
        // Rebuild the layout now: left for later it would snap to the top of the page.
        if self.keep_page.is_none() {
            self.ensure_layout();
            if let (Some(off), Some(r)) = (anchor.1, self.layout.get(anchor.0 as usize)) {
                self.keep_page = None;
                self.scroll.y = r.top() + off;
                self.target = None;
            }
        }
        self.find.hits.clear();
        self.find.cur = 0;
        if !self.find.pat.is_empty() {
            self.find.dirty_at = Some(0.0); // search the new text
        }
    }

    fn reload_bar(&mut self, ui: &mut Ui, c: Rect, tx: &Sender<Cmd>, pal: &Pal) {
        let Some(ask) = self.reload_ask else { return };
        let msg = match ask {
            ReloadAsk::Changed if self.has_unsaved() => {
                "Another program changed this file. Reloading discards your unsaved annotations."
            }
            ReloadAsk::Changed => "Another program changed this file.",
            ReloadAsk::Manual => "Reload from disk? Your unsaved annotations will be discarded.",
        };
        let keep = if self.has_unsaved() { "Keep my changes" } else { "Not now" };
        let top = c.top() + if self.find.open { 64.0 } else { 12.0 };
        let mut choice = None;
        Area::new(ui.scope_id().with(("reload", self.id)))
            .order(Order::Foreground)
            .fixed_pos(pos2(c.center().x, top))
            .pivot(Align2::CENTER_TOP)
            .show(ui.ctx(), |ui| {
                Frame::new()
                    .fill(pal.surface)
                    .stroke(Stroke::new(1.0, pal.border))
                    .corner_radius(12)
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .shadow(egui::Shadow {
                        offset: [0, 6],
                        blur: 20,
                        spread: 0,
                        color: pal.shadow,
                    })
                    .show(ui, |ui| {
                        ui.set_max_width((c.width() - 32.0).max(200.0));
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new(msg).color(pal.text).size(13.0));
                            if ui
                                .add(
                                    egui::Button::new(egui::RichText::new("Reload").color(pal.on_accent))
                                        .fill(pal.accent),
                                )
                                .clicked()
                            {
                                choice = Some(true);
                            }
                            if ui.button(keep).clicked() {
                                choice = Some(false);
                            }
                        });
                    });
            });
        match choice {
            Some(true) => self.reload(tx, ask == ReloadAsk::Manual),
            Some(false) => self.reload_ask = None,
            None => {}
        }
    }

    fn push_undo(&mut self, u: Undo) {
        self.undo.push(u);
        self.redo.clear();
    }

    fn annot(&mut self, tx: &Sender<Cmd>, page: u32, op: AnnotOp, record: bool) {
        self.annot_inflight.push_back(record);
        let _ = tx.send(Cmd::Annot {
            id: self.id,
            page,
            op,
        });
    }

    pub fn undo(&mut self, tx: &Sender<Cmd>) {
        match self.undo.pop() {
            Some(Undo::Add { page, op }) => {
                self.annot(tx, page, AnnotOp::DeleteLast, false);
                self.redo.push(Undo::Add { page, op });
            }
            Some(Undo::Hide { page, index }) => {
                self.annot(
                    tx,
                    page,
                    AnnotOp::SetHidden {
                        index,
                        hidden: false,
                    },
                    false,
                );
                self.redo.push(Undo::Hide { page, index });
            }
            None => {}
        }
    }

    pub fn redo(&mut self, tx: &Sender<Cmd>) {
        match self.redo.pop() {
            Some(Undo::Add { page, op }) => {
                self.annot(tx, page, op.clone(), false);
                self.undo.push(Undo::Add { page, op });
            }
            Some(Undo::Hide { page, index }) => {
                self.annot(
                    tx,
                    page,
                    AnnotOp::SetHidden {
                        index,
                        hidden: true,
                    },
                    false,
                );
                self.undo.push(Undo::Hide { page, index });
            }
            None => {}
        }
    }

    pub fn save(&mut self, tx: &Sender<Cmd>, path: Option<PathBuf>) {
        self.save_failed = false;
        let _ = tx.send(Cmd::Save {
            id: self.id,
            path: path.unwrap_or_else(|| self.path.clone()),
        });
    }

    /// Drop most cached tiles of a tab that is not visible.
    pub fn trim(&mut self) {
        if self.tile_bytes > IDLE_TILE_BUDGET {
            self.evict(IDLE_TILE_BUDGET, u64::MAX);
        }
    }

    fn evict(&mut self, budget: usize, keep_frame: u64) {
        let mut by_age: Vec<(u64, TileKey)> =
            self.tiles.iter().map(|(k, t)| (t.used, *k)).collect();
        by_age.sort_unstable();
        for (used, k) in by_age {
            if self.tile_bytes <= budget || used == keep_frame {
                break;
            }
            if let Some(t) = self.tiles.remove(&k) {
                self.tile_bytes -= t.bytes;
            }
        }
    }

    // ---------------------------------------------------------------- layout & coordinates

    fn ensure_layout(&mut self) {
        let key = (self.rot, self.two_page, self.pages.len());
        if self.layout_key == key && self.layout.len() == self.pages.len() {
            return;
        }
        self.layout_key = key;
        let sizes: Vec<Vec2> = self
            .pages
            .iter()
            .map(|p| {
                let (w, h) = doc::rotated_size(p, self.rot);
                vec2(w, h) * PX_PER_PT
            })
            .collect();
        self.layout = vec![Rect::NOTHING; sizes.len()];
        let (mut y, mut maxw) = (MARGIN, 0f32);
        let step = if self.two_page { 2 } else { 1 };
        for i in (0..sizes.len()).step_by(step) {
            let row: Vec<usize> = (i..(i + step).min(sizes.len())).collect();
            let w: f32 =
                row.iter().map(|&j| sizes[j].x).sum::<f32>() + GAP * (row.len() - 1) as f32;
            let h = row.iter().map(|&j| sizes[j].y).fold(0.0, f32::max);
            let mut x = -w / 2.0;
            for &j in &row {
                self.layout[j] = Rect::from_min_size(pos2(x, y + (h - sizes[j].y) / 2.0), sizes[j]);
                x += sizes[j].x + GAP;
            }
            maxw = maxw.max(w);
            y += h + GAP;
        }
        self.content = vec2(maxw + 2.0 * MARGIN, y - GAP + MARGIN);
        if self.keep_page.is_none() && !self.pages.is_empty() {
            self.keep_page = Some(self.current_page);
        }
    }

    fn to_screen(&self, c: Rect, l: Pos2) -> Pos2 {
        pos2(
            c.center().x + (l.x - self.scroll.x) * self.zoom,
            c.top() + (l.y - self.scroll.y) * self.zoom,
        )
    }
    fn from_screen(&self, c: Rect, s: Pos2) -> Pos2 {
        pos2(
            (s.x - c.center().x) / self.zoom + self.scroll.x,
            (s.y - c.top()) / self.zoom + self.scroll.y,
        )
    }
    fn page_screen(&self, c: Rect, i: usize) -> Rect {
        let l = self.layout[i];
        Rect::from_min_max(self.to_screen(c, l.min), self.to_screen(c, l.max))
    }

    /// Display point (points, rotation 0) → position inside page rect `r` (any space).
    fn map_disp(&self, i: usize, p: Pos2, r: Rect) -> Pos2 {
        let PageInfo { w, h, .. } = self.pages[i];
        let q = match self.rot % 4 {
            1 => pos2(h - p.y, p.x),
            2 => pos2(w - p.x, h - p.y),
            3 => pos2(p.y, w - p.x),
            _ => p,
        };
        let (rw, _) = doc::rotated_size(&self.pages[i], self.rot);
        r.min + q.to_vec2() * (r.width() / rw)
    }
    fn unmap_disp(&self, i: usize, s: Pos2, r: Rect) -> Pos2 {
        let PageInfo { w, h, .. } = self.pages[i];
        let (rw, _) = doc::rotated_size(&self.pages[i], self.rot);
        let q = ((s - r.min) / (r.width() / rw)).to_pos2();
        match self.rot % 4 {
            1 => pos2(q.y, h - q.x),
            2 => pos2(w - q.x, h - q.y),
            3 => pos2(w - q.y, q.x),
            _ => q,
        }
    }
    fn map_rect(&self, i: usize, d: Rect, r: Rect) -> Rect {
        Rect::from_two_pos(self.map_disp(i, d.min, r), self.map_disp(i, d.max, r))
    }

    fn clamp_scroll(&mut self, c: Rect) {
        let max_y = (self.content.y - c.height() / self.zoom).max(0.0);
        self.scroll.y = self.scroll.y.clamp(0.0, max_y);
        let half = self.content.x / 2.0 - c.width() / 2.0 / self.zoom;
        self.scroll.x = if half > 0.0 {
            self.scroll.x.clamp(-half, half)
        } else {
            0.0
        };
        if let Some(t) = &mut self.target {
            t.y = t.y.clamp(0.0, max_y);
            t.x = if half > 0.0 {
                t.x.clamp(-half, half)
            } else {
                0.0
            };
        }
    }

    fn visible_pages(&self, c: Rect, area: Rect) -> std::ops::Range<usize> {
        let top = self.from_screen(c, area.min).y;
        let bottom = self.from_screen(c, area.max).y;
        let start = self.layout.partition_point(|r| r.bottom() < top);
        let end = self.layout.partition_point(|r| r.top() <= bottom);
        start..end.max(start)
    }

    pub fn set_zoom(&mut self, z: f32, anchor: Option<Pos2>, now: f64) {
        let c = self.canvas_rect;
        let z = z.clamp(0.1, 8.0);
        let a = anchor.unwrap_or(c.center());
        let l = self.from_screen(c, a);
        self.zoom = z;
        self.scroll = vec2(l.x - (a.x - c.center().x) / z, l.y - (a.y - c.top()) / z);
        self.target = None;
        self.zoom_changed_at = now;
    }
    pub fn zoom_step(&mut self, dir: f32, now: f64) {
        const STEPS: [f32; 15] = [
            0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 3.0, 4.0,
        ];
        let z = if dir > 0.0 {
            STEPS
                .iter()
                .copied()
                .find(|&s| s > self.zoom + 0.001)
                .unwrap_or(self.zoom * 1.25)
        } else {
            STEPS
                .iter()
                .rev()
                .copied()
                .find(|&s| s < self.zoom - 0.001)
                .unwrap_or(self.zoom / 1.25)
        };
        self.fit = None;
        self.set_zoom(z, None, now);
    }

    fn fit_zoom(&self, c: Rect, fit: Fit) -> f32 {
        // Margins scale with zoom, so fit the whole content width (incl. margins): no sideways overflow.
        let w = c.width().max(50.0) / self.content.x.max(1.0);
        match fit {
            Fit::Width => w,
            Fit::Page => {
                let tallest = self.layout.iter().map(|r| r.height()).fold(1.0, f32::max);
                w.min((c.height() - 2.0 * GAP).max(50.0) / tallest)
            }
        }
    }

    pub fn rotate(&mut self) {
        self.rot = (self.rot + 1) % 4;
        self.keep_page = Some(self.current_page);
    }
    pub fn toggle_two_page(&mut self) {
        self.two_page = !self.two_page;
        self.keep_page = Some(self.current_page);
    }

    pub fn goto(&mut self, page: u32) {
        if let Some(r) = self.layout.get(page as usize) {
            self.target = Some(vec2(self.scroll.x, r.top() - GAP));
            self.momentum = Vec2::ZERO;
        }
    }

    // ---------------------------------------------------------------- text helpers

    fn request_text(&mut self, tx: &Sender<Cmd>, page: u32) {
        if !self.text.contains_key(&page) && self.text_pending.insert(page) {
            let _ = tx.send(Cmd::Text { id: self.id, page });
        }
    }

    fn hit_char(&self, page: u32, p: Pos2, max_dist: f32) -> Option<usize> {
        let t = self.text.get(&page)?;
        let mut best = (f32::MAX, None);
        for (i, b) in t.boxes.iter().enumerate() {
            if !b.is_positive() {
                continue;
            }
            let dx = (b.left() - p.x).max(p.x - b.right()).max(0.0);
            let dy = (b.top() - p.y).max(p.y - b.bottom()).max(0.0);
            let d = dx + dy * 3.0;
            if d < best.0 {
                best = (d, Some(i));
            }
        }
        best.1.filter(|_| best.0 <= max_dist)
    }

    /// Merge char boxes of `from..=to` into one rect per line.
    fn line_rects(&self, page: u32, from: usize, to: usize) -> Vec<Rect> {
        let Some(t) = self.text.get(&page) else {
            return vec![];
        };
        let mut out: Vec<Rect> = vec![];
        for b in t
            .boxes
            .iter()
            .take(to + 1)
            .skip(from)
            .filter(|b| b.is_positive())
        {
            match out.last_mut() {
                Some(l)
                    if (l.center().y - b.center().y).abs() < l.height().min(b.height()) * 0.5
                        && b.left() - l.right() < l.height() * 1.5
                        && b.left() >= l.left() - 1.0 =>
                {
                    *l = l.union(*b)
                }
                _ => out.push(*b),
            }
        }
        out
    }

    fn sel_range(&self) -> Option<(Caret, Caret)> {
        let (a, b) = self.sel?;
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        (a != b).then_some((a, b))
    }

    fn page_sel(&self, page: u32) -> Option<(usize, usize)> {
        let (a, b) = self.sel_range()?;
        if page < a.page || page > b.page {
            return None;
        }
        let len = self.text.get(&page)?.chars.len();
        let from = if page == a.page { a.idx } else { 0 };
        let to = if page == b.page {
            b.idx
        } else {
            len.saturating_sub(1)
        };
        (len > 0 && from <= to).then_some((from, to))
    }

    /// The selection as clipboard text (see `copytext`), or None while a selected page's text
    /// is still on its way from the document thread.
    pub fn selected_text(&self) -> Option<String> {
        let Some((a, b)) = self.sel_range() else {
            return Some(String::new());
        };
        let mut pages = vec![];
        for p in a.page..=b.page {
            let text = self.text.get(&p)?;
            if let Some((from, to)) = self.page_sel(p) {
                pages.push(crate::copytext::PageSel {
                    chars: &text.chars,
                    boxes: &text.boxes,
                    from,
                    to,
                });
            }
        }
        Some(crate::copytext::copy_text(&pages))
    }

    /// Selects the whole page Ctrl+A asked for, once its text is here; a Ctrl+C pressed
    /// meanwhile copies it then.
    fn finish_select_all(&mut self, ctx: &Context, tx: &Sender<Cmd>) {
        let Some(p) = self.select_all_pending else { return };
        let Some(len) = self.text.get(&p).map(|t| t.chars.len()) else { return };
        self.select_all_pending = None;
        if len > 0 {
            self.sel = Some((Caret { page: p, idx: 0 }, Caret { page: p, idx: len - 1 }));
            self.sel_popup = true;
        }
        if std::mem::take(&mut self.copy_after_select_all) {
            self.copy_selection(ctx, tx);
        }
    }

    /// Ctrl+C or the Copy button. If a selected page's text hasn't arrived yet, ask for it and
    /// finish the copy when it does, so no page is silently left out.
    fn copy_selection(&mut self, ctx: &Context, tx: &Sender<Cmd>) {
        self.copy_pending = None;
        if self.select_all_pending.is_some() {
            self.copy_after_select_all = true; // Ctrl+A, Ctrl+C before the page's text arrived
            return;
        }
        match self.selected_text() {
            Some(t) if t.is_empty() => {}
            Some(t) => ctx.copy_text(t),
            None => {
                if let Some((a, b)) = self.sel_range() {
                    for p in a.page..=b.page {
                        self.request_text(tx, p);
                    }
                }
                self.copy_pending = self.sel;
            }
        }
    }

    fn highlight_selection(&mut self, tx: &Sender<Cmd>) {
        if let Some((a, b)) = self.sel_range() {
            let color = theme::HL[self.hl_color].1;
            for p in a.page..=b.page {
                if let Some((f, t)) = self.page_sel(p) {
                    let rects = self.line_rects(p, f, t);
                    if !rects.is_empty() {
                        self.annot(tx, p, AnnotOp::Highlight { rects, color }, true);
                    }
                }
            }
        }
        self.sel = None;
        self.sel_popup = false;
    }

    // ---------------------------------------------------------------- find

    pub fn open_find(&mut self) {
        self.find.open = true;
        self.find.focus = true;
        if let Some(t) = self.selected_text().filter(|t| !t.is_empty() && t.len() < 80 && !t.contains('\n')) {
            self.find.query = t;
            self.find.dirty_at = Some(0.0);
        }
    }

    pub fn close_find(&mut self) {
        self.find.open = false;
        self.find.hits.clear();
        self.find.pat.clear();
    }

    fn search_page(&mut self, page: u32) {
        let Some(n) = self.norm.get(&page) else {
            return;
        };
        for h in search::find_all(&n.chars, &self.find.pat, self.find.k) {
            self.find.hits.push(FHit {
                page,
                a: n.map[h.start] as usize,
                b: n.map[h.end - 1] as usize,
                dist: h.dist,
            });
        }
    }

    fn sort_hits(&mut self) {
        if self.find.k == 0 {
            self.find.hits.sort_by_key(|h| (h.page, h.a));
        } else {
            self.find.hits.sort_by_key(|h| (h.dist, h.page, h.a));
        }
    }

    fn first_hit_from(&self, page: u32) -> usize {
        if self.find.k > 0 {
            return 0; // fuzzy: best match first
        }
        self.find
            .hits
            .iter()
            .position(|h| h.page >= page)
            .unwrap_or(0)
    }

    fn run_search(&mut self, tx: &Sender<Cmd>) {
        self.find.pat = search::normalize_str(&self.find.query);
        self.find.k = search::max_edits(self.find.pat.len(), self.find.fuzzy);
        self.find.hits.clear();
        self.find.cur = 0;
        if self.find.pat.is_empty() {
            return;
        }
        let pages: Vec<u32> = self.norm.keys().copied().collect();
        for p in pages {
            self.search_page(p);
        }
        self.sort_hits();
        for p in 0..self.pages.len() as u32 {
            self.request_text(tx, p);
        }
        if !self.find.hits.is_empty() {
            self.find.cur = self.first_hit_from(self.current_page);
            self.jump_to_hit();
        }
    }

    pub fn find_step(&mut self, dir: i32) {
        let n = self.find.hits.len();
        if n > 0 {
            self.find.cur = (self.find.cur as i32 + dir).rem_euclid(n as i32) as usize;
            self.jump_to_hit();
        }
    }

    fn jump_to_hit(&mut self) {
        let Some(h) = self.find.hits.get(self.find.cur).copied() else {
            return;
        };
        let i = h.page as usize;
        let Some(&lr) = self.layout.get(i) else {
            return;
        };
        let rects = self.line_rects(h.page, h.a, h.b);
        let Some(first) = rects.first() else {
            return self.goto(h.page);
        };
        let r = self.map_rect(i, *first, lr);
        let c = self.canvas_rect;
        let view_h = c.height() / self.zoom;
        let view_w = c.width() / self.zoom;
        let mut t = self.target.unwrap_or(self.scroll);
        let on_screen_y = r.top() > self.scroll.y + 40.0 / self.zoom
            && r.bottom() < self.scroll.y + view_h - 40.0 / self.zoom;
        if !on_screen_y {
            t.y = r.top() - view_h * 0.35;
        }
        if r.left() < t.x - view_w / 2.0 || r.right() > t.x + view_w / 2.0 {
            t.x = r.center().x;
        }
        self.target = Some(t);
    }

    // ---------------------------------------------------------------- the canvas

    pub fn debug_pending(&self) -> usize {
        self.pending.len() + self.thumb_pending.len() + self.text_pending.len()
    }

    /// Texture memory held by this tab (page tiles + thumbnails).
    /// Color and width (PDF points) of a freehand stroke: the pen, or the highlighter as a marker.
    fn stroke_style(&self) -> (Color32, f32) {
        if self.tool == Tool::Highlight {
            let c = theme::HL[self.hl_color].1;
            (Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 110), 14.0)
        } else {
            (theme::INK[self.ink_color].1, self.ink_width)
        }
    }

    /// Work that would be lost if we quit now: unsaved edits, a note being typed, or an
    /// annotation the PDFium thread hasn't applied yet.
    pub fn has_unsaved(&self) -> bool {
        self.dirty || self.note.is_some() || !self.annot_inflight.is_empty()
    }

    pub fn gpu_bytes(&self) -> usize {
        self.tile_bytes
            + self
                .thumbs
                .values()
                .map(|(_, _, t)| t.size()[0] * t.size()[1] * 4)
                .sum::<usize>()
    }

    pub fn canvas(&mut self, ui: &mut Ui, tx: &Sender<Cmd>, pal: &Pal, prefs: Prefs) {
        let c = ui.max_rect();
        self.canvas_rect = c;
        ui.painter().rect_filled(c, 0, pal.well);
        match &mut self.load {
            Load::Loading => {
                ui.put(
                    Rect::from_center_size(c.center(), vec2(32.0, 32.0)),
                    egui::Spinner::new().size(28.0).color(pal.accent),
                );
                return;
            }
            Load::Failed(e) => {
                let e = e.clone();
                ui.painter().text(
                    c.center(),
                    Align2::CENTER_CENTER,
                    e,
                    FontId::proportional(15.0),
                    pal.sub,
                );
                return;
            }
            Load::Password { .. } => {
                self.password_ui(ui, c, tx, pal);
                return;
            }
            Load::Ready => {}
        }
        if self.pages.is_empty() {
            ui.painter().text(
                c.center(),
                Align2::CENTER_CENTER,
                "This PDF has no pages",
                FontId::proportional(15.0),
                pal.sub,
            );
            return;
        }

        let resp = ui.interact(
            c,
            ui.scope_id().with(("canvas", self.id)),
            Sense::click_and_drag(),
        );
        let (now, dt) = ui.input(|i| (i.time, i.stable_dt.min(0.05)));
        self.ensure_layout();
        if let Some(f) = self.fit {
            let z = self.fit_zoom(c, f);
            if (z - self.zoom).abs() > 1e-4 {
                self.zoom = z;
                self.zoom_changed_at = now;
            }
        }
        if let Some(p) = self.keep_page.take() {
            if let Some(r) = self.layout.get(p as usize) {
                self.scroll.y = r.top() - GAP;
                self.target = None;
            }
        }
        if self.find.dirty_at.is_some_and(|t| now - t > 0.15) {
            self.find.dirty_at = None;
            self.run_search(tx);
        }

        let mut animating = self.input(ui, &resp, c, tx, dt, now, prefs);
        if *BENCH {
            // PASTEL_BENCH=1: scroll through the document continuously (frame-time measurement).
            self.scroll.y += 1800.0 * dt / self.zoom;
            if self.scroll.y >= self.content.y - c.height() / self.zoom - 1.0 {
                self.scroll.y = 0.0;
            }
            animating = true;
        }
        self.clamp_scroll(c);

        let painter = ui.painter_at(c);
        let complete = self.draw_pages(ui, &painter, c, tx, now, pal, prefs.cache_bytes);
        self.draw_marks(&painter, c, pal);
        animating |= self.scrollbars(ui, c, pal);
        self.overlays.retain(|o| {
            !(self
                .ver
                .get(o.page as usize)
                .is_some_and(|&v| v >= o.min_ver)
                && complete.get(&o.page).copied().unwrap_or(true))
        });

        if self.find.open {
            self.find_bar(ui, c, tx, pal);
        }
        self.reload_bar(ui, c, tx, pal);
        self.popups(ui, c, tx, pal);

        if animating
            || self.target.is_some()
            || self.momentum != Vec2::ZERO
            || !self.pending.is_empty()
            || self.find.dirty_at.is_some()
            || !self.overlays.is_empty()
        {
            ui.ctx().request_repaint();
        }
        if self.render_q != self.wanted_q(ui.ctx()) {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(130));
        }
    }

    /// Edge-style overlay scrollbars: slim thumbs that widen on hover. Drag a thumb to scroll
    /// (with a page bubble), click the track to move a screen. Returns true while dragging.
    fn scrollbars(&mut self, ui: &mut Ui, c: Rect, pal: &Pal) -> bool {
        let mut dragging = false;
        let (view_w, view_h) = (c.width() / self.zoom, c.height() / self.zoom);
        let max_y = (self.content.y - view_h).max(0.0);
        let half_x = (self.content.x / 2.0 - view_w / 2.0).max(0.0);
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let painter = ui.painter_at(c);
        let wide = half_x > 0.5;

        // (axis, scroll range, fraction, viewport/content ratio)
        let bar = |vertical: bool, ui: &mut Ui| -> Option<f32> {
            let (range, frac, ratio) = if vertical {
                (max_y, self.scroll.y / max_y, view_h / self.content.y)
            } else {
                (2.0 * half_x, (self.scroll.x + half_x) / (2.0 * half_x), view_w / self.content.x)
            };
            if range <= 0.5 {
                return None;
            }
            let id = ui.scope_id().with(("scrollbar", self.id, vertical));
            let zone = if vertical {
                Rect::from_min_max(pos2(c.right() - 16.0, c.top()), pos2(c.right(), c.bottom() - if wide { 16.0 } else { 0.0 }))
            } else {
                Rect::from_min_max(pos2(c.left(), c.bottom() - 16.0), pos2(c.right() - 16.0, c.bottom()))
            };
            let resp = ui.interact(zone, id, Sense::click_and_drag());
            let t = ui.ctx().animate_bool_with_time(id.with("hover"), resp.hovered() || resp.dragged(), 0.12);
            let w = 6.0 + 4.0 * t;
            let track = if vertical {
                Rect::from_min_max(pos2(zone.right() - w - 3.0, zone.top() + 3.0), pos2(zone.right() - 3.0, zone.bottom() - 3.0))
            } else {
                Rect::from_min_max(pos2(zone.left() + 3.0, zone.bottom() - w - 3.0), pos2(zone.right() - 3.0, zone.bottom() - 3.0))
            };
            let len = if vertical { track.height() } else { track.width() };
            let thumb_len = (len * ratio).clamp(28.0, len);
            let travel = (len - thumb_len).max(1.0);
            let start = travel * frac.clamp(0.0, 1.0);
            let thumb = if vertical {
                Rect::from_min_size(pos2(track.left(), track.top() + start), vec2(w, thumb_len))
            } else {
                Rect::from_min_size(pos2(track.left() + start, track.top()), vec2(thumb_len, w))
            };
            if t > 0.01 {
                painter.rect_filled(track, w / 2.0, pal.sub.gamma_multiply(0.12 * t));
            }
            let alpha = if resp.dragged() { 0.75 } else { 0.4 + 0.25 * t };
            painter.rect_filled(thumb, w / 2.0, pal.sub.gamma_multiply(alpha));

            let along = |p: Pos2| if vertical { p.y } else { p.x };
            let track_start = if vertical { track.top() } else { track.left() };
            let thumb_start = if vertical { thumb.top() } else { thumb.left() };
            let grab_id = id.with("grab");
            if resp.drag_started() {
                if let Some(p) = pointer {
                    let on_thumb = thumb.expand(4.0).contains(p);
                    let grab = if on_thumb { along(p) - thumb_start } else { thumb_len / 2.0 };
                    ui.data_mut(|d| d.insert_temp(grab_id, grab));
                }
            }
            let mut new_frac = None;
            if resp.dragged() {
                if let Some(p) = pointer {
                    let grab = ui.data(|d| d.get_temp::<f32>(grab_id)).unwrap_or(thumb_len / 2.0);
                    new_frac = Some(((along(p) - grab - track_start) / travel).clamp(0.0, 1.0));
                }
            } else if resp.clicked() {
                if let Some(p) = pointer {
                    // Click on the track: move one screen toward the click.
                    let dir = if along(p) < thumb_start { -1.0 } else { 1.0 };
                    let page = if vertical { view_h } else { view_w } * 0.9 / range;
                    new_frac = Some((frac + dir * page).clamp(0.0, 1.0));
                }
            }
            if vertical && resp.dragged() {
                // Page bubble beside the thumb, like Edge.
                let label = format!("{} / {}", self.current_page + 1, self.pages.len());
                let pos = pos2(thumb.left() - 10.0, thumb.center().y);
                let galley = painter.layout_no_wrap(label, FontId::proportional(12.5), pal.text);
                let bubble = Rect::from_min_size(pos - vec2(galley.size().x + 20.0, galley.size().y / 2.0 + 6.0), galley.size() + vec2(20.0, 12.0));
                painter.rect_filled(bubble.translate(vec2(0.0, 2.0)), 8, pal.shadow);
                painter.rect_filled(bubble, 8, pal.surface);
                painter.galley(bubble.min + vec2(10.0, 6.0), galley, pal.text);
            }
            new_frac
        };

        let (v, h) = (bar(true, ui), bar(false, ui));
        if let Some(f) = v {
            self.scroll.y = f * max_y;
            self.target = None;
            self.momentum = Vec2::ZERO;
            dragging = true;
        }
        if let Some(f) = h {
            self.scroll.x = f * 2.0 * half_x - half_x;
            self.target = None;
            dragging = true;
        }
        dragging
    }

    fn wanted_q(&self, ctx: &Context) -> i32 {
        let s = PX_PER_PT * self.zoom * ctx.pixels_per_point();
        ((s.log2() * 2.0 - 1e-3).ceil() as i32).clamp(-6, 12)
    }

    /// Scroll, zoom, keyboard and tool input. Returns true while something is animating.
    #[allow(clippy::too_many_arguments)]
    fn input(
        &mut self,
        ui: &mut Ui,
        resp: &egui::Response,
        c: Rect,
        tx: &Sender<Cmd>,
        dt: f32,
        now: f64,
        prefs: Prefs,
    ) -> bool {
        let ctx = ui.ctx().clone();
        let hovered = resp.hovered() || resp.dragged();
        let (zoom_delta, smooth_scroll, events, pointer) = ui.input(|i| {
            (
                i.zoom_delta(),
                i.smooth_scroll_delta,
                i.events.clone(),
                i.pointer.hover_pos(),
            )
        });
        let scroll = if prefs.smooth {
            smooth_scroll
        } else {
            // Unsmoothed: apply each wheel event as it arrives.
            let mut d = Vec2::ZERO;
            for e in &events {
                if let Event::MouseWheel {
                    unit,
                    delta,
                    modifiers,
                    ..
                } = e
                {
                    if modifiers.command {
                        continue;
                    }
                    let mut v = match unit {
                        egui::MouseWheelUnit::Point => *delta,
                        egui::MouseWheelUnit::Line => *delta * 50.0,
                        egui::MouseWheelUnit::Page => *delta * c.height(),
                    };
                    if modifiers.shift && v.x == 0.0 {
                        v = vec2(v.y, 0.0);
                    }
                    d += v;
                }
            }
            d
        } * prefs.scroll_speed;
        let mut animating = false;

        // Touch: one finger scrolls (in Select mode; tools still draw with a finger), two fingers
        // pan, pinch zooms (part of zoom_delta). The finger moves the page 1:1, then flings.
        let (touching, multi) = ui.input(|i| (i.any_touches(), i.multi_touch()));
        if touching && self.tool == Tool::Select && resp.drag_started_by(PointerButton::Primary) {
            self.touch_pan = true;
        }
        let pan = if let Some(m) = multi {
            self.touch_pan = false;
            self.selecting = false;
            self.stroke.clear();
            m.translation_delta
        } else if self.touch_pan && resp.dragged_by(PointerButton::Primary) {
            resp.drag_delta()
        } else {
            Vec2::ZERO
        };
        if self.touch_pan && pan == Vec2::ZERO {
            self.velocity *= (-dt * 12.0).exp(); // finger held still: no fling on lift
        }
        if self.touch_pan && resp.drag_stopped() {
            self.touch_pan = false;
            if self.velocity.length() > 250.0 {
                self.momentum = self.velocity;
                animating = true;
            }
        }
        let scroll = scroll + pan;

        if hovered && (zoom_delta - 1.0).abs() > 1e-4 {
            self.fit = None;
            self.set_zoom(self.zoom * zoom_delta, pointer, now);
        }
        if hovered && scroll != Vec2::ZERO {
            self.target = None;
            self.momentum = Vec2::ZERO;
            self.scroll -= scroll / self.zoom;
            animating = true;
        }
        // Kinetic scrolling for trackpads that report a lift (Wayland, Windows precision touchpads).
        // macOS already sends OS momentum events.
        for e in &events {
            if let Event::MouseWheel {
                phase,
                source: MouseWheelSource::Trackpad,
                modifiers,
                ..
            } = e
            {
                if modifiers.command {
                    continue;
                }
                match phase {
                    TouchPhase::Start => self.velocity = Vec2::ZERO,
                    TouchPhase::End
                        if !cfg!(target_os = "macos") && self.velocity.length() > 250.0 =>
                    {
                        self.momentum = self.velocity
                    }
                    _ => {}
                }
            }
        }
        if scroll != Vec2::ZERO && dt > 0.0 {
            self.velocity = self.velocity * 0.6 + (scroll / dt) * 0.4;
        }
        if self.momentum != Vec2::ZERO {
            self.scroll -= self.momentum * dt / self.zoom;
            self.momentum *= (-dt * 3.2).exp();
            if self.momentum.length() < 12.0 {
                self.momentum = Vec2::ZERO;
            }
        }
        if let Some(t) = self.target {
            let a = 1.0 - (-dt * 16.0).exp();
            self.scroll += (t - self.scroll) * a;
            if (t - self.scroll).length() * self.zoom < 0.5 {
                self.scroll = t;
                self.target = None;
            }
        }
        if resp.dragged_by(PointerButton::Middle) {
            self.scroll -= resp.drag_delta() / self.zoom;
            self.target = None;
        }

        // Keyboard navigation (when no text field has focus).
        if !ctx.egui_wants_keyboard_input() {
            let view_h = c.height() / self.zoom;
            let base = self.target.unwrap_or(self.scroll);
            let mut nudge = |dy: f32, dx: f32| self.target = Some(base + vec2(dx, dy));
            let wide = self.content.x * self.zoom > c.width() + 1.0;
            ui.input_mut(|i| {
                if i.consume_key(Modifiers::NONE, Key::PageDown)
                    || i.consume_key(Modifiers::NONE, Key::Space)
                {
                    nudge(view_h * 0.9, 0.0);
                }
                if i.consume_key(Modifiers::NONE, Key::PageUp)
                    || i.consume_key(Modifiers::SHIFT, Key::Space)
                {
                    nudge(-view_h * 0.9, 0.0);
                }
                if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                    nudge(60.0, 0.0);
                }
                if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                    nudge(-60.0, 0.0);
                }
                if wide && i.consume_key(Modifiers::NONE, Key::ArrowRight) {
                    nudge(0.0, 60.0);
                }
                if wide && i.consume_key(Modifiers::NONE, Key::ArrowLeft) {
                    nudge(0.0, -60.0);
                }
                if i.consume_key(Modifiers::NONE, Key::Home) {
                    nudge(-f32::MAX / 4.0, 0.0);
                }
                if i.consume_key(Modifiers::NONE, Key::End) {
                    nudge(f32::MAX / 4.0, 0.0);
                }
            });
            if self.target.is_some_and(|t| t.y.abs() > 1e30) {
                self.target = Some(vec2(
                    base.x,
                    if self.target.unwrap().y < 0.0 {
                        0.0
                    } else {
                        self.content.y
                    },
                ));
            }
            let (page_left, page_right) = ui.input_mut(|i| {
                (
                    !wide && i.consume_key(Modifiers::NONE, Key::ArrowLeft),
                    !wide && i.consume_key(Modifiers::NONE, Key::ArrowRight),
                )
            });
            let step = if self.two_page { 2 } else { 1 };
            if page_left {
                self.goto(self.current_page.saturating_sub(step));
            }
            if page_right {
                self.goto((self.current_page + step).min(self.pages.len() as u32 - 1));
            }
            let (zin, zout, zreset, sel_all, esc) = ui.input_mut(|i| {
                (
                    i.consume_key(Modifiers::COMMAND, Key::Equals)
                        || i.consume_key(Modifiers::COMMAND, Key::Plus),
                    i.consume_key(Modifiers::COMMAND, Key::Minus),
                    i.consume_key(Modifiers::COMMAND, Key::Num0),
                    i.consume_key(Modifiers::COMMAND, Key::A),
                    i.consume_key(Modifiers::NONE, Key::Escape),
                )
            });
            if zin {
                self.zoom_step(1.0, now);
            }
            if zout {
                self.zoom_step(-1.0, now);
            }
            if zreset {
                self.fit = None;
                self.set_zoom(1.0, None, now);
            }
            if sel_all {
                // The page's text may not be here yet (it loads on hover): finish when it is.
                self.select_all_pending = Some(self.current_page);
                self.request_text(tx, self.current_page);
                self.finish_select_all(&ctx, tx);
            }
            if esc {
                if self.find.open {
                    self.close_find();
                } else {
                    self.sel = None;
                    self.sel_popup = false;
                    self.tool = Tool::Select;
                }
            }
            if events.iter().any(|e| matches!(e, Event::Copy)) {
                self.copy_selection(&ctx, tx);
            }
        }

        // Pointer: which page is under the cursor?
        let under = pointer.and_then(|p| {
            self.visible_pages(c, c).find_map(|i| {
                let r = self.page_screen(c, i);
                r.contains(p).then(|| (i, r, self.unmap_disp(i, p, r)))
            })
        });
        if hovered {
            for i in self.visible_pages(c, c) {
                self.request_text(tx, i as u32);
            }
        }
        let link = under.and_then(|(i, _, d)| {
            self.text.get(&(i as u32)).and_then(|t| {
                t.links
                    .iter()
                    .find(|(r, _)| r.contains(d))
                    .map(|(_, l)| l.clone())
            })
        });

        // The highlighter as a freehand marker behaves like the pen (stroke_style picks its look).
        let mode = if self.tool == Tool::Highlight && !self.hl_text_only { Tool::Pen } else { self.tool };
        match mode {
            Tool::Select | Tool::Highlight => {
                if let Some((i, _, d)) = under {
                    if link.is_some() && self.tool == Tool::Select {
                        ctx.set_cursor_icon(CursorIcon::PointingHand);
                    } else if self.hit_char(i as u32, d, 2.0).is_some() || self.selecting {
                        ctx.set_cursor_icon(CursorIcon::Text);
                    }
                }
                if resp.drag_started_by(PointerButton::Primary) && !self.touch_pan {
                    let press = ui.input(|i| i.pointer.press_origin()).or(pointer);
                    self.sel = None;
                    self.sel_popup = false;
                    if let Some(p) = press {
                        let start = self.visible_pages(c, c).find_map(|i| {
                            let r = self.page_screen(c, i);
                            r.contains(p).then(|| (i as u32, self.unmap_disp(i, p, r)))
                        });
                        if let Some((pg, d)) = start {
                            if let Some(idx) = self.hit_char(pg, d, 8.0) {
                                self.sel = Some((Caret { page: pg, idx }, Caret { page: pg, idx }));
                                self.selecting = true;
                                self.select_all_pending = None; // a manual selection wins over a late Ctrl+A
                                self.copy_after_select_all = false;
                            }
                        }
                    }
                }
                if self.selecting && resp.dragged_by(PointerButton::Primary) {
                    if let Some(p) = pointer {
                        // nearest visible page to the pointer
                        let near = self.visible_pages(c, c).min_by(|&a, &b| {
                            let da = self.page_screen(c, a).distance_to_pos(p);
                            let db = self.page_screen(c, b).distance_to_pos(p);
                            da.total_cmp(&db)
                        });
                        if let Some(i) = near {
                            let r = self.page_screen(c, i);
                            let d = self.unmap_disp(i, p.clamp(r.min, r.max), r);
                            if let Some(idx) = self.hit_char(i as u32, d, f32::MAX) {
                                if let Some(s) = &mut self.sel {
                                    s.1 = Caret {
                                        page: i as u32,
                                        idx,
                                    };
                                }
                            }
                        }
                        // auto-scroll at the edges
                        let edge = 36.0;
                        if p.y > c.bottom() - edge {
                            self.scroll.y += (p.y - (c.bottom() - edge)) * 12.0 * dt / self.zoom;
                            animating = true;
                        } else if p.y < c.top() + edge {
                            self.scroll.y -= ((c.top() + edge) - p.y) * 12.0 * dt / self.zoom;
                            animating = true;
                        }
                    }
                }
                if resp.drag_stopped_by(PointerButton::Primary) && self.selecting {
                    self.selecting = false;
                    if self.sel_range().is_some() {
                        if self.tool == Tool::Highlight {
                            self.highlight_selection(tx);
                        } else {
                            self.sel_popup = true;
                        }
                    } else {
                        self.sel = None;
                    }
                }
                if resp.double_clicked() {
                    if let Some((i, _, d)) = under {
                        if let (Some(idx), Some(t)) =
                            (self.hit_char(i as u32, d, 4.0), self.text.get(&(i as u32)))
                        {
                            let word = |c: char| c.is_alphanumeric() || c == '\'' || c == '-';
                            let mut a = idx;
                            while a > 0 && word(t.chars[a - 1]) {
                                a -= 1;
                            }
                            let mut b = idx;
                            while b + 1 < t.chars.len() && word(t.chars[b + 1]) {
                                b += 1;
                            }
                            self.sel = Some((
                                Caret {
                                    page: i as u32,
                                    idx: a,
                                },
                                Caret {
                                    page: i as u32,
                                    idx: b,
                                },
                            ));
                            if self.tool == Tool::Highlight {
                                self.highlight_selection(tx);
                            } else {
                                self.sel_popup = true;
                            }
                        }
                    }
                } else if resp.clicked() {
                    match link {
                        Some(Link::Page(p)) if self.tool == Tool::Select => self.goto(p),
                        Some(Link::Uri(u)) if self.tool == Tool::Select => {
                            // Web and mail only: never file:, smb:, javascript: or app schemes.
                            let ok = ["http://", "https://", "mailto:"]
                                .iter()
                                .any(|s| u.get(..s.len()).is_some_and(|p| p.eq_ignore_ascii_case(s)));
                            if ok {
                                ctx.open_url(egui::OpenUrl::new_tab(u))
                            }
                        }
                        _ => {
                            self.sel = None;
                            self.sel_popup = false;
                        }
                    }
                }
            }
            Tool::Pen => {
                if under.is_some() {
                    ctx.set_cursor_icon(CursorIcon::Crosshair);
                }
                if resp.drag_started_by(PointerButton::Primary) {
                    self.stroke.clear();
                    if let Some((i, _, d)) = under {
                        self.stroke_page = i as u32;
                        self.stroke.push(d);
                    }
                }
                if resp.dragged_by(PointerButton::Primary) && !self.stroke.is_empty() {
                    if let Some(p) = pointer {
                        let i = self.stroke_page as usize;
                        let r = self.page_screen(c, i);
                        let d = self.unmap_disp(i, p.clamp(r.min, r.max), r);
                        if self
                            .stroke
                            .last()
                            .is_none_or(|l| l.distance(d) > 0.6 / self.zoom)
                        {
                            self.stroke.push(d);
                        }
                    }
                }
                if resp.drag_stopped_by(PointerButton::Primary) && !self.stroke.is_empty() {
                    let pts = std::mem::take(&mut self.stroke);
                    let page = self.stroke_page;
                    let (color, width) = self.stroke_style();
                    self.overlays.push(Overlay {
                        page,
                        pts: pts.clone(),
                        color,
                        width,
                        min_ver: self.ver[page as usize] + 1,
                    });
                    self.annot(
                        tx,
                        page,
                        AnnotOp::Ink {
                            strokes: vec![pts],
                            color,
                            width,
                        },
                        true,
                    );
                }
            }
            Tool::Eraser => {
                if under.is_some() {
                    ctx.set_cursor_icon(CursorIcon::Crosshair);
                }
                if resp.clicked()
                    || (resp.dragged_by(PointerButton::Primary) && resp.drag_delta().length() > 3.0)
                {
                    if let Some((i, _, d)) = under {
                        self.annot(tx, i as u32, AnnotOp::Erase { at: d }, true);
                    }
                }
            }
            Tool::Note => {
                if under.is_some() {
                    ctx.set_cursor_icon(CursorIcon::Cell);
                }
                if resp.clicked() {
                    if let Some((i, _, d)) = under {
                        self.note = Some((i as u32, d, String::new()));
                    }
                }
            }
        }
        animating
    }

    /// Draws page backgrounds and tiles; requests what is missing. Returns per-page completeness.
    #[allow(clippy::too_many_arguments)]
    fn draw_pages(
        &mut self,
        ui: &Ui,
        painter: &egui::Painter,
        c: Rect,
        tx: &Sender<Cmd>,
        now: f64,
        pal: &Pal,
        budget: usize,
    ) -> HashMap<u32, bool> {
        self.frame += 1;
        let frame = self.frame;
        let want = self.wanted_q(ui.ctx());
        if want != self.render_q && (now - self.zoom_changed_at > 0.12 || self.render_q == i32::MIN)
        {
            self.render_q = want;
        }
        let q = self.render_q;
        // Zooming out faster than the debounce leaves render_q much finer than needed: don't
        // render new tiles at that stale bucket (hundreds of MB); thumbnails cover the gap.
        let stale = q > want + 1;
        let sb = doc::bucket_scale(q);
        let prefetch = c.expand2(vec2(0.0, c.height() * 0.35)); // render ahead: smooth without wasting work
        let mut complete = HashMap::new();
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));

        // current page: the one crossing 40% of the viewport height
        let probe = c.top() + c.height() * 0.4;
        for i in self.visible_pages(c, c) {
            let r = self.page_screen(c, i);
            if r.top() <= probe {
                self.current_page = i as u32;
            }
        }

        for i in self.visible_pages(c, prefetch) {
            let sr = self.page_screen(c, i);
            let on_screen = sr.intersects(c);
            if on_screen {
                painter.rect_filled(sr.translate(vec2(0.0, 2.0)).expand(1.5), 4, pal.shadow);
                painter.rect_filled(sr, 2, Color32::WHITE);
            }
            let ver = self.ver[i];
            let f = PX_PER_PT * self.zoom / sb; // tile px → screen points
            let (pw, ph) = doc::page_px(&self.pages[i], self.rot, q);
            let need = sr.intersect(prefetch);
            if !need.is_positive() {
                continue;
            }
            let t = TILE as f32 * f;
            let (tx0, ty0) = (
                ((need.left() - sr.left()) / t).floor().max(0.0) as u32,
                ((need.top() - sr.top()) / t).floor().max(0.0) as u32,
            );
            let (tx1, ty1) = (
                (((need.right() - sr.left()) / t).ceil() as u32).min(pw.div_ceil(TILE)),
                (((need.bottom() - sr.top()) / t).ceil() as u32).min(ph.div_ceil(TILE)),
            );
            // Absurd page sizes ask for millions of tiles at the coarsest bucket: thumbnail only.
            let too_many = tx1.saturating_sub(tx0) as u64 * ty1.saturating_sub(ty0) as u64 > 4096;
            let mut have = vec![];
            let mut missing = too_many;
            for ty in if too_many { 0..0 } else { ty0..ty1 } {
                for tx_ in tx0..tx1 {
                    let key = TileKey {
                        page: i as u32,
                        q,
                        rot: self.rot,
                        tx: tx_,
                        ty,
                        ver,
                    };
                    let tr =
                        Rect::from_min_size(sr.min + vec2(tx_ as f32, ty as f32) * t, vec2(t, t))
                            .intersect(sr);
                    if let Some(tile) = self.tiles.get_mut(&key) {
                        tile.used = frame;
                        if tr.intersects(c) {
                            let [w, h] = tile.tex.size();
                            have.push((
                                tile.tex.id(),
                                Rect::from_min_size(tr.min, vec2(w as f32, h as f32) * f),
                            ));
                        }
                    } else {
                        if tr.intersects(c) {
                            missing = true;
                        }
                        if !stale && self.pending.insert(key) {
                            let _ = tx.send(Cmd::Tile { id: self.id, key });
                        }
                    }
                }
            }
            complete.insert(i as u32, !missing);
            if !on_screen {
                continue;
            }
            if missing {
                match self.thumbs.get(&(i as u32)) {
                    Some((tv, tr, tex)) if *tr == self.rot => {
                        painter.image(tex.id(), sr, uv, Color32::WHITE);
                        if *tv != ver {
                            self.request_thumb(tx, i as u32);
                        }
                    }
                    _ => self.request_thumb(tx, i as u32),
                }
                // Any other cached tiles of this page (old zoom or old version), coarse first.
                let lo = TileKey {
                    page: i as u32,
                    q: i32::MIN,
                    rot: 0,
                    tx: 0,
                    ty: 0,
                    ver: 0,
                };
                let hi = TileKey {
                    page: i as u32,
                    q: i32::MAX,
                    rot: u8::MAX,
                    tx: u32::MAX,
                    ty: u32::MAX,
                    ver: u32::MAX,
                };
                for (k, tile) in self.tiles.range_mut(lo..=hi) {
                    if k.rot != self.rot || (k.q == q && k.ver == ver) {
                        continue;
                    }
                    let fk = PX_PER_PT * self.zoom / doc::bucket_scale(k.q);
                    let [w, h] = tile.tex.size();
                    let r = Rect::from_min_size(
                        sr.min + vec2((k.tx * TILE) as f32, (k.ty * TILE) as f32) * fk,
                        vec2(w as f32, h as f32) * fk,
                    );
                    if r.intersects(c) {
                        tile.used = frame;
                        painter.image(tile.tex.id(), r, uv, Color32::WHITE);
                    }
                }
            }
            for (tex, r) in have {
                painter.image(tex, r, uv, Color32::WHITE);
            }
        }
        if self.tile_bytes > budget {
            self.evict(budget * 3 / 4, frame);
        }
        complete
    }

    pub fn request_thumb(&mut self, tx: &Sender<Cmd>, page: u32) {
        let Some(&ver) = self.ver.get(page as usize) else {
            return;
        };
        if self
            .thumbs
            .get(&page)
            .is_some_and(|(v, r, _)| *v == ver && *r == self.rot)
        {
            return;
        }
        if self.thumb_pending.insert((page, ver, self.rot)) {
            let _ = tx.send(Cmd::Thumb {
                id: self.id,
                page,
                ver,
                rot: self.rot,
            });
        }
    }

    /// Search hits, selection, ink in progress.
    fn draw_marks(&self, painter: &egui::Painter, c: Rect, pal: &Pal) {
        let hit = pal.hit.gamma_multiply(0.55);
        let cur = pal.cur.gamma_multiply(0.6);
        let cur_hit = self.find.hits.get(self.find.cur).copied();
        for i in self.visible_pages(c, c) {
            let sr = self.page_screen(c, i);
            let pg = i as u32;
            if self.find.open {
                for h in self.find.hits.iter().filter(|h| h.page == pg) {
                    let is_cur = cur_hit.is_some_and(|ch| ch.page == pg && ch.a == h.a);
                    for r in self.line_rects(pg, h.a, h.b) {
                        let s = self.map_rect(i, r, sr).expand(1.0);
                        painter.rect_filled(s, 2, if is_cur { cur } else { hit });
                        if is_cur {
                            painter.rect_stroke(
                                s,
                                2,
                                Stroke::new(1.5, pal.cur),
                                egui::StrokeKind::Outside,
                            );
                        }
                    }
                }
            }
            if let Some((f, t)) = self.page_sel(pg) {
                for r in self.line_rects(pg, f, t) {
                    painter.rect_filled(self.map_rect(i, r, sr), 1, pal.sel);
                }
            }
            let k = sr.width() / doc::rotated_size(&self.pages[i], self.rot).0;
            for o in self.overlays.iter().filter(|o| o.page == pg) {
                let pts: Vec<Pos2> = o.pts.iter().map(|p| self.map_disp(i, *p, sr)).collect();
                painter.line(pts, Stroke::new(o.width * k, o.color));
            }
            if !self.stroke.is_empty() && self.stroke_page == pg {
                let pts: Vec<Pos2> = self
                    .stroke
                    .iter()
                    .map(|p| self.map_disp(i, *p, sr))
                    .collect();
                let (color, width) = self.stroke_style();
                painter.line(pts, Stroke::new(width * k, color));
            }
        }
    }

    fn find_bar(&mut self, ui: &mut Ui, c: Rect, tx: &Sender<Cmd>, pal: &Pal) {
        let width = 430.0_f32.min(c.width() - 24.0);
        Area::new(ui.scope_id().with(("find", self.id)))
            .order(Order::Foreground)
            .fixed_pos(pos2(c.right() - width - 16.0, c.top() + 12.0))
            .show(ui.ctx(), |ui| {
                Frame::new()
                    .fill(pal.surface)
                    .stroke(Stroke::new(1.0, pal.border))
                    .corner_radius(12)
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .shadow(egui::Shadow {
                        offset: [0, 6],
                        blur: 20,
                        spread: 0,
                        color: pal.shadow,
                    })
                    .show(ui, |ui| {
                        ui.set_width(width - 20.0);
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(18.0, 24.0), Sense::hover());
                            crate::theme::icon(
                                ui.painter(),
                                r,
                                crate::theme::Icon::Search,
                                pal.sub,
                            );
                            let te = ui.add(
                                TextEdit::singleline(&mut self.find.query)
                                    .hint_text("Find in document")
                                    .frame(Frame::NONE)
                                    .desired_width(width - 250.0),
                            );
                            if self.find.focus {
                                te.request_focus();
                                self.find.focus = false;
                            }
                            if te.changed() {
                                self.find.dirty_at = Some(ui.input(|i| i.time));
                            }
                            if te.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                let back = ui.input(|i| i.modifiers.shift);
                                if self.find.dirty_at.take().is_some() {
                                    self.run_search(tx);
                                } else {
                                    self.find_step(if back { -1 } else { 1 });
                                }
                                te.request_focus();
                            }
                            if te.has_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                                self.close_find();
                            }
                            let chip = ui
                                .add(
                                    egui::Button::selectable(self.find.fuzzy, "Fuzzy")
                                        .corner_radius(255),
                                )
                                .on_hover_text("Typo-tolerant matching");
                            if chip.clicked() {
                                self.find.fuzzy = !self.find.fuzzy;
                                self.find.dirty_at = Some(0.0);
                            }
                            let searching =
                                !self.text_pending.is_empty() && !self.find.pat.is_empty();
                            let n = self.find.hits.len();
                            let label = if n > 0 {
                                format!(
                                    "{} of {}{}",
                                    self.find.cur + 1,
                                    n,
                                    if searching { "+" } else { "" }
                                )
                            } else if searching || self.find.dirty_at.is_some() {
                                "Searching…".into()
                            } else if self.find.pat.is_empty() {
                                String::new()
                            } else {
                                "No results".into()
                            };
                            ui.add_sized(
                                [74.0, 24.0],
                                egui::Label::new(
                                    egui::RichText::new(label).color(pal.sub).size(12.5),
                                ),
                            );
                            if crate::theme::icon_button(
                                ui,
                                crate::theme::Icon::Up,
                                false,
                                pal,
                                26.0,
                            )
                            .on_hover_text("Previous (Shift+Enter)")
                            .clicked()
                            {
                                self.find_step(-1);
                            }
                            if crate::theme::icon_button(
                                ui,
                                crate::theme::Icon::Down,
                                false,
                                pal,
                                26.0,
                            )
                            .on_hover_text("Next (Enter)")
                            .clicked()
                            {
                                self.find_step(1);
                            }
                            if crate::theme::icon_button(
                                ui,
                                crate::theme::Icon::Close,
                                false,
                                pal,
                                26.0,
                            )
                            .on_hover_text("Close (Esc)")
                            .clicked()
                            {
                                self.close_find();
                            }
                        });
                    });
            });
    }

    fn popups(&mut self, ui: &mut Ui, c: Rect, tx: &Sender<Cmd>, pal: &Pal) {
        let frame = Frame::new()
            .fill(pal.surface)
            .stroke(Stroke::new(1.0, pal.border))
            .corner_radius(12)
            .inner_margin(6)
            .shadow(egui::Shadow {
                offset: [0, 6],
                blur: 18,
                spread: 0,
                color: pal.shadow,
            });

        // Floating toolbar above a finished selection: highlight colors + copy.
        if self.sel_popup && !self.selecting {
            if let Some((a, b)) = self.sel_range() {
                let anchor = [b, a].iter().find_map(|cr| {
                    let i = cr.page as usize;
                    let r = self.text.get(&cr.page)?.boxes.get(cr.idx)?;
                    let sr = self.page_screen(c, i);
                    Some(self.map_rect(i, *r, sr))
                });
                if let Some(r) = anchor.filter(|r| c.contains(r.center())) {
                    let pos = pos2(
                        (r.center().x - 90.0).clamp(c.left() + 8.0, c.right() - 200.0),
                        (r.top() - 48.0).max(c.top() + 8.0),
                    );
                    Area::new(ui.scope_id().with(("selpop", self.id)))
                        .order(Order::Foreground)
                        .fixed_pos(pos)
                        .show(ui.ctx(), |ui| {
                            frame.show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    for (n, (name, col)) in theme::HL.iter().enumerate() {
                                        let (rect, resp) = ui
                                            .allocate_exact_size(vec2(26.0, 26.0), Sense::click());
                                        ui.painter().circle_filled(rect.center(), 10.0, *col);
                                        if n == self.hl_color {
                                            ui.painter().circle_stroke(
                                                rect.center(),
                                                12.0,
                                                Stroke::new(1.5, pal.text),
                                            );
                                        }
                                        if resp
                                            .on_hover_text(format!("Highlight · {name}"))
                                            .clicked()
                                        {
                                            self.hl_color = n;
                                            self.highlight_selection(tx);
                                        }
                                    }
                                    ui.separator();
                                    if ui.button("Copy").clicked() {
                                        self.copy_selection(ui.ctx(), tx);
                                        self.sel_popup = false;
                                    }
                                });
                            });
                        });
                }
            }
        }

        // Sticky-note editor.
        if let Some((page, at, mut text)) = self.note.take() {
            let i = page as usize;
            let sr = self.page_screen(c, i);
            let pos = self.map_disp(i, at, sr);
            let mut keep = true;
            Area::new(ui.scope_id().with(("note", self.id)))
                .order(Order::Foreground)
                .fixed_pos(pos + vec2(8.0, 8.0))
                .show(ui.ctx(), |ui| {
                    frame.show(ui, |ui| {
                        ui.set_width(240.0);
                        let te = ui.add(
                            TextEdit::multiline(&mut text)
                                .hint_text("Note")
                                .desired_rows(3)
                                .desired_width(228.0),
                        );
                        if !te.has_focus() && text.is_empty() {
                            te.request_focus();
                        }
                        ui.horizontal(|ui| {
                            if ui.button("Add note").clicked() && !text.trim().is_empty() {
                                self.annot(
                                    tx,
                                    page,
                                    AnnotOp::Note {
                                        at,
                                        text: text.trim().to_string(),
                                    },
                                    true,
                                );
                                keep = false;
                            }
                            if ui.button("Cancel").clicked()
                                || ui.input(|i| i.key_pressed(Key::Escape))
                            {
                                keep = false;
                            }
                        });
                    });
                });
            if keep {
                self.note = Some((page, at, text));
            }
        }
    }

    fn password_ui(&mut self, ui: &mut Ui, c: Rect, tx: &Sender<Cmd>, pal: &Pal) {
        let Load::Password { input, wrong } = &mut self.load else {
            return;
        };
        let mut submit = None;
        let card = Rect::from_center_size(c.center(), vec2(340.0, 170.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(card), |ui| {
            Frame::new()
                .fill(pal.surface)
                .corner_radius(14)
                .inner_margin(20)
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("Password required").size(16.0).strong());
                    ui.label(
                        egui::RichText::new(if *wrong {
                            "That password didn't work. Try again."
                        } else {
                            "This PDF is protected."
                        })
                        .color(pal.sub),
                    );
                    ui.add_space(6.0);
                    let te = ui.add(
                        TextEdit::singleline(input)
                            .password(true)
                            .hint_text("Password")
                            .desired_width(300.0),
                    );
                    // Read Enter first: request_focus() makes lost_focus() false again.
                    let enter = te.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    te.request_focus();
                    if ui.button("Open").clicked() || enter {
                        submit = Some(input.clone());
                    }
                });
        });
        if let Some(pw) = submit {
            self.load = Load::Loading;
            self.pw_attempt = true;
            let _ = tx.send(Cmd::Open {
                id: self.id,
                path: self.path.clone(),
                password: Some(pw),
            });
        }
    }

    // ---------------------------------------------------------------- sidebars

    pub fn outline_ui(&mut self, ui: &mut Ui, pal: &Pal) {
        if self.outline.is_empty() {
            ui.add_space(12.0);
            ui.label(egui::RichText::new("This document has no outline.").color(pal.sub));
            return;
        }
        let active = self
            .outline
            .iter()
            .rposition(|o| o.page.is_some_and(|p| p <= self.current_page));
        egui::ScrollArea::vertical()
            .id_salt(("outline", self.id))
            .auto_shrink(false)
            .show(ui, |ui| {
                let mut go = None;
                for (n, o) in self.outline.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.add_space(o.depth as f32 * 14.0);
                        let text = egui::RichText::new(&o.title)
                            .size(13.0)
                            .color(if Some(n) == active { pal.text } else { pal.sub });
                        let r =
                            ui.add(egui::Button::selectable(Some(n) == active, text).truncate());
                        if r.clicked() {
                            go = o.page;
                        }
                    });
                }
                if let Some(p) = go {
                    self.goto(p);
                }
            });
    }

    pub fn thumbs_ui(&mut self, ui: &mut Ui, tx: &Sender<Cmd>, pal: &Pal) {
        let n = self.pages.len();
        let row_h = 190.0;
        let mut go = None;
        egui::ScrollArea::vertical()
            .id_salt(("thumbs", self.id))
            .auto_shrink(false)
            .show_rows(ui, row_h, n, |ui, range| {
                for i in range {
                    let (row, resp) =
                        ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::click());
                    let (w, h) = doc::rotated_size(&self.pages[i], self.rot);
                    let scale = (120.0 / w).min(150.0 / h);
                    let box_ = Rect::from_center_size(
                        pos2(row.center().x, row.top() + 8.0 + h * scale / 2.0),
                        vec2(w, h) * scale,
                    );
                    let p = ui.painter();
                    p.rect_filled(box_.translate(vec2(0.0, 2.0)), 3, pal.shadow);
                    p.rect_filled(box_, 2, Color32::WHITE);
                    self.request_thumb(tx, i as u32);
                    if let Some((_, r, tex)) = self.thumbs.get(&(i as u32)) {
                        if *r == self.rot {
                            p.image(
                                tex.id(),
                                box_,
                                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }
                    }
                    if i as u32 == self.current_page {
                        p.rect_stroke(
                            box_.expand(3.0),
                            4,
                            Stroke::new(2.0, pal.accent),
                            egui::StrokeKind::Outside,
                        );
                    } else if resp.hovered() {
                        p.rect_stroke(
                            box_.expand(3.0),
                            4,
                            Stroke::new(1.0, pal.border),
                            egui::StrokeKind::Outside,
                        );
                    }
                    p.text(
                        pos2(row.center().x, box_.bottom() + 12.0),
                        Align2::CENTER_CENTER,
                        format!("{}", i + 1),
                        FontId::proportional(12.0),
                        pal.sub,
                    );
                    if resp.clicked() {
                        go = Some(i as u32);
                    }
                }
            });
        if let Some(p) = go {
            self.goto(p);
        }
    }
}
