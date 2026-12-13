//! Windows, tabs (horizontal strip or vertical sidebar, tear-off & merge), toolbar,
//! sidebars, shortcuts and session persistence.

use crate::doc::{self, Cmd, DocId, Res, Waker};
use crate::theme::{self, Icon, Pal, icon, icon_button};
use crate::view::{Fit, Tab, Tool};
use crossbeam_channel::{Receiver, Sender};
use egui::{
    Align, Align2, Area, Color32, CornerRadius, FontId, Frame, Id, Key, KeyboardShortcut, Layout,
    Margin, Modifiers, Order, Panel, Pos2, Rect, RichText, Sense, Stroke, TextEdit, Ui, Vec2,
    ViewportBuilder, ViewportCommand, ViewportId, pos2, vec2,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
pub enum Appearance {
    Light,
    Dark,
    System,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Settings {
    vertical: bool,
    rail: bool,
    appearance: Appearance,
    theme: usize,
    sidebar: bool,
    thumbs: bool,
    scroll_speed: f32,
    smooth: bool,
    /// Frame-rate limit, vsync-aligned; 0 = the display's full refresh rate.
    max_fps: u32,
    cache_mb: u32,
    /// Use the OS title bar instead of window controls in the tab strip.
    system_titlebar: bool,
    /// Reload a document when another program changes its file (e.g. LaTeX recompiling).
    auto_reload: bool,
    #[serde(skip)]
    stats: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            vertical: false,
            rail: false,
            appearance: Appearance::Light,
            theme: 0,
            sidebar: false,
            thumbs: false,
            scroll_speed: 1.0,
            smooth: true,
            max_fps: 120,
            cache_mb: 96,
            system_titlebar: false,
            auto_reload: true,
            stats: false,
        }
    }
}

/// Live resource readings for the settings panel (process CPU and RSS from /proc on Linux).
#[derive(Default)]
struct Usage {
    at: Option<std::time::Instant>,
    cpu_ticks: u64,
    cpu: Option<f32>,
    rss_mb: Option<f32>,
}

impl Usage {
    fn sample(&mut self) {
        let now = std::time::Instant::now();
        if self
            .at
            .is_some_and(|t| now.duration_since(t).as_secs_f32() < 1.0)
        {
            return;
        }
        // ponytail: Linux-only (/proc); Windows/macOS show "—" until a sysinfo-style crate is worth adding.
        let ticks = std::fs::read_to_string("/proc/self/stat")
            .ok()
            .and_then(|s| {
                let rest = &s[s.rfind(')')? + 2..];
                let f: Vec<&str> = rest.split_whitespace().collect();
                Some(f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?)
            });
        if let (Some(t), Some(prev)) = (ticks, self.at) {
            let secs = now.duration_since(prev).as_secs_f32();
            self.cpu = Some((t.saturating_sub(self.cpu_ticks)) as f32 / 100.0 / secs * 100.0); // CLK_TCK = 100
        }
        self.cpu_ticks = ticks.unwrap_or(0);
        self.rss_mb = std::fs::read_to_string("/proc/self/statm")
            .ok()
            .and_then(|s| s.split_whitespace().nth(1)?.parse::<f32>().ok())
            .map(|pages| pages * 4096.0 / 1048576.0);
        self.at = Some(now);
    }
}

/// GPU choice, read before the window exists (so it lives in its own tiny file, not the session).
pub fn gpu_performance_flag() -> Option<PathBuf> {
    eframe::storage_dir("Pastel").map(|d| d.join("gpu-performance"))
}

#[derive(Serialize, Deserialize, Clone)]
struct Recent {
    path: PathBuf,
    page: u32,
    zoom: Option<f32>,
}

#[derive(Serialize, Deserialize, Default)]
struct SavedWindow {
    tabs: Vec<Recent>,
    active: usize,
    rect: Option<[f32; 4]>,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Session {
    settings: Settings,
    recents: Vec<Recent>,
    windows: Vec<SavedWindow>,
}

#[derive(Clone, Copy, PartialEq)]
enum Confirm {
    CloseTab(DocId),
    CloseWindow,
}

struct Window {
    vid: ViewportId,
    tabs: Vec<Tab>,
    active: usize,
    strip: Rect,         // tab strip in global screen coords
    inner: Option<Rect>, // window content area in global screen coords (drop target)
    outer: Option<Rect>, // last known outer rect
    spawn: Option<(Pos2, Vec2)>,
    confirm: Option<Confirm>,
    /// The close prompt's "Save": close once the saves report back; a failed save keeps the tab.
    close_when_saved: Option<Confirm>,
    title: String,
    decorated: Option<bool>,
}

impl Window {
    fn new(vid: ViewportId) -> Self {
        Window {
            vid,
            tabs: vec![],
            active: 0,
            strip: Rect::NOTHING,
            inner: None,
            outer: None,
            spawn: None,
            confirm: None,
            close_when_saved: None,
            title: String::new(),
            decorated: None,
        }
    }
    fn tab(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active)
    }
}

struct Drag {
    doc: DocId,
    outside: bool,
    last: Option<Pos2>,
}

/// A tab released outside its window. The window the pointer lands in claims it on its next
/// frame (works without global coordinates, e.g. on Wayland); unclaimed → it becomes a new window.
struct PendingDrop {
    doc: DocId,
    from: ViewportId,
    at: f64,
    global: Option<Pos2>,
}

enum Act {
    MoveTab {
        doc: DocId,
        from: ViewportId,
        to: Option<ViewportId>,
        pos: Option<Pos2>,
    },
    PendingDrop {
        doc: DocId,
        from: ViewportId,
        global: Option<Pos2>,
    },
    CloseTab {
        vid: ViewportId,
        doc: DocId,
        force: bool,
    },
    CloseWindow(ViewportId),
    Open(ViewportId, Vec<PathBuf>),
    Reopen(ViewportId),
}

pub struct Shared {
    windows: Vec<Window>,
    tx: Sender<Cmd>,
    rx: Receiver<Res>,
    ipc: Receiver<crate::Ipc>,
    quitting: bool,
    viewports: Arc<Mutex<Vec<ViewportId>>>,
    next_doc: DocId,
    next_win: u64,
    settings: Settings,
    recents: Vec<Recent>,
    closed: Vec<PathBuf>,
    drag: Option<Drag>,
    pending_drop: Option<PendingDrop>,
    applied_theme: Option<(usize, bool)>,
    usage: Usage,
    gpu_name: String,
    last_frame: std::collections::HashMap<ViewportId, std::time::Instant>,
    fps: f32,
    stats_log: bool,
    stats_logged_at: f64,
    frames: u32,
}

pub struct App {
    shared: Arc<Mutex<Shared>>,
}

impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        paths: Vec<PathBuf>,
        ipc: Receiver<crate::Ipc>,
    ) -> Self {
        let ctx = cc.egui_ctx.clone();
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let viewports = Arc::new(Mutex::new(vec![ViewportId::ROOT]));
        let (tx, rx) = doc::spawn(Waker {
            ctx: ctx.clone(),
            viewports: viewports.clone(),
        });
        let session: Session = cc
            .storage
            .and_then(|s| s.get_string("session"))
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let mut sh = Shared {
            windows: vec![Window::new(ViewportId::ROOT)],
            tx,
            rx,
            ipc,
            quitting: false,
            viewports,
            next_doc: 1,
            next_win: 1,
            settings: session.settings,
            recents: session.recents,
            closed: vec![],
            drag: None,
            pending_drop: None,
            applied_theme: None,
            usage: Usage::default(),
            gpu_name: String::new(),
            last_frame: Default::default(),
            fps: 0.0,
            stats_log: false,
            stats_logged_at: 0.0,
            frames: 0,
        };
        // Restore the previous session (missing files are skipped), then open CLI paths.
        for (n, w) in session.windows.into_iter().enumerate() {
            let tabs: Vec<Recent> = w.tabs.into_iter().filter(|r| r.path.exists()).collect();
            if tabs.is_empty() {
                continue;
            }
            let wi = if n == 0 {
                0
            } else {
                let vid = sh.new_window_id();
                let mut win = Window::new(vid);
                win.spawn = w
                    .rect
                    .map(|[x, y, ww, hh]| (pos2(x, y), vec2(ww, hh)))
                    .or(Some((pos2(80.0, 80.0), vec2(1100.0, 780.0))));
                sh.windows.push(win);
                sh.windows.len() - 1
            };
            for r in tabs {
                let id = sh.next_id();
                let tab = Tab::new(id, r.path, &sh.tx, Some(r.page), r.zoom);
                sh.windows[wi].tabs.push(tab);
            }
            sh.windows[wi].active = w.active.min(sh.windows[wi].tabs.len() - 1);
        }
        if !paths.is_empty() {
            sh.open(0, paths);
        }
        // PASTEL_STATS=1: frame-time overlay on, continuous repaint, fps logged to stderr once a second.
        sh.stats_log = std::env::var_os("PASTEL_STATS").is_some();
        App {
            shared: Arc::new(Mutex::new(sh)),
        }
    }
}

impl Shared {
    fn next_id(&mut self) -> DocId {
        self.next_doc += 1;
        self.next_doc
    }
    fn new_window_id(&mut self) -> ViewportId {
        self.next_win += 1;
        ViewportId::from_hash_of(("pastel-window", self.next_win))
    }
    fn win_index(&self, vid: ViewportId) -> Option<usize> {
        self.windows.iter().position(|w| w.vid == vid)
    }

    fn remember(&mut self, tab: &Tab) {
        if !tab.is_ready() {
            return;
        }
        self.recents.retain(|r| r.path != tab.path);
        self.recents.insert(
            0,
            Recent {
                path: tab.path.clone(),
                page: tab.current_page,
                zoom: tab.fit.is_none().then_some(tab.zoom),
            },
        );
        self.recents.truncate(12);
    }

    fn open(&mut self, wi: usize, paths: Vec<PathBuf>) {
        for p in paths {
            let p = std::fs::canonicalize(&p).unwrap_or(p);
            // Already open? Focus it instead of opening twice.
            if let Some((w, t)) = self
                .windows
                .iter()
                .enumerate()
                .find_map(|(w, win)| win.tabs.iter().position(|t| t.path == p).map(|t| (w, t)))
            {
                self.windows[w].active = t;
                continue;
            }
            let id = self.next_id();
            let recent = self.recents.iter().find(|r| r.path == p).cloned();
            let tab = Tab::new(
                id,
                p,
                &self.tx,
                recent.as_ref().map(|r| r.page),
                recent.and_then(|r| r.zoom),
            );
            let w = &mut self.windows[wi];
            w.tabs.push(tab);
            w.active = w.tabs.len() - 1;
        }
    }

    /// Route finished work from the document thread to its tab. Texture uploads are capped per frame.
    fn drain(&mut self, ctx: &egui::Context) {
        let mut uploads = 0;
        while uploads < 4 {
            // ~1 MB per tile: spread bursts so no frame stalls
            let Ok(r) = self.rx.try_recv() else { return };
            let id = r.id();
            if let Some(tab) = self
                .windows
                .iter_mut()
                .flat_map(|w| w.tabs.iter_mut())
                .find(|t| t.id == id)
            {
                if let Res::FileChanged { .. } = r {
                    tab.file_changed(self.settings.auto_reload, &self.tx);
                } else if tab.on_result(r, ctx, &self.tx) {
                    uploads += 1;
                }
            }
        }
        ctx.request_repaint();
    }

    fn close_tab_now(&mut self, wi: usize, ti: usize) {
        let tab = self.windows[wi].tabs.remove(ti);
        let _ = self.tx.send(Cmd::Close { id: tab.id });
        self.remember(&tab);
        self.closed.push(tab.path.clone());
        let w = &mut self.windows[wi];
        if w.active >= w.tabs.len() {
            w.active = w.tabs.len().saturating_sub(1);
        } else if ti < w.active {
            w.active -= 1;
        }
    }

    fn apply(&mut self, acts: Vec<Act>, ctx: &egui::Context) {
        for act in acts {
            match act {
                Act::Open(vid, paths) => {
                    if let Some(wi) = self.win_index(vid) {
                        self.open(wi, paths);
                    }
                }
                Act::Reopen(vid) => {
                    if let (Some(p), Some(wi)) = (self.closed.pop(), self.win_index(vid)) {
                        self.open(wi, vec![p]);
                    }
                }
                Act::CloseTab { vid, doc, force } => {
                    let Some(wi) = self.win_index(vid) else {
                        continue;
                    };
                    let Some(ti) = self.windows[wi].tabs.iter().position(|t| t.id == doc) else {
                        continue;
                    };
                    if !force && self.windows[wi].tabs[ti].dirty {
                        self.windows[wi].active = ti;
                        self.windows[wi].confirm = Some(Confirm::CloseTab(doc));
                        continue;
                    }
                    self.close_tab_now(wi, ti);
                    if self.windows[wi].tabs.is_empty() && wi != 0 {
                        self.windows.remove(wi);
                    }
                }
                Act::CloseWindow(vid) => {
                    let Some(wi) = self.win_index(vid) else {
                        continue;
                    };
                    while !self.windows[wi].tabs.is_empty() {
                        self.close_tab_now(wi, 0);
                    }
                    if wi == 0 {
                        // Closing the main window while others are open: it adopts the next window.
                        if self.windows.len() > 1 {
                            let other = self.windows.remove(1);
                            if let Some(r) = other.outer {
                                ctx.send_viewport_cmd_to(
                                    ViewportId::ROOT,
                                    ViewportCommand::OuterPosition(r.min),
                                );
                                ctx.send_viewport_cmd_to(
                                    ViewportId::ROOT,
                                    ViewportCommand::InnerSize(r.size()),
                                );
                            }
                            self.windows[0].tabs = other.tabs;
                            self.windows[0].active = other.active;
                        } else {
                            ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Close);
                        }
                    } else {
                        self.windows.remove(wi);
                    }
                }
                Act::PendingDrop { doc, from, global } => {
                    self.pending_drop = Some(PendingDrop {
                        doc,
                        from,
                        at: ctx.input(|i| i.time),
                        global,
                    });
                    ctx.request_repaint();
                }
                Act::MoveTab { doc, from, to, pos } => {
                    let Some(fi) = self.win_index(from) else {
                        continue;
                    };
                    let Some(ti) = self.windows[fi].tabs.iter().position(|t| t.id == doc) else {
                        continue;
                    };
                    if to.is_none() && self.windows[fi].tabs.len() == 1 {
                        continue; // the last tab of a window doesn't tear off; it is the window
                    }
                    let size = self.windows[fi]
                        .outer
                        .map(|r| r.size())
                        .unwrap_or(vec2(1100.0, 780.0));
                    let tab = self.windows[fi].tabs.remove(ti);
                    {
                        let w = &mut self.windows[fi];
                        if w.active >= w.tabs.len() || ti < w.active {
                            w.active = w.active.saturating_sub(1);
                        }
                    }
                    let dest = match to.and_then(|v| self.win_index(v)) {
                        Some(di) => di,
                        None => {
                            let vid = self.new_window_id();
                            let mut win = Window::new(vid);
                            win.spawn = Some((
                                pos.map(|p| p - vec2(60.0, 18.0))
                                    .unwrap_or(pos2(120.0, 120.0)),
                                size,
                            ));
                            self.windows.push(win);
                            self.windows.len() - 1
                        }
                    };
                    let dvid = self.windows[dest].vid;
                    self.windows[dest].tabs.push(tab);
                    self.windows[dest].active = self.windows[dest].tabs.len() - 1;
                    ctx.send_viewport_cmd_to(dvid, ViewportCommand::Focus);
                    // eframe creates new native windows at the start of the next frame: make sure there is one.
                    ctx.request_repaint_of(ViewportId::ROOT);
                    ctx.request_repaint_of(dvid);
                    if self.windows[fi].tabs.is_empty() && fi != 0 {
                        self.windows.remove(fi);
                    }
                }
            }
        }
    }

    fn session(&mut self) -> Session {
        let windows = self
            .windows
            .iter()
            .map(|w| SavedWindow {
                tabs: w
                    .tabs
                    .iter()
                    .map(|t| Recent {
                        path: t.path.clone(),
                        page: t.current_page,
                        zoom: t.fit.is_none().then_some(t.zoom),
                    })
                    .collect(),
                active: w.active,
                rect: w.outer.map(|r| [r.min.x, r.min.y, r.width(), r.height()]),
            })
            .collect();
        Session {
            settings: self.settings.clone(),
            recents: self.recents.clone(),
            windows,
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let children: Vec<(ViewportId, ViewportBuilder)> = {
            let mut sh = self.shared.lock().unwrap();
            if sh.gpu_name.is_empty() {
                if let Some(rs) = frame.wgpu_render_state() {
                    let i = rs.adapter.get_info();
                    sh.gpu_name = format!("{} ({:?})", i.name, i.backend);
                    if sh.stats_log {
                        let all: Vec<String> = rs
                            .available_adapters
                            .iter()
                            .map(|a| {
                                format!("{} [{:?}]", a.get_info().name, a.get_info().device_type)
                            })
                            .collect();
                        eprintln!("pastel-stats gpu={} available={:?}", sh.gpu_name, all);
                    }
                }
            }
            window_ui(&mut sh, ViewportId::ROOT, ui);
            *sh.viewports.lock().unwrap() = sh.windows.iter().map(|w| w.vid).collect();
            sh.windows
                .iter()
                .skip(1)
                .map(|w| {
                    let mut b = ViewportBuilder::default()
                        .with_title(w.title.clone())
                        .with_app_id("pastel-pdf") // the icon is inherited from the root window
                        .with_min_inner_size([480.0, 360.0])
                        .with_drag_and_drop(true)
                        .with_decorations(decorated(&sh.settings));
                    if let Some((pos, size)) = w.spawn {
                        b = b.with_position(pos).with_inner_size(size);
                    }
                    (w.vid, b)
                })
                .collect()
        };
        for (vid, builder) in children {
            let shared = self.shared.clone();
            ctx.show_viewport_deferred(vid, builder, move |ui, _| {
                let mut sh = shared.lock().unwrap();
                window_ui(&mut sh, vid, ui);
            });
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let mut sh = self.shared.lock().unwrap();
        let tabs: Vec<_> = sh
            .windows
            .iter()
            .flat_map(|w| w.tabs.iter())
            .map(|t| (t.path.clone(), t.current_page, t.fit, t.zoom, t.is_ready()))
            .collect();
        for (path, page, fit, zoom, ready) in tabs {
            if ready {
                sh.recents.retain(|r| r.path != path);
                sh.recents.insert(
                    0,
                    Recent {
                        path,
                        page,
                        zoom: fit.is_none().then_some(zoom),
                    },
                );
            }
        }
        sh.recents.truncate(12);
        if let Ok(s) = serde_json::to_string(&sh.session()) {
            storage.set_string("session", s);
        }
    }

    fn clear_color(&self, v: &egui::Visuals) -> [f32; 4] {
        v.extreme_bg_color.to_normalized_gamma_f32()
    }
}

// -------------------------------------------------------------------- one window

fn window_ui(sh: &mut Shared, vid: ViewportId, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    // Frame-rate limit: wait until (interval − 1 ms) after the previous frame. With vsync the
    // frame then lands on the next vblank, so pacing stays even: a 120 limit gives 120 fps on a
    // 120 Hz screen, 100 on 200 Hz, 82 on 165 Hz. Covers every repaint source; idle stays idle.
    if sh.settings.max_fps > 0 {
        let interval = std::time::Duration::from_secs_f64(1.0 / sh.settings.max_fps as f64)
            .saturating_sub(std::time::Duration::from_millis(1));
        if let Some(last) = sh.last_frame.get(&vid) {
            let elapsed = last.elapsed();
            if elapsed < interval {
                std::thread::sleep(interval - elapsed);
            }
        }
        sh.last_frame.insert(vid, std::time::Instant::now());
    }
    sh.drain(&ctx);
    let dark = match sh.settings.appearance {
        Appearance::Light => false,
        Appearance::Dark => true,
        Appearance::System => ctx.system_theme() == Some(egui::Theme::Dark),
    };
    let pal = theme::pal(sh.settings.theme, dark);
    if sh.applied_theme != Some((sh.settings.theme, dark)) {
        theme::apply(&ctx, &pal, dark);
        sh.applied_theme = Some((sh.settings.theme, dark));
    }
    let Some(wi) = sh.win_index(vid) else { return };
    let mut acts: Vec<Act> = vec![];

    // Messages from a second launch ("open with Pastel", or a newer version taking over).
    if vid == ViewportId::ROOT {
        let unsaved = sh.windows.iter().flat_map(|w| w.tabs.iter()).any(|t| t.has_unsaved());
        crate::UNSAVED.store(unsaved, std::sync::atomic::Ordering::Relaxed);
        let mut paths = vec![];
        for msg in sh.ipc.try_iter().collect::<Vec<_>>() {
            match msg {
                crate::Ipc::Open(p) => paths.push(p),
                crate::Ipc::Quit => {
                    // A newer version is starting: exit (eframe saves the session) so it can take over.
                    sh.quitting = true;
                    ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Close);
                }
                crate::Ipc::Updated(v) => {
                    if let Some(t) = sh.windows[wi].tab() {
                        t.toast = Some((format!("Pastel {v} is installed. Save, then restart Pastel to use it."), ctx.input(|i| i.time) + 6.0)); // shown ~8 s
                    }
                }
            }
        }
        if !paths.is_empty() {
            acts.push(Act::Open(vid, paths));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
        }
    }
    let dropped: Vec<PathBuf> = ctx.input(|i| {
        i.raw
            .dropped_files
            .iter()
            .map(|f| f.path().to_path_buf())
            .filter(|p| is_pdf(p))
            .collect()
    });
    if !dropped.is_empty() {
        acts.push(Act::Open(vid, dropped));
    }
    let (info, time, dt) = ctx.input(|i| (i.viewport().clone(), i.time, i.unstable_dt));
    sh.fps = sh.fps * 0.9 + (1.0 / dt.max(1e-4)) * 0.1;
    if sh.stats_log && vid == ViewportId::ROOT {
        // Counts real frames only (no forced repaint), so idle shows as silence.
        sh.frames += 1;
        if time - sh.stats_logged_at >= 1.0 {
            let pending: usize = sh
                .windows
                .iter()
                .flat_map(|w| w.tabs.iter())
                .map(|t| t.debug_pending())
                .sum();
            let causes: Vec<String> = ctx
                .repaint_causes()
                .iter()
                .map(|c| format!("{c:?}"))
                .collect();
            eprintln!(
                "pastel-stats frames={} in {:.1}s fps={:.1} pending={} causes={:?}",
                sh.frames,
                time - sh.stats_logged_at,
                sh.fps,
                pending,
                causes
            );
            sh.stats_logged_at = time;
            sh.frames = 0;
        }
    }
    sh.windows[wi].outer = info.outer_rect.or(sh.windows[wi].outer);
    sh.windows[wi].inner = info.inner_rect;
    let inner_min = info.inner_rect.map(|r| r.min);
    let deco = decorated(&sh.settings);
    if sh.windows[wi].decorated != Some(deco) {
        ctx.send_viewport_cmd(ViewportCommand::Decorations(deco));
        sh.windows[wi].decorated = Some(deco);
    }
    let maximized = info.maximized.unwrap_or(false);
    if !deco && !maximized && !info.fullscreen.unwrap_or(false) {
        resize_edges(&ctx);
    }

    // Resolve a tab dropped outside its window.
    if let Some(pd) = &sh.pending_drop {
        let hover = ctx.input(|i| i.pointer.hover_pos());
        if pd.from != vid && hover.is_some() {
            acts.push(Act::MoveTab {
                doc: pd.doc,
                from: pd.from,
                to: Some(vid),
                pos: None,
            });
            sh.pending_drop = None;
        } else if (pd.from == vid || sh.win_index(pd.from).is_none()) && time - pd.at > 0.3 {
            acts.push(Act::MoveTab {
                doc: pd.doc,
                from: pd.from,
                to: None,
                pos: pd.global,
            });
            sh.pending_drop = None;
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(60));
        }
    }

    shortcuts(sh, wi, vid, &ctx, &mut acts);

    let other_strips: Vec<(ViewportId, Rect)> = sh
        .windows
        .iter()
        .filter(|w| w.vid != vid)
        .filter_map(|w| w.inner.map(|r| (w.vid, r)))
        .collect();
    let n_windows = sh.windows.len();
    let quitting = sh.quitting;
    let window_ids: Vec<ViewportId> = sh.windows.iter().map(|w| w.vid).collect();
    let gpu_bytes: usize = sh
        .windows
        .iter()
        .flat_map(|w| w.tabs.iter())
        .map(|t| t.gpu_bytes())
        .sum();
    let Shared {
        windows,
        tx,
        settings,
        recents,
        drag,
        fps,
        usage,
        gpu_name,
        ..
    } = sh;
    let mut panel = SettingsPanel {
        usage,
        gpu_name,
        gpu_bytes,
        dark,
    };
    let win = &mut windows[wi];

    // Window title
    let title = match win.tabs.get(win.active) {
        Some(t) => format!("{}{} — Pastel", if t.dirty { "• " } else { "" }, t.title),
        None => "Pastel".to_string(),
    };
    if title != win.title {
        win.title = title.clone();
        if vid == ViewportId::ROOT {
            ctx.send_viewport_cmd(ViewportCommand::Title(title));
        }
    }

    let chrome = (!deco).then_some(maximized); // Some(maximized) = we draw the window controls
    let tab_ctx = TabStripCtx {
        vid,
        inner_min,
        other_strips: &other_strips,
        n_windows,
        window_ids: &window_ids,
        chrome,
    };
    if !settings.vertical {
        Panel::top(Id::unique(("strip", vid)))
            .exact_size(40.0)
            .frame(Frame::NONE.fill(pal.strip).inner_margin(Margin {
                left: 8,
                right: 8,
                top: 6,
                bottom: 0,
            }))
            .show(ui, |ui| tab_strip(ui, win, drag, &tab_ctx, &pal, &mut acts));
    }
    Panel::top(Id::unique(("bar", vid)))
        .exact_size(46.0)
        .frame(
            Frame::NONE
                .fill(pal.surface)
                .inner_margin(Margin::symmetric(8, 5))
                .stroke(Stroke::new(1.0, pal.border)),
        )
        .show(ui, |ui| {
            toolbar(
                ui,
                win,
                tx,
                settings,
                &mut panel,
                &pal,
                vid,
                time,
                if settings.vertical { chrome } else { None },
            )
        });

    if settings.vertical {
        let w = ctx.animate_value_with_time(
            Id::unique(("rail-w", vid)),
            if settings.rail { 56.0 } else { 236.0 },
            0.18,
        );
        Panel::left(Id::unique(("vtabs", vid)))
            .exact_size(w)
            .resizable(false)
            .frame(
                Frame::NONE
                    .fill(pal.strip)
                    .inner_margin(Margin::symmetric(8, 10)),
            )
            .show(ui, |ui| {
                vertical_tabs(ui, win, drag, settings, &tab_ctx, &pal, &mut acts)
            });
    }

    let has_doc = win.tab().is_some_and(|t| t.is_ready());
    if has_doc {
        let mut open = settings.sidebar;
        Panel::left(Id::unique(("contents", vid)))
            .default_size(236.0)
            .size_range(180.0..=420.0)
            .resizable(true)
            .frame(
                Frame::NONE
                    .fill(pal.surface)
                    .inner_margin(Margin::symmetric(8, 10))
                    .stroke(Stroke::new(1.0, pal.border)),
            )
            .show_collapsible(ui, &mut open, |ui| contents(ui, win, tx, settings, &pal));
        if open != settings.sidebar {
            settings.sidebar = open;
        }
    }

    egui::CentralPanel::default()
        .frame(Frame::NONE.fill(pal.well))
        .show(ui, |ui| {
            let active = win.active;
            for (i, t) in win.tabs.iter_mut().enumerate() {
                if i != active {
                    t.trim();
                }
            }
            match win.tabs.get_mut(active) {
                Some(tab) => {
                    let prefs = crate::view::Prefs {
                        scroll_speed: settings.scroll_speed,
                        smooth: settings.smooth,
                        cache_bytes: settings.cache_mb as usize * 1048576,
                    };
                    tab.canvas(ui, tx, &pal, prefs)
                }
                None => empty_state(ui, recents, vid, &pal, &mut acts),
            }
        });

    // Toast
    if let Some(tab) = win.tab() {
        if let Some((msg, at)) = tab.toast.clone() {
            if time - at < 2.2 {
                let c = tab.canvas_rect;
                Area::new(Id::unique(("toast", vid)))
                    .order(Order::Tooltip)
                    .fixed_pos(pos2(c.center().x, c.bottom() - 28.0))
                    .pivot(Align2::CENTER_BOTTOM)
                    .show(&ctx, |ui| {
                        Frame::new()
                            .fill(pal.text)
                            .corner_radius(10)
                            .inner_margin(Margin::symmetric(14, 8))
                            .show(ui, |ui| {
                                ui.label(RichText::new(msg).color(pal.app).size(13.0));
                            });
                    });
                ctx.request_repaint_after(std::time::Duration::from_millis(250));
            } else {
                tab.toast = None;
            }
        }
    }

    if settings.stats {
        Area::new(Id::unique(("stats", vid)))
            .order(Order::Tooltip)
            .fixed_pos(pos2(12.0, ctx.content_rect().bottom() - 30.0))
            .show(&ctx, |ui| {
                Frame::new()
                    .fill(pal.text)
                    .corner_radius(8)
                    .inner_margin(Margin::symmetric(10, 4))
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("{:.0} fps · {:.2} ms", fps, dt * 1000.0))
                                    .color(pal.app)
                                    .monospace()
                                    .size(12.0),
                            )
                            .extend(),
                        );
                    });
            });
        ctx.request_repaint();
    }

    // Close requests and the unsaved-changes prompt.
    if info.close_requested() {
        let dirty = win.tabs.iter().any(|t| t.dirty);
        if dirty {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            win.confirm = Some(Confirm::CloseWindow);
        } else if !quitting && (vid != ViewportId::ROOT || n_windows > 1) {
            if vid == ViewportId::ROOT {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            }
            acts.push(Act::CloseWindow(vid));
        }
    }
    if let Some(confirm) = win.confirm {
        let names: Vec<String> = match confirm {
            Confirm::CloseTab(id) => win
                .tabs
                .iter()
                .filter(|t| t.id == id)
                .map(|t| t.title.clone())
                .collect(),
            Confirm::CloseWindow => win
                .tabs
                .iter()
                .filter(|t| t.dirty)
                .map(|t| t.title.clone())
                .collect(),
        };
        let mut choice = None;
        egui::Modal::new(Id::unique(("confirm", vid))).show(&ctx, |ui| {
            ui.set_width(340.0);
            ui.label(RichText::new("Save your changes?").size(16.0).strong());
            ui.label(RichText::new(names.join(", ")).color(pal.sub));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new("Save").color(pal.on_accent))
                            .fill(pal.accent),
                    )
                    .clicked()
                {
                    choice = Some(1);
                }
                if ui.button("Don't save").clicked() {
                    choice = Some(2);
                }
                if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                    choice = Some(0);
                }
            });
        });
        if let Some(c) = choice {
            win.confirm = None;
            if c > 0 {
                let targets: Vec<DocId> = match confirm {
                    Confirm::CloseTab(id) => vec![id],
                    Confirm::CloseWindow => win.tabs.iter().map(|t| t.id).collect(),
                };
                for t in win
                    .tabs
                    .iter_mut()
                    .filter(|t| targets.contains(&t.id) && t.dirty)
                {
                    if c == 1 {
                        t.save(tx, None);
                    } else {
                        t.dirty = false;
                    }
                }
                win.close_when_saved = Some(confirm); // closed below, now or once Saved arrives
            }
        }
    }
    if let Some(confirm) = win.close_when_saved {
        let mine = |t: &&Tab| match confirm {
            Confirm::CloseTab(id) => t.id == id,
            Confirm::CloseWindow => true,
        };
        if win.tabs.iter().filter(mine).any(|t| t.save_failed) {
            win.close_when_saved = None; // the toast says why; the edits stay open
        } else if !win.tabs.iter().filter(mine).any(|t| t.dirty) {
            win.close_when_saved = None;
            acts.push(match confirm {
                Confirm::CloseTab(id) => Act::CloseTab { vid, doc: id, force: true },
                Confirm::CloseWindow => Act::CloseWindow(vid),
            });
        }
    }

    sh.apply(acts, &ctx);
}

fn is_pdf(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

fn pick_pdfs() -> Vec<PathBuf> {
    rfd::FileDialog::new()
        .add_filter("PDF documents", &["pdf", "PDF"])
        .pick_files()
        .unwrap_or_default()
}

fn shortcuts(
    sh: &mut Shared,
    wi: usize,
    vid: ViewportId,
    ctx: &egui::Context,
    acts: &mut Vec<Act>,
) {
    let cmd = Modifiers::COMMAND;
    let cs = Modifiers::COMMAND | Modifiers::SHIFT;
    let sc =
        |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k)));
    let tx = sh.tx.clone();
    if sc(cs, Key::T) {
        acts.push(Act::Reopen(vid));
    }
    if sc(cmd, Key::O) || sc(cmd, Key::T) {
        let p = pick_pdfs();
        if !p.is_empty() {
            acts.push(Act::Open(vid, p));
        }
    }
    let win = &mut sh.windows[wi];
    let n = win.tabs.len();
    if n > 0 {
        if sc(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab) {
            win.active = (win.active + n - 1) % n;
        } else if sc(Modifiers::CTRL, Key::Tab) {
            win.active = (win.active + 1) % n;
        }
    }
    if sc(cmd, Key::W) {
        if let Some(t) = win.tab() {
            acts.push(Act::CloseTab {
                vid,
                doc: t.id,
                force: false,
            });
        }
    }
    if sc(cs, Key::B) {
        if sh.settings.vertical {
            sh.settings.rail = !sh.settings.rail;
        } else {
            sh.settings.vertical = true;
        }
    }
    if sc(cmd, Key::B) {
        sh.settings.sidebar = !sh.settings.sidebar;
    }
    if sc(Modifiers::NONE, Key::F12) {
        sh.settings.stats = !sh.settings.stats;
    }
    let win = &mut sh.windows[wi];
    let Some(tab) = win.tab() else { return };
    if sc(cmd, Key::F) {
        tab.open_find();
    }
    if sc(Modifiers::NONE, Key::F5) || sc(cmd, Key::R) {
        tab.reload_now(&tx);
    }
    if sc(cs, Key::S) {
        if let Some(p) = rfd::FileDialog::new()
            .add_filter("PDF", &["pdf"])
            .set_file_name(&tab.title)
            .save_file()
        {
            tab.save(&tx, Some(p));
        }
    } else if sc(cmd, Key::S) {
        tab.save(&tx, None);
    }
    if sc(cs, Key::Z) || sc(cmd, Key::Y) {
        tab.redo(&tx);
    } else if sc(cmd, Key::Z) {
        tab.undo(&tx);
    }
    if sc(cmd, Key::CloseBracket) {
        tab.rotate();
    }
    if sc(cmd, Key::OpenBracket) {
        tab.rotate();
        tab.rotate();
        tab.rotate();
    }
}

// -------------------------------------------------------------------- tabs

struct TabStripCtx<'a> {
    vid: ViewportId,
    inner_min: Option<Pos2>,
    other_strips: &'a [(ViewportId, Rect)],
    n_windows: usize,
    window_ids: &'a [ViewportId],
    chrome: Option<bool>,
}

/// Shared drag logic for both tab layouts. `slot_at` maps a pointer position to a tab index
/// inside the strip, or None when the pointer has left the strip (tear-off).
fn handle_tab_drag(
    ui: &Ui,
    resp: &egui::Response,
    win: &mut Window,
    ti: usize,
    drag: &mut Option<Drag>,
    tc: &TabStripCtx,
    slot_at: impl Fn(Pos2) -> Option<usize>,
    pal: &Pal,
    acts: &mut Vec<Act>,
) {
    let doc = win.tabs[ti].id;
    if resp.drag_started() {
        *drag = Some(Drag {
            doc,
            outside: false,
            last: None,
        });
        win.active = ti;
    }
    let last = drag.as_ref().filter(|d| d.doc == doc).and_then(|d| d.last);
    let Some(p) = ui.ctx().pointer_latest_pos().or(last) else {
        if resp.drag_stopped() {
            *drag = None;
        }
        return;
    };
    if resp.dragged() {
        if let Some(d) = drag.as_mut().filter(|d| d.doc == doc) {
            d.last = Some(p);
            match slot_at(p) {
                Some(slot) => {
                    d.outside = false;
                    let slot = slot.min(win.tabs.len() - 1);
                    if slot != ti {
                        let t = win.tabs.remove(ti);
                        win.tabs.insert(slot, t);
                        win.active = slot;
                    }
                }
                None => d.outside = true,
            }
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            if d.outside {
                // Ghost label following the pointer.
                let title = &win.tabs[win.active].title;
                Area::new(Id::unique("tab-ghost"))
                    .order(Order::Tooltip)
                    .fixed_pos(p + vec2(14.0, 10.0))
                    .interactable(false)
                    .show(ui.ctx(), |ui| {
                        Frame::new()
                            .fill(pal.surface)
                            .corner_radius(10)
                            .stroke(Stroke::new(1.0, pal.border))
                            .inner_margin(Margin::symmetric(12, 7))
                            .show(ui, |ui| {
                                let hint = if win.tabs.len() > 1 {
                                    "New window · "
                                } else {
                                    ""
                                };
                                ui.label(RichText::new(format!("{hint}{title}")).size(13.0));
                            });
                    });
            }
        }
    }
    if resp.drag_stopped() {
        if drag.as_ref().is_some_and(|d| d.doc == doc && d.outside) {
            let global = tc.inner_min.map(|m| m + p.to_vec2());
            match global.and_then(|g| {
                tc.other_strips
                    .iter()
                    .find(|(_, r)| r.contains(g))
                    .map(|(v, _)| *v)
            }) {
                Some(target) => acts.push(Act::MoveTab {
                    doc,
                    from: tc.vid,
                    to: Some(target),
                    pos: None,
                }),
                None => acts.push(Act::PendingDrop {
                    doc,
                    from: tc.vid,
                    global,
                }),
            }
        }
        *drag = None;
    }
}

fn tab_menu(ui: &mut Ui, win: &Window, ti: usize, tc: &TabStripCtx, acts: &mut Vec<Act>) {
    let doc = win.tabs[ti].id;
    if win.tabs.len() > 1 && ui.button("Move to new window").clicked() {
        acts.push(Act::MoveTab {
            doc,
            from: tc.vid,
            to: None,
            pos: None,
        });
    }
    if tc.n_windows > 1 {
        for (n, v) in tc
            .window_ids
            .iter()
            .enumerate()
            .filter(|(_, v)| **v != tc.vid)
        {
            if ui.button(format!("Move to window {}", n + 1)).clicked() {
                acts.push(Act::MoveTab {
                    doc,
                    from: tc.vid,
                    to: Some(*v),
                    pos: None,
                });
            }
        }
    }
    ui.separator();
    if ui.button("Close tab").clicked() {
        acts.push(Act::CloseTab {
            vid: tc.vid,
            doc,
            force: false,
        });
    }
}

fn tab_strip(
    ui: &mut Ui,
    win: &mut Window,
    drag: &mut Option<Drag>,
    tc: &TabStripCtx,
    pal: &Pal,
    acts: &mut Vec<Act>,
) {
    let strip = ui.max_rect();
    win.strip = match tc.inner_min {
        Some(m) => strip.translate(m.to_vec2()),
        None => Rect::NOTHING,
    };
    // The whole strip (incl. the 6px top margin) moves the window; tabs added later sit on top of it.
    let full = Rect::from_min_max(
        pos2(strip.left() - 8.0, strip.top() - 6.0),
        pos2(strip.right() + 8.0, strip.bottom()),
    );
    let mut controls_w = 0.0;
    if let Some(maximized) = tc.chrome {
        window_drag_area(ui, full, maximized, tc.vid);
        controls_w = WINDOW_CONTROLS_W + 40.0; // + a drag gap after the last tab
        window_controls(
            ui,
            Rect::from_min_max(pos2(full.right() - WINDOW_CONTROLS_W, full.top()), full.max),
            maximized,
            pal,
        );
    }
    let n = win.tabs.len();
    let avail = strip.width() - 40.0 - controls_w;
    let tw = if n == 0 {
        0.0
    } else {
        (avail / n as f32).clamp(90.0, 230.0)
    };
    let h = strip.height();
    for ti in 0..n {
        if ti >= win.tabs.len() {
            break;
        }
        let rect = Rect::from_min_size(
            pos2(strip.left() + ti as f32 * tw, strip.top()),
            vec2(tw - 2.0, h),
        );
        let doc = win.tabs[ti].id;
        let resp = ui.interact(
            rect,
            Id::unique(("tab", tc.vid, doc)),
            Sense::click_and_drag(),
        );
        let active = ti == win.active;
        let bg = if active {
            pal.surface
        } else if resp.hovered() {
            pal.hover
        } else {
            Color32::TRANSPARENT
        };
        let p = ui.painter();
        p.rect_filled(
            rect,
            CornerRadius {
                nw: 10,
                ne: 10,
                sw: 0,
                se: 0,
            },
            bg,
        );
        icon(
            p,
            Rect::from_center_size(pos2(rect.left() + 18.0, rect.center().y), vec2(15.0, 15.0)),
            Icon::Doc,
            if active { pal.accent } else { pal.sub },
        );
        let close =
            Rect::from_center_size(pos2(rect.right() - 16.0, rect.center().y), vec2(22.0, 22.0));
        let text_rect = Rect::from_min_max(
            pos2(rect.left() + 32.0, rect.top()),
            pos2(close.left() - 4.0, rect.bottom()),
        );
        let t = &win.tabs[ti];
        let label = format!("{}{}", if t.dirty { "• " } else { "" }, t.title);
        let galley = p.layout_no_wrap(
            label,
            FontId::proportional(13.0),
            if active { pal.text } else { pal.sub },
        );
        p.with_clip_rect(text_rect).galley(
            pos2(text_rect.left(), rect.center().y - galley.size().y / 2.0),
            galley,
            pal.text,
        );
        let close_resp = ui.interact(close, Id::unique(("tabx", tc.vid, doc)), Sense::click());
        if active || resp.hovered() || close_resp.hovered() {
            if close_resp.hovered() {
                ui.painter().rect_filled(close, 6, pal.active);
            }
            icon(ui.painter(), close.shrink(5.0), Icon::Close, pal.sub);
        }
        if close_resp.clicked() || resp.middle_clicked() {
            acts.push(Act::CloseTab {
                vid: tc.vid,
                doc,
                force: false,
            });
        } else if resp.clicked() {
            win.active = ti;
        }
        let resp = resp.on_hover_text(win.tabs[ti].path.display().to_string());
        resp.context_menu(|ui| tab_menu(ui, win, ti, tc, acts));
        let left = strip.left();
        handle_tab_drag(
            ui,
            &resp,
            win,
            ti,
            drag,
            tc,
            |p| {
                (p.y > strip.top() - 30.0 && p.y < strip.bottom() + 30.0)
                    .then(|| ((p.x - left) / tw).max(0.0) as usize)
            },
            pal,
            acts,
        );
    }
    let plus = Rect::from_min_size(
        pos2(strip.left() + n as f32 * tw + 4.0, strip.top() + 2.0),
        vec2(30.0, 30.0),
    );
    let r = ui
        .put(plus, |ui: &mut Ui| {
            icon_button(ui, Icon::Plus, false, pal, 30.0)
        })
        .on_hover_text("Open a PDF (Ctrl+T)");
    if r.clicked() {
        let p = pick_pdfs();
        if !p.is_empty() {
            acts.push(Act::Open(tc.vid, p));
        }
    }
}

fn vertical_tabs(
    ui: &mut Ui,
    win: &mut Window,
    drag: &mut Option<Drag>,
    settings: &mut Settings,
    tc: &TabStripCtx,
    pal: &Pal,
    acts: &mut Vec<Act>,
) {
    let panel = ui.max_rect();
    win.strip = match tc.inner_min {
        Some(m) => panel.translate(m.to_vec2()),
        None => Rect::NOTHING,
    };
    let rail = panel.width() < 120.0;
    ui.horizontal(|ui| {
        if !rail {
            ui.add_space(6.0);
            ui.label(RichText::new("Tabs").size(12.0).strong().color(pal.sub));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let r = icon_button(
                ui,
                if settings.rail {
                    Icon::ChevR
                } else {
                    Icon::ChevL
                },
                false,
                pal,
                28.0,
            )
            .on_hover_text(if settings.rail {
                "Expand (Ctrl+Shift+B)"
            } else {
                "Collapse (Ctrl+Shift+B)"
            });
            if r.clicked() {
                settings.rail = !settings.rail;
            }
        });
    });
    ui.add_space(4.0);
    let row_h = if rail { 40.0 } else { 46.0 };
    let top = ui.cursor().top();
    let n = win.tabs.len();
    for ti in 0..n {
        if ti >= win.tabs.len() {
            break;
        }
        let rect = Rect::from_min_size(
            pos2(panel.left(), top + ti as f32 * (row_h + 2.0)),
            vec2(panel.width(), row_h),
        );
        let doc = win.tabs[ti].id;
        let resp = ui.interact(
            rect,
            Id::unique(("vtab", tc.vid, doc)),
            Sense::click_and_drag(),
        );
        let active = ti == win.active;
        let p = ui.painter();
        if active {
            p.rect_filled(rect.translate(vec2(0.0, 1.0)), 10, pal.shadow);
            p.rect_filled(rect, 10, pal.surface);
        } else if resp.hovered() {
            p.rect_filled(rect, 10, pal.hover);
        }
        let t = &win.tabs[ti];
        let ic_rect = if rail {
            Rect::from_center_size(rect.center(), vec2(18.0, 18.0))
        } else {
            Rect::from_center_size(pos2(rect.left() + 18.0, rect.center().y), vec2(17.0, 17.0))
        };
        icon(
            p,
            ic_rect,
            Icon::Doc,
            if active { pal.accent } else { pal.sub },
        );
        if t.dirty {
            p.circle_filled(ic_rect.right_top() + vec2(1.0, 1.0), 3.0, pal.cur);
        }
        let mut close_hit = false;
        if !rail {
            let close = Rect::from_center_size(
                pos2(rect.right() - 16.0, rect.center().y),
                vec2(22.0, 22.0),
            );
            let text_rect = Rect::from_min_max(
                pos2(rect.left() + 34.0, rect.top()),
                pos2(close.left() - 4.0, rect.bottom()),
            );
            let g1 = p.layout_no_wrap(
                t.title.clone(),
                FontId::proportional(13.0),
                if active { pal.text } else { pal.sub },
            );
            let sub = if t.is_ready() {
                format!("{} pages", t.page_count())
            } else {
                "Loading…".into()
            };
            let g2 = p.layout_no_wrap(sub, FontId::proportional(11.5), pal.sub);
            let pc = p.with_clip_rect(text_rect);
            pc.galley(
                pos2(text_rect.left(), rect.center().y - g1.size().y + 1.0),
                g1,
                pal.text,
            );
            pc.galley(pos2(text_rect.left(), rect.center().y + 2.0), g2, pal.sub);
            let cr = ui.interact(close, Id::unique(("vtabx", tc.vid, doc)), Sense::click());
            if active || resp.hovered() || cr.hovered() {
                if cr.hovered() {
                    ui.painter().rect_filled(close, 6, pal.active);
                }
                icon(ui.painter(), close.shrink(5.0), Icon::Close, pal.sub);
            }
            close_hit = cr.clicked();
        }
        if close_hit || resp.middle_clicked() {
            acts.push(Act::CloseTab {
                vid: tc.vid,
                doc,
                force: false,
            });
        } else if resp.clicked() {
            win.active = ti;
        }
        let resp = resp.on_hover_text(win.tabs[ti].title.clone());
        resp.context_menu(|ui| tab_menu(ui, win, ti, tc, acts));
        let step = row_h + 2.0;
        handle_tab_drag(
            ui,
            &resp,
            win,
            ti,
            drag,
            tc,
            |p| {
                (p.x > panel.left() - 30.0 && p.x < panel.right() + 40.0)
                    .then(|| ((p.y - top) / step).max(0.0) as usize)
            },
            pal,
            acts,
        );
    }
    let new_rect = Rect::from_min_size(
        pos2(panel.left(), top + n as f32 * (row_h + 2.0) + 4.0),
        vec2(panel.width(), 36.0),
    );
    let r = ui.interact(new_rect, Id::unique(("vnew", tc.vid)), Sense::click());
    if r.hovered() {
        ui.painter().rect_filled(new_rect, 10, pal.hover);
    }
    let ic = if rail {
        Rect::from_center_size(new_rect.center(), vec2(16.0, 16.0))
    } else {
        Rect::from_center_size(
            pos2(new_rect.left() + 18.0, new_rect.center().y),
            vec2(16.0, 16.0),
        )
    };
    icon(ui.painter(), ic, Icon::Plus, pal.sub);
    if !rail {
        ui.painter().text(
            pos2(new_rect.left() + 34.0, new_rect.center().y),
            Align2::LEFT_CENTER,
            "Open PDF",
            FontId::proportional(13.0),
            pal.sub,
        );
    }
    if r.on_hover_text("Open a PDF (Ctrl+T)").clicked() {
        let p = pick_pdfs();
        if !p.is_empty() {
            acts.push(Act::Open(tc.vid, p));
        }
    }
}

// -------------------------------------------------------------------- window chrome

const WINDOW_CONTROLS_W: f32 = 3.0 * 44.0;

fn decorated(s: &Settings) -> bool {
    // ponytail: macOS keeps native traffic lights (custom ones belong on the left there).
    s.system_titlebar || cfg!(target_os = "macos")
}

/// Empty title-bar space: drag moves the window, double-click maximizes.
fn window_drag_area(ui: &mut Ui, rect: Rect, maximized: bool, vid: ViewportId) {
    let r = ui.interact(
        rect,
        Id::unique(("window-drag", vid)),
        Sense::click_and_drag(),
    );
    if r.double_clicked() {
        ui.ctx()
            .send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    } else if r.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
}

/// Minimize / maximize / close, filling `rect` (full title-bar height, flush right).
fn window_controls(ui: &mut Ui, rect: Rect, maximized: bool, pal: &Pal) {
    let w = rect.width() / 3.0;
    let buttons = [
        (Icon::WinMin, "Minimize", ViewportCommand::Minimized(true)),
        (
            if maximized {
                Icon::WinRestore
            } else {
                Icon::WinMax
            },
            if maximized { "Restore" } else { "Maximize" },
            ViewportCommand::Maximized(!maximized),
        ),
        (Icon::Close, "Close", ViewportCommand::Close),
    ];
    for (n, (ic, tip, cmd)) in buttons.into_iter().enumerate() {
        let r = Rect::from_min_size(
            pos2(rect.left() + n as f32 * w, rect.top()),
            vec2(w, rect.height()),
        );
        let resp = ui
            .interact(r, ui.scope_id().with(("winctl", n)), Sense::click())
            .on_hover_text(tip);
        let close = n == 2;
        let (bg, fg) = match (resp.hovered(), close) {
            (true, true) => (Color32::from_rgb(0xE0, 0x6C, 0x75), Color32::WHITE),
            (true, false) => (pal.hover, pal.text),
            _ => (Color32::TRANSPARENT, pal.sub),
        };
        ui.painter().rect_filled(r, 0, bg);
        icon(
            ui.painter(),
            Rect::from_center_size(r.center(), vec2(15.0, 15.0)),
            ic,
            fg,
        );
        if resp.clicked() {
            ui.ctx().send_viewport_cmd(cmd);
        }
    }
}

/// 6px resize borders for the undecorated window.
fn resize_edges(ctx: &egui::Context) {
    use egui::{CursorIcon as C, ResizeDirection as D};
    let Some(p) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let r = ctx.content_rect();
    let m = 6.0;
    let (l, rt, t, b) = (
        p.x < r.left() + m,
        p.x > r.right() - m,
        p.y < r.top() + m,
        p.y > r.bottom() - m,
    );
    let (dir, cursor) = match (l, rt, t, b) {
        (true, _, true, _) => (D::NorthWest, C::ResizeNorthWest),
        (_, true, true, _) => (D::NorthEast, C::ResizeNorthEast),
        (true, _, _, true) => (D::SouthWest, C::ResizeSouthWest),
        (_, true, _, true) => (D::SouthEast, C::ResizeSouthEast),
        (true, ..) => (D::West, C::ResizeWest),
        (_, true, ..) => (D::East, C::ResizeEast),
        (_, _, true, _) => (D::North, C::ResizeNorth),
        (_, _, _, true) => (D::South, C::ResizeSouth),
        _ => return,
    };
    ctx.set_cursor_icon(cursor);
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
    }
}

// -------------------------------------------------------------------- toolbar

fn sep(ui: &mut Ui, pal: &Pal) {
    let (r, _) = ui.allocate_exact_size(vec2(9.0, 22.0), Sense::hover());
    ui.painter().line_segment(
        [r.center_top(), r.center_bottom()],
        Stroke::new(1.0, pal.border),
    );
}

fn swatch_menu(
    ui: &mut Ui,
    resp: &egui::Response,
    colors: &[(&str, Color32)],
    selected: &mut usize,
    width: Option<&mut f32>,
    text_only: Option<&mut bool>,
    pal: &Pal,
) {
    egui::Popup::menu(resp).show(|ui| {
        ui.horizontal(|ui| {
            for (n, (name, c)) in colors.iter().enumerate() {
                let (r, s) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
                ui.painter().circle_filled(r.center(), 10.0, *c);
                if n == *selected {
                    ui.painter()
                        .circle_stroke(r.center(), 12.5, Stroke::new(1.5, pal.text));
                }
                if s.on_hover_text(*name).clicked() {
                    *selected = n;
                }
            }
        });
        if let Some(w) = width {
            ui.add(egui::Slider::new(w, 0.5..=8.0).text("Thickness"));
        }
        if let Some(t) = text_only {
            ui.checkbox(t, "Text only")
                .on_hover_text("On: highlights snap to text. Off: a freehand marker, for scans and images.");
        }
    });
    let _ = ui;
}

#[allow(clippy::too_many_arguments)]
fn toolbar(
    ui: &mut Ui,
    win: &mut Window,
    tx: &Sender<Cmd>,
    settings: &mut Settings,
    panel: &mut SettingsPanel,
    pal: &Pal,
    vid: ViewportId,
    now: f64,
    chrome: Option<bool>,
) {
    const B: f32 = 34.0;
    if let Some(maximized) = chrome {
        // Vertical tabs: the toolbar is the top edge, so it carries the window controls.
        let bar = ui.max_rect().expand2(vec2(8.0, 5.0));
        window_drag_area(ui, bar, maximized, vid);
        window_controls(
            ui,
            Rect::from_min_max(pos2(bar.right() - WINDOW_CONTROLS_W, bar.top()), bar.max),
            maximized,
            pal,
        );
    }
    let right_pad = if chrome.is_some() {
        WINDOW_CONTROLS_W + 4.0
    } else {
        0.0
    };
    ui.horizontal_centered(|ui| {
        ui.set_max_width(ui.available_width() - right_pad);
        ui.spacing_mut().item_spacing.x = 2.0;
        if icon_button(ui, Icon::Sidebar, settings.sidebar, pal, B)
            .on_hover_text("Contents (Ctrl+B)")
            .clicked()
        {
            settings.sidebar = !settings.sidebar;
        }
        if icon_button(
            ui,
            if settings.vertical {
                Icon::HTabs
            } else {
                Icon::VTabs
            },
            false,
            pal,
            B,
        )
        .on_hover_text(if settings.vertical {
            "Horizontal tabs"
        } else {
            "Vertical tabs"
        })
        .clicked()
        {
            settings.vertical = !settings.vertical;
        }
        let Some(tab) = win.tabs.get_mut(win.active).filter(|t| t.is_ready()) else {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                settings_button(ui, settings, panel, pal);
                theme_toggle(ui, settings, panel.dark, pal);
            });
            return;
        };

        // centered group: page box + zoom + view
        let center_w = 380.0;
        let left_used = ui.min_rect().width();
        ui.add_space(((ui.max_rect().width() - center_w) / 2.0 - left_used).max(8.0));

        let id = ui.scope_id().with(("page", vid));
        let has_focus = ui.memory(|m| m.has_focus(id));
        if !has_focus {
            tab.page_input = (tab.current_page + 1).to_string();
        }
        let te = ui.add(
            TextEdit::singleline(&mut tab.page_input)
                .id(id)
                .desired_width(40.0)
                .align(Align2::CENTER_CENTER)
                .margin(Margin::symmetric(4, 4)),
        );
        if te.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            if let Ok(n) = tab.page_input.trim().parse::<u32>() {
                tab.goto(n.clamp(1, tab.page_count().max(1) as u32) - 1);
            }
        }
        ui.label(
            RichText::new(format!("/ {}", tab.page_count()))
                .color(pal.sub)
                .size(13.0),
        );
        sep(ui, pal);
        if icon_button(ui, Icon::Minus, false, pal, B)
            .on_hover_text("Zoom out (Ctrl −)")
            .clicked()
        {
            tab.zoom_step(-1.0, now);
        }
        let zr = ui.add(
            egui::Button::new(RichText::new(format!("{:.0}%", tab.zoom * 100.0)).size(13.0))
                .frame(false)
                .min_size(vec2(54.0, 30.0)),
        );
        egui::Popup::menu(&zr).show(|ui| {
            if ui.button("Fit width").clicked() {
                tab.fit = Some(Fit::Width);
            }
            if ui.button("Fit page").clicked() {
                tab.fit = Some(Fit::Page);
            }
            ui.separator();
            for z in [50, 75, 100, 125, 150, 200, 300, 400] {
                if ui.button(format!("{z}%")).clicked() {
                    tab.fit = None;
                    tab.set_zoom(z as f32 / 100.0, None, now);
                }
            }
        });
        if icon_button(ui, Icon::Plus, false, pal, B)
            .on_hover_text("Zoom in (Ctrl +)")
            .clicked()
        {
            tab.zoom_step(1.0, now);
        }
        // Fit menu (Edge-style): the icon shows the current mode.
        let fit_icon = if tab.fit == Some(Fit::Page) { Icon::FitPage } else { Icon::Fit };
        let fit_r = icon_button(ui, fit_icon, tab.fit.is_some(), pal, B).on_hover_text("Fit");
        egui::Popup::menu(&fit_r).show(|ui| {
            ui.set_min_width(170.0);
            for (label, fit, ic) in [("Fit to width", Some(Fit::Width), Icon::Fit), ("Fit to page", Some(Fit::Page), Icon::FitPage), ("Actual size (100%)", None, Icon::Doc)] {
                let selected = if fit.is_some() { tab.fit == fit } else { tab.fit.is_none() && (tab.zoom - 1.0).abs() < 0.001 };
                let r = ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                    icon(ui.painter(), rect, ic, if selected { pal.accent } else { pal.sub });
                    ui.add(egui::Button::selectable(selected, label).frame_when_inactive(false))
                });
                if r.inner.clicked() {
                    tab.fit = fit;
                    if fit.is_none() {
                        tab.set_zoom(1.0, None, now);
                    }
                    ui.close();
                }
            }
        });
        if icon_button(ui, Icon::Rotate, false, pal, B)
            .on_hover_text("Rotate (Ctrl+])")
            .clicked()
        {
            tab.rotate();
        }
        if icon_button(ui, Icon::TwoPage, tab.two_page, pal, B)
            .on_hover_text("Two-page view")
            .clicked()
        {
            tab.toggle_two_page();
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            settings_button(ui, settings, panel, pal);
            theme_toggle(ui, settings, panel.dark, pal);
            if icon_button(ui, Icon::Save, tab.dirty, pal, B)
                .on_hover_text("Save (Ctrl+S)")
                .clicked()
            {
                tab.save(tx, None);
            }
            if icon_button(ui, Icon::Search, tab.find.open, pal, B)
                .on_hover_text("Find (Ctrl+F)")
                .clicked()
            {
                if tab.find.open {
                    tab.close_find();
                } else {
                    tab.open_find();
                }
            }
            sep(ui, pal);
            ui.add_enabled_ui(tab.can_redo(), |ui| {
                if icon_button(ui, Icon::Redo, false, pal, B)
                    .on_hover_text("Redo (Ctrl+Y)")
                    .clicked()
                {
                    tab.redo(tx);
                }
            });
            ui.add_enabled_ui(tab.can_undo(), |ui| {
                if icon_button(ui, Icon::Undo, false, pal, B)
                    .on_hover_text("Undo (Ctrl+Z)")
                    .clicked()
                {
                    tab.undo(tx);
                }
            });
            sep(ui, pal);
            let mut tool_btn = |ui: &mut Ui, ic: Icon, tool: Tool, tip: &str| {
                let r = icon_button(ui, ic, tab.tool == tool, pal, B).on_hover_text(tip);
                if r.clicked() {
                    tab.tool = if tab.tool == tool { Tool::Select } else { tool };
                }
                r
            };
            tool_btn(ui, Icon::Note, Tool::Note, "Add note");
            tool_btn(ui, Icon::Eraser, Tool::Eraser, "Erase annotations");
            let chev = icon_button(ui, Icon::ChevDown, false, pal, 18.0)
                .on_hover_text("Pen color & thickness");
            let pen = tool_btn(ui, Icon::Pen, Tool::Pen, "Draw");
            ui.painter().line_segment(
                [
                    pen.rect.center_bottom() + vec2(-6.0, -5.0),
                    pen.rect.center_bottom() + vec2(6.0, -5.0),
                ],
                Stroke::new(3.0, theme::INK[tab.ink_color].1),
            );
            swatch_menu(
                ui,
                &chev,
                &theme::INK,
                &mut tab.ink_color,
                Some(&mut tab.ink_width),
                None,
                pal,
            );
            let chev =
                icon_button(ui, Icon::ChevDown, false, pal, 18.0).on_hover_text("Highlight color");
            let hl = tool_btn(ui, Icon::Highlight, Tool::Highlight, "Highlight");
            ui.painter().line_segment(
                [
                    hl.rect.center_bottom() + vec2(-6.0, -5.0),
                    hl.rect.center_bottom() + vec2(6.0, -5.0),
                ],
                Stroke::new(3.0, theme::HL[tab.hl_color].1),
            );
            swatch_menu(ui, &chev, &theme::HL, &mut tab.hl_color, None, Some(&mut tab.hl_text_only), pal);
        });
    });
}

fn theme_toggle(ui: &mut Ui, settings: &mut Settings, dark: bool, pal: &Pal) {
    let r = icon_button(
        ui,
        if dark { Icon::Sun } else { Icon::Moon },
        false,
        pal,
        34.0,
    )
    .on_hover_text(if dark { "Light" } else { "Dark" });
    if r.clicked() {
        settings.appearance = if dark {
            Appearance::Light
        } else {
            Appearance::Dark
        };
    }
}

struct SettingsPanel<'a> {
    usage: &'a mut Usage,
    gpu_name: &'a str,
    gpu_bytes: usize,
    dark: bool,
}

// ---- settings widgets -------------------------------------------------------

/// A rounded group of rows.
fn card<R>(ui: &mut Ui, pal: &Pal, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(pal.app)
        .corner_radius(12)
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

fn group_title(ui: &mut Ui, title: &str, pal: &Pal) {
    ui.add_space(10.0);
    ui.label(RichText::new(title).size(12.0).strong().color(pal.sub));
    ui.add_space(2.0);
}

/// Label on the left, control on the right.
fn row(ui: &mut Ui, label: &str, pal: &Pal, control: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(32.0);
        ui.label(RichText::new(label).size(13.5).color(pal.text));
        ui.with_layout(Layout::right_to_left(Align::Center), control);
    });
}

fn hint(ui: &mut Ui, text: &str, pal: &Pal) {
    ui.label(RichText::new(text).size(11.5).color(pal.sub));
}

/// iOS-style switch.
fn toggle(ui: &mut Ui, on: &mut bool, pal: &Pal) -> egui::Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(38.0, 22.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool_with_time(resp.id, *on, 0.12);
    let track = pal.border.lerp_to_gamma(pal.accent, t);
    let p = ui.painter();
    p.rect_filled(rect, 11, track);
    let x = egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, t);
    p.circle_filled(pos2(x, rect.center().y + 0.5), 8.5, pal.shadow);
    p.circle_filled(pos2(x, rect.center().y), 8.0, Color32::WHITE);
    resp
}

/// Segmented control filling `width`.
fn segmented<T: PartialEq + Copy>(
    ui: &mut Ui,
    value: &mut T,
    options: &[(&str, T)],
    width: f32,
    pal: &Pal,
) {
    let h = 28.0;
    let (rect, _) = ui.allocate_exact_size(vec2(width, h), Sense::hover());
    ui.painter().rect_filled(rect, 9, pal.strip);
    let w = (width - 4.0) / options.len() as f32;
    for (n, (label, v)) in options.iter().enumerate() {
        let r = Rect::from_min_size(
            pos2(rect.left() + 2.0 + n as f32 * w, rect.top() + 2.0),
            vec2(w, h - 4.0),
        );
        let resp = ui.interact(r, ui.scope_id().with(("seg", n, label)), Sense::click());
        let sel = *value == *v;
        if sel {
            ui.painter()
                .rect_filled(r.translate(vec2(0.0, 1.0)), 7, pal.shadow);
            ui.painter().rect_filled(r, 7, pal.surface);
        } else if resp.hovered() {
            ui.painter().rect_filled(r, 7, pal.hover);
        }
        let color = if sel { pal.text } else { pal.sub };
        ui.painter().text(
            r.center(),
            Align2::CENTER_CENTER,
            *label,
            FontId::proportional(12.5),
            color,
        );
        if resp.clicked() {
            *value = *v;
        }
    }
}

/// Thin-track slider with a visible fill and knob.
fn slider(
    ui: &mut Ui,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    width: f32,
    pal: &Pal,
) {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 22.0), Sense::click_and_drag());
    let (lo, hi) = (*range.start(), *range.end());
    let inner = rect.shrink2(vec2(9.0, 0.0));
    if let Some(p) = resp.interact_pointer_pos() {
        let t = ((p.x - inner.left()) / inner.width()).clamp(0.0, 1.0);
        *value = ((lo + t * (hi - lo)) / step).round() * step;
    }
    let t = (*value - lo) / (hi - lo);
    let y = rect.center().y;
    let x = inner.left() + t * inner.width();
    let p = ui.painter();
    p.rect_filled(
        Rect::from_min_max(pos2(inner.left(), y - 2.0), pos2(inner.right(), y + 2.0)),
        2,
        pal.border,
    );
    p.rect_filled(
        Rect::from_min_max(pos2(inner.left(), y - 2.0), pos2(x, y + 2.0)),
        2,
        pal.accent,
    );
    p.circle_filled(pos2(x, y + 0.5), 9.0, pal.shadow);
    p.circle_filled(pos2(x, y), 8.5, Color32::WHITE);
    p.circle_stroke(
        pos2(x, y),
        8.5,
        Stroke::new(
            1.5,
            if resp.hovered() || resp.dragged() {
                pal.accent
            } else {
                pal.border
            },
        ),
    );
}

fn stat_tile(ui: &mut Ui, value: String, label: &str, width: f32, pal: &Pal) {
    Frame::new()
        .fill(pal.surface)
        .corner_radius(10)
        .inner_margin(Margin::symmetric(8, 8))
        .show(ui, |ui| {
            ui.set_width(width - 16.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(value).size(16.0).strong().color(pal.text));
                ui.label(RichText::new(label).size(11.0).color(pal.sub));
            });
        });
}

fn settings_button(ui: &mut Ui, settings: &mut Settings, panel: &mut SettingsPanel, pal: &Pal) {
    let r = icon_button(ui, Icon::Gear, false, pal, 34.0).on_hover_text("Settings");
    let max_h = (ui.ctx().content_rect().height() - 70.0).max(200.0);
    egui::Popup::menu(&r)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            egui::ScrollArea::vertical()
                .max_height(max_h)
                .min_scrolled_height(max_h.min(720.0))
                .show(ui, |ui| {
                    Frame::NONE
                        .inner_margin(Margin::symmetric(6, 6))
                        .show(ui, |ui| settings_body(ui, settings, panel, pal));
                });
        });
}

fn settings_body(ui: &mut Ui, settings: &mut Settings, panel: &mut SettingsPanel, pal: &Pal) {
    const W: f32 = 312.0;
    ui.set_width(W);
    ui.spacing_mut().item_spacing.y = 4.0;
    ui.label(
        RichText::new("Settings")
            .size(16.0)
            .strong()
            .color(pal.text),
    );

    group_title(ui, "Appearance", pal);
    card(ui, pal, |ui| {
        row(ui, "Mode", pal, |ui| {
            segmented(
                ui,
                &mut settings.appearance,
                &[
                    ("Light", Appearance::Light),
                    ("Dark", Appearance::Dark),
                    ("Auto", Appearance::System),
                ],
                168.0,
                pal,
            )
        });
        let theme = settings.theme.min(theme::THEMES.len() - 1);
        row(ui, "Theme", pal, |ui| {
            ui.label(
                RichText::new(theme::THEMES[theme])
                    .size(12.5)
                    .color(pal.sub),
            );
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (n, name) in theme::THEMES.iter().enumerate() {
                let p = theme::pal(n, panel.dark);
                let (rect, resp) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::click());
                let painter = ui.painter();
                if n == theme {
                    painter.circle_stroke(rect.center(), 16.5, Stroke::new(2.0, pal.accent));
                }
                painter.circle_filled(rect.center(), 13.0, p.strip);
                painter.circle_filled(rect.center(), 8.5, p.accent);
                if resp.on_hover_text(*name).clicked() {
                    settings.theme = n;
                }
            }
        });
        if !cfg!(target_os = "macos") {
            row(ui, "System title bar", pal, |ui| {
                toggle(ui, &mut settings.system_titlebar, pal);
            });
        }
    });

    group_title(ui, "Scrolling", pal);
    card(ui, pal, |ui| {
        row(ui, "Speed", pal, |ui| {
            ui.label(
                RichText::new(format!("{:.2}×", settings.scroll_speed))
                    .size(12.5)
                    .monospace()
                    .color(pal.sub),
            );
        });
        slider(
            ui,
            &mut settings.scroll_speed,
            0.25..=3.0,
            0.05,
            ui.available_width(),
            pal,
        );
        row(ui, "Smooth scrolling", pal, |ui| {
            toggle(ui, &mut settings.smooth, pal);
        });
    });

    group_title(ui, "Files", pal);
    card(ui, pal, |ui| {
        row(ui, "Reload when the file changes", pal, |ui| {
            toggle(ui, &mut settings.auto_reload, pal);
        });
    });

    group_title(ui, "Performance", pal);
    card(ui, pal, |ui| {
        ui.label(RichText::new("Frame rate limit").size(13.5).color(pal.text));
        segmented(
            ui,
            &mut settings.max_fps,
            &[
                ("60", 60),
                ("90", 90),
                ("120", 120),
                ("144", 144),
                ("165", 165),
                ("Max", 0),
            ],
            ui.available_width(),
            pal,
        );
        hint(
            ui,
            "Lower = less CPU and power. Frames stay aligned to your monitor's refresh.",
            pal,
        );
        ui.add_space(6.0);
        row(ui, "Page cache", pal, |ui| {
            segmented(
                ui,
                &mut settings.cache_mb,
                &[("Low", 48), ("Normal", 96), ("High", 256)],
                168.0,
                pal,
            )
        });
        let flag = gpu_performance_flag();
        let mut perf = flag.as_ref().is_some_and(|f| f.exists());
        row(ui, "High-performance GPU", pal, |ui| {
            if toggle(ui, &mut perf, pal).changed() {
                if let Some(f) = &flag {
                    let _ = if perf {
                        std::fs::create_dir_all(f.parent().unwrap())
                            .and_then(|_| std::fs::write(f, b"1"))
                    } else {
                        std::fs::remove_file(f)
                    };
                }
            }
        });
        hint(
            ui,
            "Off uses the integrated GPU: less power and memory. Restart to apply.",
            pal,
        );
    });

    group_title(ui, "Usage", pal);
    panel.usage.sample();
    card(ui, pal, |ui| {
        let w = (ui.available_width() - 8.0) / 3.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let opt = |v: Option<f32>, unit: &str| {
                v.map(|v| format!("{v:.0}{unit}"))
                    .unwrap_or_else(|| "—".into())
            };
            stat_tile(ui, opt(panel.usage.cpu, "%"), "CPU", w, pal);
            stat_tile(ui, opt(panel.usage.rss_mb, " MB"), "Memory", w, pal);
            stat_tile(
                ui,
                format!("{:.0} MB", panel.gpu_bytes as f32 / 1048576.0),
                "Textures",
                w,
                pal,
            );
        });
        ui.add(
            egui::Label::new(RichText::new(panel.gpu_name).size(11.5).color(pal.sub)).truncate(),
        );
    });

    ui.add_space(8.0);
    let open_id = ui.scope_id().with("shortcuts-open");
    let mut open = ui.data(|d| d.get_temp::<bool>(open_id).unwrap_or(false));
    let r = ui.add(
        egui::Button::new(
            RichText::new(if open {
                "Hide keyboard shortcuts"
            } else {
                "Show keyboard shortcuts"
            })
            .size(12.5)
            .color(pal.accent),
        )
        .frame(false),
    );
    if r.clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_temp(open_id, open));
    }
    if open {
        card(ui, pal, |ui| {
            egui::Grid::new("keys")
                .num_columns(2)
                .spacing([12.0, 5.0])
                .show(ui, |ui| {
                    for (keys, what) in SHORTCUTS {
                        ui.label(RichText::new(*keys).monospace().size(11.5).color(pal.text));
                        ui.label(RichText::new(*what).size(12.0).color(pal.sub));
                        ui.end_row();
                    }
                });
        });
    }
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_secs(1));
}

const SHORTCUTS: &[(&str, &str)] = &[
    ("Ctrl+B", "Collapse / show contents sidebar"),
    ("Ctrl+Shift+B", "Vertical tabs, again: rail"),
    ("Ctrl+O, Ctrl+T", "Open PDF"),
    ("Ctrl+W", "Close tab"),
    ("Ctrl+Shift+T", "Reopen closed tab"),
    ("Ctrl+Tab", "Next tab (Shift: previous)"),
    ("Ctrl+F", "Find (Enter / Shift+Enter)"),
    ("Ctrl + / − / 0", "Zoom in / out / 100%"),
    ("Ctrl+] / Ctrl+[", "Rotate"),
    ("Ctrl+Z / Ctrl+Y", "Undo / redo"),
    ("Ctrl+S", "Save (Shift: save as)"),
    ("F5, Ctrl+R", "Reload from disk"),
    ("Middle-drag", "Pan"),
    ("F12", "Frame-time overlay"),
];

// -------------------------------------------------------------------- sidebar & empty state

fn contents(ui: &mut Ui, win: &mut Window, tx: &Sender<Cmd>, settings: &mut Settings, pal: &Pal) {
    ui.horizontal(|ui| {
        // exact fit: two tabs + 28px collapse button + two item gaps, so the panel never grows itself
        let w = ((ui.available_width() - 28.0 - 2.0 * ui.spacing().item_spacing.x) / 2.0).floor();
        for (label, thumbs) in [("Outline", false), ("Pages", true)] {
            if ui
                .add_sized(
                    [w, 28.0],
                    egui::Button::selectable(settings.thumbs == thumbs, label),
                )
                .clicked()
            {
                settings.thumbs = thumbs;
            }
        }
        if icon_button(ui, Icon::ChevL, false, pal, 28.0)
            .on_hover_text("Collapse (Ctrl+B)")
            .clicked()
        {
            settings.sidebar = false;
        }
    });
    ui.add_space(6.0);
    if let Some(tab) = win.tab() {
        if settings.thumbs {
            tab.thumbs_ui(ui, tx, pal);
        } else {
            tab.outline_ui(ui, pal);
        }
    }
}

fn empty_state(ui: &mut Ui, recents: &[Recent], vid: ViewportId, pal: &Pal, acts: &mut Vec<Act>) {
    let c = ui.max_rect();
    let card = Rect::from_center_size(
        pos2(c.center().x, c.top() + (c.height() * 0.42).max(220.0)),
        vec2(440.0_f32.min(c.width() - 32.0), 360.0),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(card), |ui| {
        Frame::new()
            .fill(pal.surface)
            .corner_radius(16)
            .inner_margin(28)
            .shadow(egui::Shadow {
                offset: [0, 8],
                blur: 28,
                spread: 0,
                color: pal.shadow,
            })
            .show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::hover());
                    icon(ui.painter(), r, Icon::Doc, pal.accent);
                    ui.label(RichText::new("Open a PDF").size(18.0).strong());
                    ui.label(
                        RichText::new("Or drop a file anywhere in this window.").color(pal.sub),
                    );
                    ui.add_space(12.0);
                    let b = egui::Button::new(
                        RichText::new("Open file…").color(pal.on_accent).strong(),
                    )
                    .fill(pal.accent)
                    .min_size(vec2(140.0, 38.0))
                    .corner_radius(10);
                    if ui.add(b).clicked() {
                        let p = pick_pdfs();
                        if !p.is_empty() {
                            acts.push(Act::Open(vid, p));
                        }
                    }
                });
                let recent: Vec<&Recent> =
                    recents.iter().filter(|r| r.path.exists()).take(5).collect();
                if !recent.is_empty() {
                    ui.add_space(16.0);
                    ui.label(RichText::new("Recent").size(12.0).color(pal.sub));
                    for r in recent {
                        let name = r
                            .path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let resp = ui.add(
                            egui::Button::new(RichText::new(name).size(13.0))
                                .frame(false)
                                .min_size(vec2(ui.available_width(), 30.0))
                                .truncate(),
                        );
                        if resp.on_hover_text(r.path.display().to_string()).clicked() {
                            acts.push(Act::Open(vid, vec![r.path.clone()]));
                        }
                    }
                }
            });
    });
}
