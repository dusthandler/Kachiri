//! Aspecto: colores, fuentes, iconos dibujados a mano y un par de widgets propios.

use crate::i18n::tr;
use std::sync::Arc;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, Vec2,
    pos2, vec2,
};
use eframe::egui::text::{LayoutJob, TextWrapping};
use eframe::epaint::Galley;

pub const BG: Color32 = Color32::from_gray(0x17);
pub const BG_SIDE: Color32 = Color32::from_gray(0x11);
pub const BG_BAR: Color32 = Color32::from_gray(0x0e);
pub const HOVER: Color32 = Color32::from_gray(0x22);
pub const SELECTED: Color32 = Color32::from_gray(0x2d);
pub const LINE: Color32 = Color32::from_gray(0x28);
pub const TEXT: Color32 = Color32::from_gray(0xed);
pub const DIM: Color32 = Color32::from_gray(0x9f);
pub const FAINT: Color32 = Color32::from_gray(0x67);
pub const ACCENT: Color32 = Color32::from_rgb(0xf2, 0xa5, 0x4a);
pub const DANGER: Color32 = Color32::from_rgb(0xe5, 0x6b, 0x6b);

pub fn strong() -> FontFamily {
    FontFamily::Name("strong".into())
}
pub fn font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}
pub fn font_strong(size: f32) -> FontId {
    FontId::new(size, strong())
}

pub fn setup(ctx: &egui::Context) {
    setup_fonts(ctx);
    ctx.set_theme(egui::Theme::Dark);

    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = Color32::from_gray(0x1e);
    v.window_stroke = Stroke::new(1.0, LINE);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    v.extreme_bg_color = Color32::from_gray(0x0d);
    v.faint_bg_color = HOVER;
    v.selection.bg_fill = ACCENT.linear_multiply(0.35);
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.hyperlink_color = ACCENT;
    v.override_text_color = None;
    // El tema oscuro de egui trae algunos tonos azulados por defecto: todo a gris o al acento.
    v.text_cursor.stroke = Stroke::new(2.0, TEXT);
    v.ime_composition.active_underline_stroke = Stroke::new(2.0, TEXT);
    v.ime_composition.inactive_underline_stroke = Stroke::new(2.0, DIM);
    v.widgets.noninteractive.bg_fill = Color32::from_gray(0x1b);
    v.widgets.noninteractive.weak_bg_fill = Color32::from_gray(0x1b);
    let r = CornerRadius::same(6);
    let w = &mut v.widgets;
    w.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
    w.noninteractive.fg_stroke = Stroke::new(1.0, DIM);
    for (st, bg, fg) in [
        (&mut w.inactive, Color32::from_gray(0x27), TEXT),
        (&mut w.hovered, Color32::from_gray(0x32), TEXT),
        (&mut w.active, Color32::from_gray(0x3c), TEXT),
        (&mut w.open, Color32::from_gray(0x32), TEXT),
    ] {
        st.bg_fill = bg;
        st.weak_bg_fill = bg;
        st.bg_stroke = Stroke::NONE;
        st.fg_stroke = Stroke::new(1.2, fg);
        st.corner_radius = r;
        st.expansion = 0.0;
    }
    ctx.set_visuals_of(egui::Theme::Dark, v);

    ctx.style_mut_of(egui::Theme::Dark, |s| {
        use egui::TextStyle::*;
        s.text_styles = [
            (Heading, font_strong(22.0)),
            (Body, font(14.0)),
            (Button, font(14.0)),
            (Small, font(12.0)),
            (Monospace, FontId::new(13.0, FontFamily::Monospace)),
        ]
        .into();
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(10.0, 5.0);
        s.spacing.interact_size.y = 28.0;
        s.spacing.menu_margin = egui::Margin::same(6);
        s.spacing.scroll.bar_width = 6.0;
        s.spacing.scroll.floating = true;
        s.interaction.selectable_labels = false;
    });
}

/// Usa una fuente del sistema si existe (Segoe UI en Windows; Noto Sans, DejaVu o Liberation en
/// Linux); los caracteres que falten (japonés, coreano, emojis…) los resuelve el proveedor de
/// fuentes del sistema.
///
/// La normal y la negrita salen siempre de la misma familia: se elige la primera familia que
/// tenga las dos (mezclar la normal de una con la negrita de otra canta mucho), y solo si no
/// hay ninguna completa, la primera normal que haya.
fn setup_fonts(ctx: &egui::Context) {
    const FAMILIES: &[(&str, &[&str])] = &[
        ("C:\\Windows\\Fonts\\segoeui.ttf", &["C:\\Windows\\Fonts\\seguisb.ttf", "C:\\Windows\\Fonts\\segoeuib.ttf"]),
        // Noto Sans: cada distribución la guarda en un sitio, y no todas traen la seminegrita.
        ("/usr/share/fonts/google-noto/NotoSans-Regular.ttf", &["/usr/share/fonts/google-noto/NotoSans-SemiBold.ttf", "/usr/share/fonts/google-noto/NotoSans-Bold.ttf"]),
        ("/usr/share/fonts/noto/NotoSans-Regular.ttf", &["/usr/share/fonts/noto/NotoSans-SemiBold.ttf", "/usr/share/fonts/noto/NotoSans-Bold.ttf"]),
        ("/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf", &["/usr/share/fonts/truetype/noto/NotoSans-SemiBold.ttf", "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf"]),
        ("/usr/share/fonts/TTF/NotoSans-Regular.ttf", &["/usr/share/fonts/TTF/NotoSans-SemiBold.ttf", "/usr/share/fonts/TTF/NotoSans-Bold.ttf"]),
        ("/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf", &["/usr/share/fonts/dejavu-sans-fonts/DejaVuSans-Bold.ttf"]),
        ("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", &["/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"]),
        ("/usr/share/fonts/TTF/DejaVuSans.ttf", &["/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"]),
        ("/usr/share/fonts/liberation-sans-fonts/LiberationSans-Regular.ttf", &["/usr/share/fonts/liberation-sans-fonts/LiberationSans-Bold.ttf"]),
        ("/usr/share/fonts/liberation-sans/LiberationSans-Regular.ttf", &["/usr/share/fonts/liberation-sans/LiberationSans-Bold.ttf"]),
        ("/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf", &["/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf"]),
        // Solo en peso normal (fuente variable): mejor que nada, pero sin negrita propia.
        ("/usr/share/fonts/google-noto-vf/NotoSans[wght].ttf", &[]),
    ];
    let exists = |p: &&str| std::path::Path::new(p).is_file();
    let complete = FAMILIES.iter().find(|(r, b)| exists(r) && b.iter().any(|p| exists(&p)));
    let (regular, bold) = match complete.or_else(|| FAMILIES.iter().find(|(r, _)| exists(r))) {
        Some((r, b)) => (std::fs::read(r).ok(), b.iter().find_map(|p| std::fs::read(p).ok())),
        None => (None, None),
    };

    let mut defs = egui::FontDefinitions::default();
    let base: Vec<String> = defs.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let mut prop = base.clone();
    if let Some(data) = regular {
        defs.font_data.insert("system".into(), Arc::new(egui::FontData::from_owned(data)));
        prop.insert(0, "system".into());
    }
    let mut strong_fam = prop.clone();
    if let Some(data) = bold {
        defs.font_data.insert("system-bold".into(), Arc::new(egui::FontData::from_owned(data)));
        strong_fam.insert(0, "system-bold".into());
    }
    defs.families.insert(FontFamily::Proportional, prop);
    defs.families.insert(strong(), strong_fam);
    ctx.set_fonts(defs);
}

/// Icono de la ventana: tres barras de ecualizador sobre un cuadrado redondeado.
pub fn app_icon() -> egui::IconData {
    const N: usize = 64;
    let mut rgba = vec![0u8; N * N * 4];
    let bg = [0x1d, 0x1d, 0x1d];
    let ac = [0xf2, 0xa5, 0x4a];
    let in_round_rect = |x: f32, y: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32| -> bool {
        let cx = x.clamp(x0 + r, x1 - r);
        let cy = y.clamp(y0 + r, y1 - r);
        let dx = x - cx;
        let dy = y - cy;
        x >= x0 && x <= x1 && y >= y0 && y <= y1 && dx * dx + dy * dy <= r * r
    };
    let bars = [(16.0, 30.0, 48.0), (28.0, 18.0, 48.0), (40.0, 25.0, 48.0)];
    for py in 0..N {
        for px in 0..N {
            let (mut cov_bg, mut cov_ac) = (0.0f32, 0.0f32);
            for sy in 0..4 {
                for sx in 0..4 {
                    let x = px as f32 + (sx as f32 + 0.5) / 4.0;
                    let y = py as f32 + (sy as f32 + 0.5) / 4.0;
                    if in_round_rect(x, y, 2.0, 2.0, 62.0, 62.0, 14.0) {
                        cov_bg += 1.0;
                        if bars.iter().any(|&(bx, top, bot)| in_round_rect(x, y, bx - 4.0, top, bx + 4.0, bot, 4.0)) {
                            cov_ac += 1.0;
                        }
                    }
                }
            }
            let (cov_bg, cov_ac) = (cov_bg / 16.0, cov_ac / 16.0);
            let i = (py * N + px) * 4;
            if cov_bg > 0.0 {
                let t = if cov_bg > 0.0 { cov_ac / cov_bg } else { 0.0 };
                for c in 0..3 {
                    rgba[i + c] = (bg[c] as f32 * (1.0 - t) + ac[c] as f32 * t) as u8;
                }
                rgba[i + 3] = (cov_bg * 255.0) as u8;
            }
        }
    }
    egui::IconData { rgba, width: N as u32, height: N as u32 }
}

// ---------------------------------------------------------------- texto

/// Texto en una línea, cortado con "…" si no cabe.
pub fn galley(ui: &Ui, text: &str, font: FontId, color: Color32, max_w: f32) -> Arc<Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = TextWrapping::truncate_at_width(max_w.max(1.0));
    ui.painter().layout_job(job)
}

pub fn text_at(ui: &Ui, pos: Pos2, align: Align2, text: &str, font: FontId, color: Color32, max_w: f32) -> Rect {
    let g = galley(ui, text, font, color, max_w);
    let rect = align.anchor_size(pos, g.size());
    ui.painter().galley(rect.min, g, color);
    rect
}

pub fn fmt_time(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "–:––".into();
    }
    let s = secs.round() as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

pub fn fmt_total(secs: f64) -> String {
    let m = (secs / 60.0).round() as u64;
    if m >= 60 { format!("{} h {} min", m / 60, m % 60) } else { format!("{m} min") }
}

// ---------------------------------------------------------------- iconos

#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Play,
    Pause,
    Next,
    Prev,
    Shuffle,
    Repeat,
    RepeatOne,
    Volume(u8),
    Muted,
    Plus,
    Close,
    Folder,
    Star,
    Phone,
    Sync,
    Right,
    Down,
    Cast,
    Check,
    Trash,
}

fn tri(p: &egui::Painter, pts: [Pos2; 3], c: Color32) {
    p.add(Shape::convex_polygon(pts.to_vec(), c, Stroke::NONE));
}

fn arrow_head(p: &egui::Painter, tip: Pos2, dir: Vec2, size: f32, c: Color32) {
    let d = dir.normalized();
    let n = vec2(-d.y, d.x);
    tri(p, [tip, tip - d * size + n * size * 0.75, tip - d * size - n * size * 0.75], c);
}

pub fn paint_icon(p: &egui::Painter, rect: Rect, icon: Icon, c: Color32) {
    let ctr = rect.center();
    let s = rect.width().min(rect.height());
    let sw = (s * 0.095).max(1.5);
    match icon {
        Icon::Play => tri(
            p,
            [ctr + vec2(-s * 0.26, -s * 0.34), ctr + vec2(-s * 0.26, s * 0.34), ctr + vec2(s * 0.36, 0.0)],
            c,
        ),
        Icon::Pause => {
            let w = s * 0.2;
            let h = s * 0.64;
            for dx in [-s * 0.16, s * 0.16] {
                p.rect_filled(Rect::from_center_size(ctr + vec2(dx, 0.0), vec2(w, h)), CornerRadius::same(2), c);
            }
        }
        Icon::Next | Icon::Prev => {
            let sign = if icon == Icon::Next { 1.0 } else { -1.0 };
            tri(
                p,
                [
                    ctr + vec2(-s * 0.26 * sign, -s * 0.3),
                    ctr + vec2(-s * 0.26 * sign, s * 0.3),
                    ctr + vec2(s * 0.2 * sign, 0.0),
                ],
                c,
            );
            p.rect_filled(
                Rect::from_center_size(ctr + vec2(s * 0.27 * sign, 0.0), vec2(s * 0.11, s * 0.6)),
                CornerRadius::same(1),
                c,
            );
        }
        Icon::Shuffle => {
            let l = ctr.x - s * 0.36;
            let r = ctr.x + s * 0.3;
            let t = ctr.y - s * 0.24;
            let b = ctr.y + s * 0.24;
            let st = Stroke::new(sw, c);
            p.line_segment([pos2(l, b), pos2(ctr.x - s * 0.08, b)], st);
            p.line_segment([pos2(ctr.x - s * 0.08, b), pos2(ctr.x + s * 0.12, t)], st);
            p.line_segment([pos2(ctr.x + s * 0.12, t), pos2(r, t)], st);
            p.line_segment([pos2(l, t), pos2(ctr.x - s * 0.08, t)], st);
            p.line_segment([pos2(ctr.x - s * 0.08, t), pos2(ctr.x + s * 0.12, b)], st);
            p.line_segment([pos2(ctr.x + s * 0.12, b), pos2(r, b)], st);
            arrow_head(p, pos2(r + s * 0.1, t), vec2(1.0, 0.0), s * 0.14, c);
            arrow_head(p, pos2(r + s * 0.1, b), vec2(1.0, 0.0), s * 0.14, c);
        }
        Icon::Repeat | Icon::RepeatOne => {
            // Dos "L" enfrentadas con flecha, como el icono clásico de repetir.
            let rr = Rect::from_center_size(ctr, vec2(s * 0.74, s * 0.5));
            let st = Stroke::new(sw, c);
            let rad = s * 0.12;
            let ah = s * 0.15;
            p.line_segment([pos2(rr.left(), ctr.y + s * 0.06), pos2(rr.left(), rr.top() + rad)], st);
            corner(p, pos2(rr.left() + rad, rr.top() + rad), rad, 180.0, st);
            p.line_segment([pos2(rr.left() + rad, rr.top()), pos2(rr.right() - ah * 0.5, rr.top())], st);
            arrow_head(p, pos2(rr.right() + ah * 0.45, rr.top()), vec2(1.0, 0.0), ah, c);
            p.line_segment([pos2(rr.right(), ctr.y - s * 0.06), pos2(rr.right(), rr.bottom() - rad)], st);
            corner(p, pos2(rr.right() - rad, rr.bottom() - rad), rad, 0.0, st);
            p.line_segment([pos2(rr.right() - rad, rr.bottom()), pos2(rr.left() + ah * 0.5, rr.bottom())], st);
            arrow_head(p, pos2(rr.left() - ah * 0.45, rr.bottom()), vec2(-1.0, 0.0), ah, c);
            if icon == Icon::RepeatOne {
                p.text(ctr + vec2(0.0, 0.5), Align2::CENTER_CENTER, "1", font_strong(s * 0.34), c);
            }
        }
        Icon::Volume(_) | Icon::Muted => {
            let body = Rect::from_min_size(ctr + vec2(-s * 0.38, -s * 0.1), vec2(s * 0.14, s * 0.2));
            p.rect_filled(body, CornerRadius::same(1), c);
            p.add(Shape::convex_polygon(
                vec![
                    pos2(body.right() - 0.5, body.top()),
                    pos2(body.right() + s * 0.16, ctr.y - s * 0.26),
                    pos2(body.right() + s * 0.16, ctr.y + s * 0.26),
                    pos2(body.right() - 0.5, body.bottom()),
                ],
                c,
                Stroke::NONE,
            ));
            let st = Stroke::new(sw, c);
            if let Icon::Volume(level) = icon {
                let o = pos2(body.right() + s * 0.12, ctr.y);
                for i in 0..level.min(2) {
                    let rad = s * (0.2 + 0.14 * i as f32);
                    arc(p, o, rad, -50.0, 50.0, st);
                }
            } else {
                let x = ctr.x + s * 0.2;
                let d = s * 0.12;
                p.line_segment([pos2(x - d, ctr.y - d), pos2(x + d, ctr.y + d)], st);
                p.line_segment([pos2(x - d, ctr.y + d), pos2(x + d, ctr.y - d)], st);
            }
        }
        Icon::Plus => {
            let st = Stroke::new(sw, c);
            p.line_segment([ctr + vec2(-s * 0.28, 0.0), ctr + vec2(s * 0.28, 0.0)], st);
            p.line_segment([ctr + vec2(0.0, -s * 0.28), ctr + vec2(0.0, s * 0.28)], st);
        }
        Icon::Close => {
            let st = Stroke::new(sw, c);
            let d = s * 0.22;
            p.line_segment([ctr + vec2(-d, -d), ctr + vec2(d, d)], st);
            p.line_segment([ctr + vec2(-d, d), ctr + vec2(d, -d)], st);
        }
        Icon::Star => star(p, ctr, s * 0.5, c),
        Icon::Phone => {
            let st = Stroke::new(sw, c);
            let r = Rect::from_center_size(ctr, vec2(s * 0.56, s * 0.94));
            p.rect_stroke(r, CornerRadius::same(2), st, egui::StrokeKind::Middle);
            p.line_segment([pos2(ctr.x - s * 0.09, r.bottom() - s * 0.16), pos2(ctr.x + s * 0.09, r.bottom() - s * 0.16)], st);
        }
        // Dos flechas, una en cada sentido.
        Icon::Sync => {
            let st = Stroke::new(sw, c);
            for (dy, dir) in [(-s * 0.2, 1.0), (s * 0.2, -1.0)] {
                let tip = ctr + vec2(dir * s * 0.46, dy);
                p.line_segment([ctr + vec2(-dir * s * 0.42, dy), tip - vec2(dir * s * 0.16, 0.0)], st);
                arrow_head(p, tip, vec2(dir, 0.0), s * 0.26, c);
            }
        }
        // Una pantalla con ondas en la esquina: el dibujo de siempre para emitir.
        Icon::Cast => {
            let st = Stroke::new(sw, c);
            let s = s * 0.84;
            let (l, r, t, b) = (ctr.x - s * 0.46, ctr.x + s * 0.46, ctr.y - s * 0.36, ctr.y + s * 0.38);
            p.add(Shape::line(vec![pos2(l, t + s * 0.2), pos2(l, t), pos2(r, t), pos2(r, b), pos2(ctr.x + s * 0.14, b)], st));
            let corner = pos2(l, b);
            for rad in [s * 0.2, s * 0.42] {
                let arc = (0..=10).map(|i| {
                    let a = std::f32::consts::FRAC_PI_2 * i as f32 / 10.0;
                    corner + vec2(a.sin() * rad, -a.cos() * rad)
                });
                p.add(Shape::line(arc.collect(), st));
            }
            p.circle_filled(corner + vec2(sw * 0.4, -sw * 0.4), sw * 0.85, c);
        }
        Icon::Check => {
            let st = Stroke::new(sw, c);
            p.add(Shape::line(vec![ctr + vec2(-s * 0.32, s * 0.02), ctr + vec2(-s * 0.08, s * 0.26), ctr + vec2(s * 0.34, -s * 0.24)], st));
        }
        Icon::Right | Icon::Down => {
            let st = Stroke::new(sw, c);
            let (a, b) = (s * 0.14, s * 0.28);
            let pts = if icon == Icon::Right {
                [vec2(-a, -b), vec2(a, 0.0), vec2(-a, b)]
            } else {
                [vec2(-b, -a), vec2(0.0, a), vec2(b, -a)]
            };
            p.line_segment([ctr + pts[0], ctr + pts[1]], st);
            p.line_segment([ctr + pts[1], ctr + pts[2]], st);
        }
        Icon::Trash => {
            let st = Stroke::new(sw, c);
            let lid = ctr.y - s * 0.28;
            p.line_segment([pos2(ctr.x - s * 0.36, lid), pos2(ctr.x + s * 0.36, lid)], st);
            p.add(Shape::line(
                vec![
                    pos2(ctr.x - s * 0.13, lid),
                    pos2(ctr.x - s * 0.13, lid - s * 0.13),
                    pos2(ctr.x + s * 0.13, lid - s * 0.13),
                    pos2(ctr.x + s * 0.13, lid),
                ],
                st,
            ));
            p.add(Shape::line(
                vec![
                    pos2(ctr.x - s * 0.27, lid),
                    pos2(ctr.x - s * 0.21, ctr.y + s * 0.42),
                    pos2(ctr.x + s * 0.21, ctr.y + s * 0.42),
                    pos2(ctr.x + s * 0.27, lid),
                ],
                st,
            ));
        }
        Icon::Folder => {
            let st = Stroke::new(sw, c);
            let r = Rect::from_center_size(ctr + vec2(0.0, s * 0.04), vec2(s * 0.72, s * 0.5));
            p.rect_stroke(r, CornerRadius::same(2), st, egui::StrokeKind::Middle);
            p.line_segment([pos2(r.left() + 1.0, r.top() - s * 0.08), pos2(r.left() + s * 0.26, r.top() - s * 0.08)], st);
        }
    }
}

fn arc(p: &egui::Painter, o: Pos2, r: f32, from_deg: f32, to_deg: f32, st: Stroke) {
    let n = 12;
    let pts: Vec<Pos2> = (0..=n)
        .map(|i| {
            let a = (from_deg + (to_deg - from_deg) * i as f32 / n as f32).to_radians();
            o + vec2(a.cos(), a.sin()) * r
        })
        .collect();
    p.add(Shape::line(pts, st));
}

fn corner(p: &egui::Painter, o: Pos2, r: f32, start_deg: f32, st: Stroke) {
    arc(p, o, r, start_deg, start_deg + 90.0, st);
}

/// Botón de icono sin fondo; se ilumina al pasar el ratón.
pub fn icon_button(ui: &mut Ui, size: f32, icon: Icon, active: bool, tip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    let c = if active {
        ACCENT
    } else if resp.hovered() {
        TEXT
    } else {
        DIM
    };
    if resp.hovered() {
        ui.painter().rect_filled(rect.expand(2.0), CornerRadius::same(6), HOVER);
    }
    paint_icon(ui.painter(), rect.shrink(size * 0.14), icon, c);
    if active {
        ui.painter().circle_filled(pos2(rect.center().x, rect.bottom() + 2.0), 1.8, ACCENT);
    }
    resp.on_hover_text(tip)
}

/// Marco de las ventanas que piden algo (con aire alrededor).
pub fn modal_frame(ctx: &egui::Context) -> egui::Frame {
    egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::same(20))
}

/// Botón con icono + texto, discreto. Sin texto queda como un botón redondo.
pub fn pill_button(ui: &mut Ui, icon: Icon, label: &str) -> Response {
    let font = font(13.0);
    let g = ui.painter().layout_no_wrap(label.to_owned(), font, TEXT);
    let size = if label.is_empty() { vec2(30.0, 30.0) } else { vec2(g.size().x + 40.0, 30.0) };
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let bg = if resp.is_pointer_button_down_on() {
        Color32::from_gray(0x3c)
    } else if resp.hovered() {
        Color32::from_gray(0x32)
    } else {
        Color32::from_gray(0x25)
    };
    ui.painter().rect_filled(rect, CornerRadius::same(15), bg);
    let icon_x = if label.is_empty() { rect.center().x } else { rect.left() + 18.0 };
    let ir = Rect::from_center_size(pos2(icon_x, rect.center().y), vec2(14.0, 14.0));
    paint_icon(ui.painter(), ir, icon, if resp.hovered() { ACCENT } else { DIM });
    if !label.is_empty() {
        ui.painter().galley(pos2(rect.left() + 30.0, rect.center().y - g.size().y / 2.0), g, TEXT);
    }
    resp
}

/// Una de las opciones de una ventana que pregunta: icono, nombre y qué pasa si la eliges. Toda la
/// fila se pulsa. Devuelve si se ha pulsado.
pub fn option_row(ui: &mut Ui, icon: Icon, name: &str, help: &str, color: Color32) -> bool {
    let w = ui.available_width();
    let help_g = ui.painter().layout(help.to_owned(), font(12.5), DIM, w - 60.0);
    let (r, resp) = ui.allocate_exact_size(vec2(w, 40.0 + help_g.size().y), Sense::click());
    let bg = if resp.is_pointer_button_down_on() {
        Color32::from_gray(0x3c)
    } else if resp.hovered() {
        Color32::from_gray(0x32)
    } else {
        Color32::from_gray(0x25)
    };
    ui.painter().rect_filled(r, CornerRadius::same(8), bg);
    paint_icon(ui.painter(), Rect::from_center_size(pos2(r.left() + 24.0, r.top() + 20.0), vec2(16.0, 16.0)), icon, color);
    ui.painter().text(pos2(r.left() + 46.0, r.top() + 19.0), Align2::LEFT_CENTER, name, font(14.0), color);
    ui.painter().galley(pos2(r.left() + 46.0, r.top() + 30.0), help_g, DIM);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// Barra fina tipo "progreso" que se puede arrastrar. Devuelve (respuesta, fracción si se está tocando).
/// Botón principal: el paso que toca dar (uno por pantalla como mucho).
pub fn primary_button(ui: &mut Ui, icon: Icon, label: &str) -> Response {
    let font = font_strong(14.5);
    let ink = Color32::from_gray(0x14);
    let g = ui.painter().layout_no_wrap(label.to_owned(), font, ink);
    let size = vec2(g.size().x + 62.0, 40.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let bg = if resp.is_pointer_button_down_on() {
        ACCENT.linear_multiply(0.82)
    } else if resp.hovered() {
        Color32::from_rgb(0xff, 0xb8, 0x62)
    } else {
        ACCENT
    };
    ui.painter().rect_filled(rect, CornerRadius::same(20), bg);
    let ir = Rect::from_center_size(pos2(rect.left() + 26.0, rect.center().y), vec2(15.0, 15.0));
    paint_icon(ui.painter(), ir, icon, ink);
    ui.painter().galley(pos2(rect.left() + 42.0, rect.center().y - g.size().y / 2.0), g, ink);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn bar(ui: &mut Ui, width: f32, frac: f32, preview: Option<f32>) -> (Response, Option<f32>) {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 16.0), Sense::click_and_drag());
    let hot = resp.hovered() || resp.dragged();
    let track = Rect::from_center_size(rect.center(), vec2(rect.width(), if hot { 5.0 } else { 4.0 }));
    let p = ui.painter();
    p.rect_filled(track, CornerRadius::same(3), Color32::from_gray(0x37));
    let shown = preview.unwrap_or(frac).clamp(0.0, 1.0);
    let mut fill = track;
    fill.set_width(track.width() * shown);
    p.rect_filled(fill, CornerRadius::same(3), if hot { ACCENT } else { TEXT });
    if hot {
        p.circle_filled(pos2(fill.right(), track.center().y), 6.0, TEXT);
    }
    let mut touched = None;
    if resp.dragged() || resp.clicked() || resp.drag_stopped() {
        if let Some(pos) = resp.interact_pointer_pos() {
            touched = Some(((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0));
        }
    }
    (resp, touched)
}

/// Pequeñas barras de "sonando". Estáticas a propósito: animarlas obligaría a redibujar 60 veces por segundo.
pub fn eq_bars(p: &egui::Painter, ctr: Pos2, c: Color32) {
    for (i, h) in [6.0f32, 11.0, 8.0].into_iter().enumerate() {
        let x = ctr.x - 5.0 + i as f32 * 5.0;
        p.rect_filled(
            Rect::from_min_max(pos2(x - 1.5, ctr.y + 6.0 - h), pos2(x + 1.5, ctr.y + 6.0)),
            CornerRadius::same(1),
            c,
        );
    }
}

/// Las mismas tres barras de la marca, en grande (pantalla de bienvenida).
pub fn eq_bars_big(p: &egui::Painter, ctr: Pos2, c: Color32) {
    for (i, h) in [14.0f32, 26.0, 19.0].into_iter().enumerate() {
        let x = ctr.x - 11.0 + i as f32 * 11.0;
        p.rect_filled(
            Rect::from_min_max(pos2(x - 3.5, ctr.y + 13.0 - h), pos2(x + 3.5, ctr.y + 13.0)),
            CornerRadius::same(2),
            c,
        );
    }
}

/// Etiqueta de filtro con su "×". Devuelve la respuesta del clic (quitarla).
pub fn tag_chip(ui: &mut Ui, tag: &crate::library::FilterTag) -> Response {
    use crate::library::TagField;
    let prefix = match tag.field {
        TagField::Any => "",
        TagField::Artist => tr("Artista: "),
        TagField::Album => tr("Álbum: "),
    };
    let max_w = 260.0;
    let pg = ui.painter().layout_no_wrap(prefix.to_owned(), font(12.5), DIM);
    let tg = galley(ui, &tag.text, font(12.5), TEXT, max_w);
    let w = 10.0 + pg.size().x + tg.size().x + 22.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 24.0), Sense::click());
    let hot = resp.hovered();
    ui.painter().rect_filled(rect, CornerRadius::same(12), if hot { Color32::from_gray(0x3a) } else { Color32::from_gray(0x2e) });
    ui.painter().rect_stroke(rect, CornerRadius::same(12), Stroke::new(1.0, ACCENT.linear_multiply(0.55)), egui::StrokeKind::Inside);
    let y = rect.center().y;
    ui.painter().galley(pos2(rect.left() + 10.0, y - pg.size().y / 2.0), pg.clone(), DIM);
    ui.painter().galley(pos2(rect.left() + 10.0 + pg.size().x, y - tg.size().y / 2.0), tg, TEXT);
    let cx = pos2(rect.right() - 12.0, y);
    let d = 3.5;
    let st = Stroke::new(1.4, if hot { TEXT } else { DIM });
    ui.painter().line_segment([cx + vec2(-d, -d), cx + vec2(d, d)], st);
    ui.painter().line_segment([cx + vec2(-d, d), cx + vec2(d, -d)], st);
    resp.on_hover_text(tr("Quitar este filtro"))
}

/// Estrellas de puntuación: puntuadas en claro, vacías muy tenues (sin contornos).
pub const STAR_ON: Color32 = Color32::from_gray(0xd9);
pub const STAR_OFF: Color32 = Color32::from_gray(0x3b);
/// Radio de las estrellas de las listas.
pub const STAR_R: f32 = 5.9;

/// Contorno de una estrella de puntas redondeadas (las cinco puntas y los cinco entrantes van
/// suavizados con una curva, no en pico).
fn star_points(c: Pos2, r: f32) -> Vec<Pos2> {
    let corners: Vec<Pos2> = (0..10)
        .map(|i| {
            let a = (-90.0 + 36.0 * i as f32).to_radians();
            let rr = if i % 2 == 0 { r } else { r * 0.52 };
            c + vec2(a.cos(), a.sin()) * rr
        })
        .collect();
    let mut pts = Vec::with_capacity(40);
    for i in 0..10 {
        let (prev, cur, next) = (corners[(i + 9) % 10], corners[i], corners[(i + 1) % 10]);
        // Cuánto de cada lado se come la curva: más en las puntas que en los entrantes.
        let k = if i % 2 == 0 { 0.46 } else { 0.22 };
        let (a, b) = (cur + (prev - cur) * k, cur + (next - cur) * k);
        let steps = if i % 2 == 0 { 5 } else { 3 };
        for s in 0..=steps {
            let t = s as f32 / steps as f32;
            let u = 1.0 - t;
            // Curva de Bézier cuadrática de `a` a `b` con el vértice como punto de control.
            pts.push(pos2(
                u * u * a.x + 2.0 * u * t * cur.x + t * t * b.x,
                u * u * a.y + 2.0 * u * t * cur.y + t * t * b.y,
            ));
        }
    }
    pts
}

/// Estrella rellena (se pinta, no depende de que la fuente tenga "★").
pub fn star(p: &egui::Painter, c: Pos2, r: f32, fill: Color32) {
    // Un pelín más abajo: el centro visual de una estrella queda por encima del geométrico.
    let c = c + vec2(0.0, r * 0.06);
    let pts = star_points(c, r);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(c, fill);
    for q in &pts {
        mesh.colored_vertex(*q, fill);
    }
    let n = pts.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    p.add(Shape::mesh(mesh));
    // Borde fino del mismo color: suaviza el contorno.
    p.add(Shape::closed_line(pts, Stroke::new(0.9, fill)));
}

/// Fila de 5 estrellas: `on` en `fill` y el resto en `empty` (o sin pintar si es None).
pub fn stars_row(p: &egui::Painter, first: Pos2, step: f32, r: f32, on: u8, fill: Color32, empty: Option<Color32>) {
    for i in 0..5u8 {
        let c = first + vec2(step * i as f32, 0.0);
        if i < on {
            star(p, c, r, fill);
        } else if let Some(e) = empty {
            star(p, c, r, e);
        }
    }
}

/// Elemento de menú con estrellas: [✓] ★★★☆☆ texto.
pub fn star_menu_item(ui: &mut Ui, n: u8, text: &str, checked: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(210.0, 26.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(5), Color32::from_gray(0x33));
    }
    let y = rect.center().y;
    if checked {
        let x = rect.left() + 10.0;
        p.line_segment([pos2(x - 4.0, y), pos2(x - 1.0, y + 3.5)], Stroke::new(1.6, ACCENT));
        p.line_segment([pos2(x - 1.0, y + 3.5), pos2(x + 5.0, y - 4.0)], Stroke::new(1.6, ACCENT));
    }
    let mut x = rect.left() + 26.0;
    if n > 0 {
        stars_row(p, pos2(x + 6.0, y), 14.0, STAR_R, n, STAR_ON, Some(Color32::from_gray(0x4a)));
        x += 5.0 * 14.0 + 8.0;
    }
    p.text(pos2(x, y), Align2::LEFT_CENTER, text, font(13.0), if resp.hovered() { TEXT } else { DIM });
    resp
}

/// Etiqueta del filtro de estrellas en el buscador ("★★★ o más  ×").
pub fn star_chip(ui: &mut Ui, n: u8, text: &str) -> Response {
    let tg = ui.painter().layout_no_wrap(text.to_owned(), font(12.5), TEXT);
    let stars_w = if n > 0 { n as f32 * 13.0 + 4.0 } else { 0.0 };
    let w = 10.0 + stars_w + tg.size().x + 22.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 24.0), Sense::click());
    let hot = resp.hovered();
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(12), if hot { Color32::from_gray(0x3a) } else { Color32::from_gray(0x2e) });
    p.rect_stroke(rect, CornerRadius::same(12), Stroke::new(1.0, ACCENT.linear_multiply(0.55)), egui::StrokeKind::Inside);
    let y = rect.center().y;
    for i in 0..n {
        star(p, pos2(rect.left() + 15.5 + 13.0 * i as f32, y), 5.4, STAR_ON);
    }
    p.galley(pos2(rect.left() + 10.0 + stars_w, y - tg.size().y / 2.0), tg, TEXT);
    let cx = pos2(rect.right() - 12.0, y);
    let d = 3.5;
    let st = Stroke::new(1.4, if hot { TEXT } else { DIM });
    p.line_segment([cx + vec2(-d, -d), cx + vec2(d, d)], st);
    p.line_segment([cx + vec2(-d, d), cx + vec2(d, -d)], st);
    resp.on_hover_text(tr("Quitar el filtro de estrellas"))
}

/// Puntito LED a la izquierda de una fila de la barra lateral: encendido = la lista entra en la mezcla.
pub fn led(ui: &mut Ui, row: Rect, id: egui::Id, on: bool) -> Response {
    let c = pos2(row.left() + 14.0, row.center().y);
    let hit = Rect::from_center_size(c, vec2(22.0, 26.0));
    let resp = ui.interact(hit, id, Sense::click());
    let p = ui.painter();
    if on {
        p.circle_filled(c, 7.5, ACCENT.linear_multiply(0.16));
        p.circle_filled(c, 5.0, ACCENT.linear_multiply(0.35));
        p.circle_filled(c, 3.6, ACCENT);
        p.circle_filled(c + vec2(-1.0, -1.0), 1.1, Color32::from_rgb(0xff, 0xe2, 0xb8));
    } else {
        let fill = if resp.hovered() { Color32::from_gray(0x5a) } else { Color32::from_gray(0x36) };
        p.circle_filled(c, 3.6, fill);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(if on {
        tr("Quitar de la mezcla")
    } else {
        tr("Añadir a la mezcla: las listas con el LED encendido se reproducen juntas")
    })
}
