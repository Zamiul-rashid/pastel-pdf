//! Pastel palette (light + dark) and egui style. All colors live here.

use egui::{Color32, CornerRadius, Stroke, Visuals, style::Selection};

#[derive(Clone, Copy)]
pub struct Pal {
    pub strip: Color32,
    pub surface: Color32,
    pub well: Color32,
    pub border: Color32,
    pub text: Color32,
    pub sub: Color32,
    pub hover: Color32,
    pub active: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub app: Color32,
    pub shadow: Color32,
    pub hit: Color32,
    pub cur: Color32,
    pub sel: Color32,
}

const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// Per-theme tints: [app, strip, well, active, hover, accent, border] (+ surface for dark).
struct Tint {
    light: [u32; 7],
    dark: [u32; 8],
}

/// Color themes, each with a light and a dark variant. Accents keep ≥4.5:1 contrast for button text.
pub const THEMES: [&str; 7] = [
    "Lavender", "Mint", "Peach", "Sky", "Rose", "Sand", "Graphite",
];
const TINTS: [Tint; 7] = [
    Tint {
        light: [
            0xF4F0F8, 0xEAE4F2, 0xEFEAF5, 0xEEE8FA, 0xF1ECF7, 0x6F5EC0, 0xE2DBEC,
        ],
        dark: [
            0x1C1B22, 0x17161C, 0x141318, 0x353046, 0x2E2B38, 0xB9A8EC, 0x34313F, 0x25232D,
        ],
    },
    Tint {
        light: [
            0xEFF7F3, 0xE1F0E8, 0xEAF4EE, 0xDDF2E6, 0xE9F5EF, 0x2F7A59, 0xD5E8DD,
        ],
        dark: [
            0x19201D, 0x151B18, 0x121715, 0x2C3D35, 0x28332E, 0x8FD6B4, 0x30403A, 0x222B27,
        ],
    },
    Tint {
        light: [
            0xFBF3EE, 0xF5E6DC, 0xF7ECE5, 0xFBE3D3, 0xF8EEE7, 0xA9552D, 0xEDDCD0,
        ],
        dark: [
            0x221C19, 0x1C1714, 0x181412, 0x43332A, 0x362D28, 0xF2B48F, 0x42362F, 0x2D2622,
        ],
    },
    Tint {
        light: [
            0xEFF4FA, 0xE1EAF5, 0xE9F0F8, 0xDCE8F8, 0xEBF1F9, 0x3D69A8, 0xD6E1EE,
        ],
        dark: [
            0x1A1E24, 0x15191E, 0x12151A, 0x2C3A4C, 0x2A303A, 0x9EC3F0, 0x323A46, 0x232830,
        ],
    },
    Tint {
        light: [
            0xFAF0F3, 0xF3E1E7, 0xF6E9EE, 0xF8DCE5, 0xF7ECF0, 0xA84A6C, 0xEBD6DE,
        ],
        dark: [
            0x221A1E, 0x1C1519, 0x181215, 0x45303A, 0x372B31, 0xF0A6C0, 0x42333A, 0x2D2328,
        ],
    },
    Tint {
        light: [
            0xF7F4EC, 0xEEE8D9, 0xF2EEE3, 0xEFE6CF, 0xF4F0E6, 0x85691F, 0xE4DCC8,
        ],
        dark: [
            0x201E18, 0x1A1814, 0x161411, 0x3D372A, 0x332F26, 0xE3C77E, 0x3E3A2E, 0x2A2720,
        ],
    },
    Tint {
        light: [
            0xF3F3F4, 0xE7E7EA, 0xEDEDEF, 0xE3E3E8, 0xEFEFF1, 0x5C5F6B, 0xDCDCE0,
        ],
        dark: [
            0x1C1C1F, 0x161619, 0x121214, 0x34343A, 0x2D2D31, 0xC4C6D0, 0x37373C, 0x252528,
        ],
    },
];

pub fn pal(theme: usize, dark: bool) -> Pal {
    let t = &TINTS[theme.min(TINTS.len() - 1)];
    let sel = Color32::from_rgba_premultiplied(62, 53, 100, 90);
    if dark {
        let [app, strip, well, active, hover, accent, border, surface] = t.dark.map(hex);
        Pal {
            app,
            strip,
            well,
            active,
            hover,
            accent,
            border,
            surface,
            on_accent: app,
            text: hex(0xECE9F5),
            sub: hex(0xA9A4BC),
            shadow: Color32::from_rgba_premultiplied(0, 0, 0, 90),
            hit: hex(0xFCE7A6),
            cur: hex(0xF7B267),
            sel,
        }
    } else {
        let [app, strip, well, active, hover, accent, border] = t.light.map(hex);
        Pal {
            app,
            strip,
            well,
            active,
            hover,
            accent,
            border,
            surface: hex(0xFFFFFF),
            on_accent: Color32::WHITE,
            text: hex(0x2B2838),
            sub: hex(0x5F5A70),
            shadow: Color32::from_rgba_premultiplied(30, 20, 60, 28),
            hit: hex(0xFCE7A6),
            cur: hex(0xF7B267),
            sel,
        }
    }
}

/// Highlight colors: Butter, Mint, Peach, Sky.
pub const HL: [(&str, Color32); 4] = [
    ("Butter", hex(0xFFE98A)),
    ("Mint", hex(0xB8E6CC)),
    ("Peach", hex(0xFFCDB2)),
    ("Sky", hex(0xC3D8F7)),
];
/// Pen colors.
pub const INK: [(&str, Color32); 4] = [
    ("Lavender", hex(0x8E7CD8)),
    ("Ink", hex(0x2B2838)),
    ("Coral", hex(0xE07A6F)),
    ("Teal", hex(0x3E9C8F)),
];

pub fn apply(ctx: &egui::Context, p: &Pal, dark: bool) {
    let mut v = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    v.panel_fill = p.surface;
    v.window_fill = p.surface;
    v.extreme_bg_color = p.app;
    v.faint_bg_color = p.hover;
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(10);
    v.override_text_color = Some(p.text);
    v.hyperlink_color = p.accent;
    v.selection = Selection {
        bg_fill: p.active,
        stroke: Stroke::new(1.0, p.accent),
    };
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = CornerRadius::same(8);
        w.bg_stroke = Stroke::NONE;
    }
    v.widgets.noninteractive.bg_fill = p.surface;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.sub);
    v.widgets.inactive.bg_fill = p.app;
    v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    v.widgets.inactive.fg_stroke = Stroke::new(1.5, p.sub);
    v.widgets.hovered.bg_fill = p.hover;
    v.widgets.hovered.weak_bg_fill = p.hover;
    v.widgets.hovered.fg_stroke = Stroke::new(1.5, p.text);
    v.widgets.active.bg_fill = p.active;
    v.widgets.active.weak_bg_fill = p.active;
    v.widgets.active.fg_stroke = Stroke::new(1.5, p.accent);
    v.widgets.open.weak_bg_fill = p.active;
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(6.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 6.0);
        s.interaction.selectable_labels = false;
    });
}

// ---------------------------------------------------------------- line icons (24-unit grid)

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Sidebar,
    VTabs,
    HTabs,
    Minus,
    Plus,
    Fit,
    Rotate,
    TwoPage,
    Highlight,
    Pen,
    Eraser,
    Note,
    Search,
    Save,
    Moon,
    Sun,
    Close,
    Up,
    Down,
    Doc,
    ChevL,
    ChevR,
    ChevDown,
    Undo,
    Redo,
    Gear,
    WinMin,
    WinMax,
    WinRestore,
    FitPage,
}

fn arc(cx: f32, cy: f32, r: f32, a0: f32, a1: f32) -> Vec<(f32, f32)> {
    let n = 18;
    (0..=n)
        .map(|i| {
            let a = a0 + (a1 - a0) * i as f32 / n as f32;
            (cx + r * a.cos(), cy + r * a.sin())
        })
        .collect()
}

fn rect_path(x: f32, y: f32, w: f32, h: f32) -> Vec<(f32, f32)> {
    vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h), (x, y)]
}

fn icon_paths(icon: Icon) -> Vec<Vec<(f32, f32)>> {
    use std::f32::consts::PI;
    match icon {
        Icon::Sidebar => vec![
            rect_path(3.0, 4.0, 18.0, 16.0),
            vec![(9.0, 4.0), (9.0, 20.0)],
        ],
        Icon::VTabs => vec![
            rect_path(3.0, 4.0, 18.0, 16.0),
            vec![(9.0, 4.0), (9.0, 20.0)],
            vec![(3.0, 9.0), (9.0, 9.0)],
            vec![(3.0, 13.0), (9.0, 13.0)],
        ],
        Icon::HTabs => vec![
            rect_path(3.0, 4.0, 18.0, 16.0),
            vec![(3.0, 9.0), (21.0, 9.0)],
            vec![(10.0, 4.0), (10.0, 9.0)],
        ],
        Icon::Minus => vec![vec![(5.0, 12.0), (19.0, 12.0)]],
        Icon::Plus => vec![
            vec![(5.0, 12.0), (19.0, 12.0)],
            vec![(12.0, 5.0), (12.0, 19.0)],
        ],
        Icon::Fit => vec![
            vec![(3.0, 12.0), (21.0, 12.0)],
            vec![(7.0, 8.0), (3.0, 12.0), (7.0, 16.0)],
            vec![(17.0, 8.0), (21.0, 12.0), (17.0, 16.0)],
        ],
        Icon::Rotate => {
            let a = arc(12.0, 12.0, 8.0, -0.35 * PI, 1.55 * PI);
            vec![a, vec![(15.5, 2.5), (18.5, 4.8), (15.6, 7.6)]]
        }
        Icon::TwoPage => vec![
            rect_path(3.0, 5.0, 8.0, 14.0),
            rect_path(13.0, 5.0, 8.0, 14.0),
        ],
        Icon::Highlight => vec![
            vec![
                (14.0, 4.0),
                (20.0, 10.0),
                (12.0, 18.0),
                (6.0, 12.0),
                (14.0, 4.0),
            ],
            vec![(9.0, 15.0), (6.0, 18.0), (11.0, 18.0)],
        ],
        Icon::Pen => vec![
            vec![
                (4.0, 20.0),
                (8.0, 19.0),
                (19.0, 8.0),
                (16.0, 5.0),
                (5.0, 16.0),
                (4.0, 20.0),
            ],
            vec![(14.0, 7.0), (17.0, 10.0)],
        ],
        Icon::Eraser => vec![
            vec![(7.0, 20.0), (20.0, 20.0)],
            vec![
                (4.0, 15.0),
                (13.0, 6.0),
                (19.0, 12.0),
                (12.0, 19.0),
                (8.0, 19.0),
                (4.0, 15.0),
            ],
        ],
        Icon::Note => vec![
            vec![
                (4.0, 4.0),
                (20.0, 4.0),
                (20.0, 15.0),
                (15.0, 20.0),
                (4.0, 20.0),
                (4.0, 4.0),
            ],
            vec![(8.0, 9.0), (16.0, 9.0)],
            vec![(8.0, 13.0), (13.0, 13.0)],
        ],
        Icon::Search => vec![
            arc(11.0, 11.0, 6.0, 0.0, 2.0 * PI),
            vec![(15.5, 15.5), (20.0, 20.0)],
        ],
        Icon::Save => vec![
            vec![(12.0, 4.0), (12.0, 15.0)],
            vec![(7.0, 10.0), (12.0, 15.0), (17.0, 10.0)],
            vec![(5.0, 20.0), (19.0, 20.0)],
        ],
        Icon::Moon => {
            let mut a = arc(12.0, 12.0, 8.0, -0.15 * PI, 1.35 * PI);
            a.extend(arc(15.5, 8.5, 6.2, 1.06 * PI, 0.37 * PI));
            vec![a]
        }
        Icon::Sun => {
            let mut v = vec![arc(12.0, 12.0, 4.0, 0.0, 2.0 * PI)];
            for k in 0..8 {
                let a = k as f32 * PI / 4.0;
                v.push(vec![
                    (12.0 + 7.0 * a.cos(), 12.0 + 7.0 * a.sin()),
                    (12.0 + 9.5 * a.cos(), 12.0 + 9.5 * a.sin()),
                ]);
            }
            v
        }
        Icon::Close => vec![
            vec![(6.5, 6.5), (17.5, 17.5)],
            vec![(17.5, 6.5), (6.5, 17.5)],
        ],
        Icon::Up => vec![vec![(6.0, 15.0), (12.0, 9.0), (18.0, 15.0)]],
        Icon::Down | Icon::ChevDown => vec![vec![(6.0, 9.0), (12.0, 15.0), (18.0, 9.0)]],
        Icon::Doc => vec![
            vec![
                (6.0, 3.0),
                (14.0, 3.0),
                (19.0, 8.0),
                (19.0, 21.0),
                (6.0, 21.0),
                (6.0, 3.0),
            ],
            vec![(14.0, 3.0), (14.0, 8.0), (19.0, 8.0)],
        ],
        Icon::ChevL => vec![
            vec![(14.0, 6.0), (8.0, 12.0), (14.0, 18.0)],
            vec![(19.0, 6.0), (13.0, 12.0), (19.0, 18.0)],
        ],
        Icon::ChevR => vec![
            vec![(10.0, 6.0), (16.0, 12.0), (10.0, 18.0)],
            vec![(5.0, 6.0), (11.0, 12.0), (5.0, 18.0)],
        ],
        Icon::Undo => {
            let mut a = vec![(4.0, 9.0), (14.0, 9.0)];
            a.extend(arc(14.0, 14.0, 5.0, -0.5 * PI, 0.5 * PI));
            a.push((8.0, 19.0));
            vec![a, vec![(8.0, 5.0), (4.0, 9.0), (8.0, 13.0)]]
        }
        Icon::FitPage => vec![
            rect_path(5.0, 3.0, 14.0, 18.0),
            vec![(12.0, 7.0), (12.0, 17.0)],
            vec![(9.5, 9.5), (12.0, 7.0), (14.5, 9.5)],
            vec![(9.5, 14.5), (12.0, 17.0), (14.5, 14.5)],
        ],
        Icon::WinMin => vec![vec![(6.0, 12.5), (18.0, 12.5)]],
        Icon::WinMax => vec![rect_path(6.5, 6.5, 11.0, 11.0)],
        Icon::WinRestore => vec![
            rect_path(6.0, 9.0, 9.0, 9.0),
            vec![
                (9.0, 9.0),
                (9.0, 6.0),
                (18.0, 6.0),
                (18.0, 15.0),
                (15.0, 15.0),
            ],
        ],
        Icon::Gear => {
            let mut v = vec![arc(12.0, 12.0, 3.0, 0.0, 2.0 * PI)];
            let mut ring = vec![];
            for k in 0..=48 {
                let a = k as f32 / 48.0 * 2.0 * PI;
                let r = if (k / 3) % 2 == 0 { 8.5 } else { 6.8 };
                ring.push((12.0 + r * a.cos(), 12.0 + r * a.sin()));
            }
            v.push(ring);
            v
        }
        Icon::Redo => {
            let mut a = vec![(20.0, 9.0), (10.0, 9.0)];
            a.extend(arc(10.0, 14.0, 5.0, 1.5 * PI, 0.5 * PI));
            a.push((16.0, 19.0));
            vec![a, vec![(16.0, 5.0), (20.0, 9.0), (16.0, 13.0)]]
        }
    }
}

/// Paint `icon` centered in `rect`.
pub fn icon(painter: &egui::Painter, rect: egui::Rect, icon: Icon, color: Color32) {
    let size = rect.width().min(rect.height());
    let s = size / 24.0;
    let o = rect.center() - egui::vec2(12.0, 12.0) * s;
    let stroke = Stroke::new((1.6 * s).max(1.2), color);
    for path in icon_paths(icon) {
        let pts: Vec<egui::Pos2> = path
            .into_iter()
            .map(|(x, y)| o + egui::vec2(x, y) * s)
            .collect();
        painter.line(pts, stroke);
    }
}

/// A square, borderless icon button; `active` shows the pressed pastel state.
pub fn icon_button(
    ui: &mut egui::Ui,
    ic: Icon,
    active: bool,
    p: &Pal,
    size: f32,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::click());
    let bg = if active {
        p.active
    } else if resp.hovered() {
        p.hover
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 8, bg);
    let fg = if active {
        p.accent
    } else if resp.hovered() {
        p.text
    } else {
        p.sub
    };
    icon(ui.painter(), rect.shrink(size * 0.24), ic, fg);
    resp
}
