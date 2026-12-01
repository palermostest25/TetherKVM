//! Small vector icons drawn with the egui painter. Crisp at any scale and
//! no icon font needed (keeps the binary small).

use egui::{
    epaint::StrokeKind, pos2, vec2, Color32, CornerRadius, Painter, Pos2, Rect, Response, Sense,
    Shape, Stroke, Ui, Vec2,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Keyboard,
    Clipboard,
    Mouse,
    Camera,
    Record,
    Zoom,
    Gear,
    Speaker,
    SpeakerMuted,
    SpeakerOff,
    Fullscreen,
    ExitFullscreen,
    ChevronUp,
    ChevronDown,
    Close,
    Command,
    Monitor,
}

fn p(r: Rect, x: f32, y: f32) -> Pos2 {
    pos2(r.left() + r.width() * x, r.top() + r.height() * y)
}

pub fn paint(painter: &Painter, r: Rect, icon: Icon, color: Color32) {
    let w = (r.width() / 9.0).max(1.2);
    let s = Stroke::new(w, color);
    let rr = |a: f32| CornerRadius::same((r.width() * a) as u8);
    match icon {
        Icon::Keyboard => {
            let body = Rect::from_min_max(p(r, 0.02, 0.22), p(r, 0.98, 0.80));
            painter.rect_stroke(body, rr(0.12), s, StrokeKind::Middle);
            for row in 0..2 {
                for col in 0..4 {
                    let c = p(r, 0.22 + col as f32 * 0.19, 0.40 + row as f32 * 0.17);
                    painter.circle_filled(c, w * 0.6, color);
                }
            }
            painter.line_segment([p(r, 0.30, 0.68), p(r, 0.70, 0.68)], s);
        }
        Icon::Clipboard => {
            let body = Rect::from_min_max(p(r, 0.16, 0.14), p(r, 0.84, 0.96));
            painter.rect_stroke(body, rr(0.10), s, StrokeKind::Middle);
            painter.rect_filled(
                Rect::from_min_max(p(r, 0.34, 0.04), p(r, 0.66, 0.24)),
                rr(0.05),
                color,
            );
            for y in [0.45, 0.62, 0.79] {
                painter.line_segment([p(r, 0.32, y), p(r, 0.68, y)], Stroke::new(w * 0.8, color));
            }
        }
        Icon::Mouse => {
            let body = Rect::from_min_max(p(r, 0.24, 0.04), p(r, 0.76, 0.96));
            painter.rect_stroke(body, rr(0.26), s, StrokeKind::Middle);
            painter.line_segment([p(r, 0.5, 0.06), p(r, 0.5, 0.38)], s);
            painter.line_segment([p(r, 0.26, 0.38), p(r, 0.74, 0.38)], s);
        }
        Icon::Camera => {
            let body = Rect::from_min_max(p(r, 0.04, 0.28), p(r, 0.96, 0.86));
            painter.rect_stroke(body, rr(0.10), s, StrokeKind::Middle);
            painter.add(Shape::convex_polygon(
                vec![
                    p(r, 0.32, 0.28),
                    p(r, 0.40, 0.14),
                    p(r, 0.60, 0.14),
                    p(r, 0.68, 0.28),
                ],
                color,
                Stroke::NONE,
            ));
            painter.circle_stroke(p(r, 0.5, 0.57), r.width() * 0.17, s);
        }
        Icon::Record => {
            painter.circle_filled(r.center(), r.width() * 0.34, color);
        }
        Icon::Zoom => {
            painter.circle_stroke(p(r, 0.42, 0.42), r.width() * 0.30, s);
            painter.line_segment(
                [p(r, 0.64, 0.64), p(r, 0.94, 0.94)],
                Stroke::new(w * 1.3, color),
            );
        }
        Icon::Gear => {
            let c = r.center();
            let ro = r.width() * 0.46;
            let ri = r.width() * 0.32;
            let mut pts = Vec::new();
            for i in 0..32 {
                let a = i as f32 / 32.0 * std::f32::consts::TAU;
                let tooth = (i / 2) % 2 == 0;
                let rad = if tooth { ro } else { ri };
                pts.push(c + Vec2::angled(a) * rad);
            }
            painter.add(Shape::closed_line(pts, s));
            painter.circle_stroke(c, r.width() * 0.13, s);
        }
        Icon::Speaker | Icon::SpeakerMuted | Icon::SpeakerOff => {
            let poly = vec![
                p(r, 0.06, 0.38),
                p(r, 0.26, 0.38),
                p(r, 0.50, 0.14),
                p(r, 0.50, 0.86),
                p(r, 0.26, 0.62),
                p(r, 0.06, 0.62),
            ];
            painter.add(Shape::convex_polygon(poly, color, Stroke::NONE));
            match icon {
                Icon::Speaker => {
                    for (rad, a) in [(0.20, 0.9), (0.34, 0.9)] {
                        let c = p(r, 0.5, 0.5);
                        let pts: Vec<Pos2> = (0..=8)
                            .map(|i| {
                                let t = -a + 2.0 * a * i as f32 / 8.0;
                                c + Vec2::angled(t) * r.width() * rad
                            })
                            .collect();
                        painter.add(Shape::line(pts, s));
                    }
                }
                Icon::SpeakerMuted => {
                    painter.line_segment([p(r, 0.64, 0.34), p(r, 0.94, 0.66)], s);
                    painter.line_segment([p(r, 0.94, 0.34), p(r, 0.64, 0.66)], s);
                }
                _ => {}
            }
        }
        Icon::Fullscreen | Icon::ExitFullscreen => {
            let l = 0.30;
            let corners = [
                (0.08, 0.08, 1.0, 1.0),
                (0.92, 0.08, -1.0, 1.0),
                (0.08, 0.92, 1.0, -1.0),
                (0.92, 0.92, -1.0, -1.0),
            ];
            for (x, y, dx, dy) in corners {
                let (x, y) = if icon == Icon::ExitFullscreen {
                    (x + dx * l, y + dy * l)
                } else {
                    (x, y)
                };
                let (dx, dy) = if icon == Icon::ExitFullscreen {
                    (-dx, -dy)
                } else {
                    (dx, dy)
                };
                let c = p(r, x, y);
                painter.add(Shape::line(
                    vec![
                        c + vec2(dx * l * r.width(), 0.0),
                        c,
                        c + vec2(0.0, dy * l * r.height()),
                    ],
                    s,
                ));
            }
        }
        Icon::ChevronUp => {
            painter.add(Shape::line(
                vec![p(r, 0.2, 0.66), p(r, 0.5, 0.34), p(r, 0.8, 0.66)],
                s,
            ));
        }
        Icon::ChevronDown => {
            painter.add(Shape::line(
                vec![p(r, 0.2, 0.34), p(r, 0.5, 0.66), p(r, 0.8, 0.34)],
                s,
            ));
        }
        Icon::Monitor => {
            let screen = Rect::from_min_max(p(r, 0.02, 0.08), p(r, 0.98, 0.72));
            painter.rect_stroke(screen, rr(0.10), s, StrokeKind::Middle);
            painter.line_segment([p(r, 0.5, 0.74), p(r, 0.5, 0.88)], s);
            painter.line_segment([p(r, 0.28, 0.92), p(r, 0.72, 0.92)], s);
        }
        Icon::Command => {
            // The ⌘ glyph from the bundled Inter font.
            let size = r.height() * 1.15;
            painter.text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                "⌘",
                egui::FontId::proportional(size),
                color,
            );
        }
        Icon::Close => {
            painter.line_segment([p(r, 0.2, 0.2), p(r, 0.8, 0.8)], s);
            painter.line_segment([p(r, 0.8, 0.2), p(r, 0.2, 0.8)], s);
        }
    }
}

/// A compact icon button. `color` overrides the icon colour (e.g. red record).
pub fn button(ui: &mut Ui, icon: Icon, selected: bool, color: Option<Color32>) -> Response {
    let size = vec2(28.0, ui.spacing().interact_size.y.max(22.0));
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let vis = ui.style().interact_selectable(&resp, selected);
        if selected || resp.hovered() || resp.has_focus() {
            ui.painter().rect(
                rect,
                vis.corner_radius,
                vis.weak_bg_fill,
                vis.bg_stroke,
                StrokeKind::Inside,
            );
        }
        let side = 14.0;
        let ir = Rect::from_center_size(rect.center(), Vec2::splat(side));
        paint(ui.painter(), ir, icon, color.unwrap_or(vis.fg_stroke.color));
    }
    resp
}

/// Icon button that opens a menu.
pub fn menu(ui: &mut Ui, icon: Icon, tooltip: &str, add: impl FnOnce(&mut Ui)) -> Response {
    let resp = button(ui, icon, false, None).on_hover_text(tooltip);
    egui::Popup::menu(&resp).show(|ui| add(ui));
    resp
}
