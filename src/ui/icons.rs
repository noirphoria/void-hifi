use egui::{Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, Vec2};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    SidebarDrawer,
    Library,
    Lyrics,
    Disc,
    Settings,
    ViewList,
    ViewTiles,
    ViewCompact,
    MiniPlayer,
    Fullscreen,
    FullscreenExit,
    Play,
    Pause,
    Prev,
    Next,
    Shuffle,
    Repeat,
    RepeatOne,
    VolumeHigh,
    VolumeLow,
    VolumeMute,
    HeartOutline,
    HeartFilled,
    Artist,
    Genre,
    Folder,
    FolderPlus,
    FileAudio,
    Refresh,
    Plus,
    Search,
    Close,
    Minimize,
    Maximize,
    Restore,
    Equalizer,
    Pin,
}

/// Renders crisp, soft anti-aliased minimalist vector icons independent of font glyphs.
pub fn paint_icon(painter: &Painter, center: Pos2, size: f32, icon: Icon, color: Color32) {
    let r = size * 0.5;
    let sw = (size * 0.105).clamp(1.2, 2.0);
    let stroke = Stroke::new(sw, color);

    match icon {
        Icon::SidebarDrawer => {
            let rect = Rect::from_center_size(center, Vec2::new(size * 0.88, size * 0.72));
            painter.rect_stroke(rect, CornerRadius::same(3), stroke, egui::StrokeKind::Inside);
            let split_x = rect.left() + rect.width() * 0.34;
            painter.line_segment(
                [Pos2::new(split_x, rect.top() + 1.0), Pos2::new(split_x, rect.bottom() - 1.0)],
                stroke,
            );
        }
        Icon::Library => {
            let x1 = center.x - r * 0.34;
            let x2 = center.x + r * 0.42;
            let top1 = center.y - r * 0.50;
            let top2 = center.y - r * 0.66;
            let bot1 = center.y + r * 0.42;
            let bot2 = center.y + r * 0.28;
            painter.line_segment([Pos2::new(x1, bot1), Pos2::new(x1, top1)], stroke);
            painter.line_segment([Pos2::new(x2, bot2), Pos2::new(x2, top2)], stroke);
            painter.line_segment(
                [Pos2::new(x1, top1), Pos2::new(x2, top2)],
                Stroke::new(sw * 1.3, color),
            );
            painter.circle_filled(Pos2::new(x1 - r * 0.16, bot1), r * 0.24, color);
            painter.circle_filled(Pos2::new(x2 - r * 0.16, bot2), r * 0.24, color);
        }
        Icon::Lyrics => {
            for (idx, w_frac) in [0.52_f32, 0.88, 0.64].into_iter().enumerate() {
                let y = center.y + (idx as f32 - 1.0) * r * 0.54;
                let hw = r * w_frac;
                painter.line_segment([Pos2::new(center.x - hw, y), Pos2::new(center.x + hw, y)], stroke);
            }
        }
        Icon::Disc => {
            painter.circle_stroke(center, r * 0.82, stroke);
            painter.circle_filled(center, r * 0.22, color);
        }
        Icon::Settings => {
            let inner_r = r * 0.44;
            painter.circle_stroke(center, inner_r, stroke);
            for i in 0..6 {
                let ang = (i as f32) * std::f32::consts::PI / 3.0;
                let dir = Vec2::new(ang.cos(), ang.sin());
                painter.line_segment(
                    [center + dir * (inner_r + 0.5), center + dir * (r * 0.84)],
                    Stroke::new(sw * 1.15, color),
                );
            }
        }
        Icon::ViewList => {
            for i in -1..=1 {
                let y = center.y + (i as f32) * r * 0.54;
                painter.circle_filled(Pos2::new(center.x - r * 0.66, y), r * 0.12, color);
                painter.line_segment(
                    [Pos2::new(center.x - r * 0.34, y), Pos2::new(center.x + r * 0.72, y)],
                    stroke,
                );
            }
        }
        Icon::ViewTiles => {
            let s = r * 0.66;
            for (dx, dy) in [(-0.44_f32, -0.44_f32), (0.44, -0.44), (-0.44, 0.44), (0.44, 0.44)] {
                let c = center + Vec2::new(dx * r, dy * r);
                painter.rect_stroke(
                    Rect::from_center_size(c, Vec2::splat(s)),
                    CornerRadius::same(2),
                    stroke,
                    egui::StrokeKind::Inside,
                );
            }
        }
        Icon::ViewCompact => {
            for i in 0..4 {
                let y = center.y + ((i as f32) - 1.5) * r * 0.42;
                painter.line_segment(
                    [Pos2::new(center.x - r * 0.70, y), Pos2::new(center.x + r * 0.70, y)],
                    stroke,
                );
            }
        }
        Icon::MiniPlayer => {
            // Pocket square MP3 player icon (rounded body + screen + clickwheel dot)
            let body = Rect::from_center_size(center, Vec2::new(r * 1.38, r * 1.58));
            painter.rect_stroke(body, CornerRadius::same(3), stroke, egui::StrokeKind::Inside);
            let scr = Rect::from_center_size(
                Pos2::new(center.x, center.y - r * 0.28),
                Vec2::new(r * 0.90, r * 0.56),
            );
            painter.rect_stroke(scr, CornerRadius::same(1), Stroke::new(sw * 0.85, color), egui::StrokeKind::Inside);
            painter.circle_filled(Pos2::new(center.x, center.y + r * 0.36), r * 0.20, color);
        }
        Icon::Fullscreen => {
            let d = r * 0.72;
            let arm = r * 0.36;
            for (sx, sy) in [(-1.0_f32, -1.0_f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let corner = center + Vec2::new(sx * d, sy * d);
                painter.line_segment([corner, corner + Vec2::new(-sx * arm, 0.0)], stroke);
                painter.line_segment([corner, corner + Vec2::new(0.0, -sy * arm)], stroke);
            }
        }
        Icon::FullscreenExit => {
            let d = r * 0.32;
            let arm = r * 0.38;
            for (sx, sy) in [(-1.0_f32, -1.0_f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let corner = center + Vec2::new(sx * d, sy * d);
                painter.line_segment([corner, corner + Vec2::new(sx * arm, 0.0)], stroke);
                painter.line_segment([corner, corner + Vec2::new(0.0, sy * arm)], stroke);
            }
        }
        Icon::Play => {
            let offset_x = r * 0.10;
            let pts = vec![
                Pos2::new(center.x - r * 0.42 + offset_x, center.y - r * 0.56),
                Pos2::new(center.x - r * 0.42 + offset_x, center.y + r * 0.56),
                Pos2::new(center.x + r * 0.56 + offset_x, center.y),
            ];
            painter.add(Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        Icon::Pause => {
            let bw = (r * 0.30).max(2.0);
            let bh = r * 1.08;
            let gap = r * 0.32;
            painter.rect_filled(
                Rect::from_center_size(Pos2::new(center.x - gap, center.y), Vec2::new(bw, bh)),
                CornerRadius::same(1),
                color,
            );
            painter.rect_filled(
                Rect::from_center_size(Pos2::new(center.x + gap, center.y), Vec2::new(bw, bh)),
                CornerRadius::same(1),
                color,
            );
        }
        Icon::Prev => {
            let bar_x = center.x - r * 0.52;
            painter.line_segment(
                [Pos2::new(bar_x, center.y - r * 0.52), Pos2::new(bar_x, center.y + r * 0.52)],
                Stroke::new(sw * 1.2, color),
            );
            let pts = vec![
                Pos2::new(center.x + r * 0.52, center.y - r * 0.52),
                Pos2::new(center.x + r * 0.52, center.y + r * 0.52),
                Pos2::new(center.x - r * 0.30, center.y),
            ];
            painter.add(Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        Icon::Next => {
            let bar_x = center.x + r * 0.52;
            painter.line_segment(
                [Pos2::new(bar_x, center.y - r * 0.52), Pos2::new(bar_x, center.y + r * 0.52)],
                Stroke::new(sw * 1.2, color),
            );
            let pts = vec![
                Pos2::new(center.x - r * 0.52, center.y - r * 0.52),
                Pos2::new(center.x - r * 0.52, center.y + r * 0.52),
                Pos2::new(center.x + r * 0.30, center.y),
            ];
            painter.add(Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        Icon::Shuffle => {
            let x0 = center.x - r * 0.68;
            let x1 = center.x + r * 0.62;
            let y_top = center.y - r * 0.42;
            let y_bot = center.y + r * 0.42;
            painter.add(Shape::line(
                vec![
                    Pos2::new(x0, y_top),
                    Pos2::new(center.x - r * 0.15, y_top),
                    Pos2::new(center.x + r * 0.18, y_bot),
                    Pos2::new(x1, y_bot),
                ],
                stroke,
            ));
            painter.add(Shape::line(
                vec![
                    Pos2::new(x0, y_bot),
                    Pos2::new(center.x - r * 0.15, y_bot),
                    Pos2::new(center.x + r * 0.18, y_top),
                    Pos2::new(x1, y_top),
                ],
                stroke,
            ));
            for ay in [y_top, y_bot] {
                painter.line_segment([Pos2::new(x1 - r * 0.22, ay - r * 0.20), Pos2::new(x1, ay)], stroke);
                painter.line_segment([Pos2::new(x1 - r * 0.22, ay + r * 0.20), Pos2::new(x1, ay)], stroke);
            }
        }
        Icon::Repeat | Icon::RepeatOne => {
            let rect = Rect::from_center_size(center, Vec2::new(size * 0.84, size * 0.56));
            painter.rect_stroke(rect, CornerRadius::same(4), stroke, egui::StrokeKind::Inside);
            let tip = Pos2::new(rect.right() - r * 0.15, rect.top());
            painter.line_segment([tip + Vec2::new(-r * 0.22, -r * 0.18), tip], stroke);
            painter.line_segment([tip + Vec2::new(-r * 0.22, r * 0.18), tip], stroke);
            if icon == Icon::RepeatOne {
                painter.line_segment(
                    [Pos2::new(center.x, center.y - r * 0.22), Pos2::new(center.x, center.y + r * 0.22)],
                    Stroke::new(sw * 1.15, color),
                );
            }
        }
        Icon::VolumeHigh | Icon::VolumeLow | Icon::VolumeMute => {
            let spk = vec![
                Pos2::new(center.x - r * 0.62, center.y - r * 0.24),
                Pos2::new(center.x - r * 0.30, center.y - r * 0.24),
                Pos2::new(center.x + r * 0.05, center.y - r * 0.56),
                Pos2::new(center.x + r * 0.05, center.y + r * 0.56),
                Pos2::new(center.x - r * 0.30, center.y + r * 0.24),
                Pos2::new(center.x - r * 0.62, center.y + r * 0.24),
            ];
            painter.add(Shape::convex_polygon(spk, color, Stroke::NONE));
            if icon == Icon::VolumeMute {
                let x0 = center.x + r * 0.26;
                let x1 = center.x + r * 0.68;
                painter.line_segment([Pos2::new(x0, center.y - r * 0.28), Pos2::new(x1, center.y + r * 0.28)], stroke);
                painter.line_segment([Pos2::new(x0, center.y + r * 0.28), Pos2::new(x1, center.y - r * 0.28)], stroke);
            } else {
                painter.line_segment(
                    [Pos2::new(center.x + r * 0.32, center.y - r * 0.28), Pos2::new(center.x + r * 0.32, center.y + r * 0.28)],
                    stroke,
                );
                if icon == Icon::VolumeHigh {
                    painter.line_segment(
                        [Pos2::new(center.x + r * 0.58, center.y - r * 0.48), Pos2::new(center.x + r * 0.58, center.y + r * 0.48)],
                        stroke,
                    );
                }
            }
        }
        Icon::HeartOutline | Icon::HeartFilled => {
            let mut pts = Vec::with_capacity(24);
            for i in 0..24 {
                let t = (i as f32 / 24.0) * std::f32::consts::TAU;
                let hx = 16.0 * t.sin().powi(3);
                let hy = -(13.0 * t.cos() - 5.0 * (2.0 * t).cos() - 2.0 * (3.0 * t).cos() - (4.0 * t).cos());
                pts.push(Pos2::new(center.x + hx * (r / 19.0), center.y + hy * (r / 19.0)));
            }
            if icon == Icon::HeartFilled {
                painter.add(Shape::convex_polygon(pts, color, Stroke::NONE));
            } else {
                pts.push(pts[0]);
                painter.add(Shape::line(pts, stroke));
            }
        }
        Icon::Artist => {
            painter.circle_stroke(Pos2::new(center.x, center.y - r * 0.28), r * 0.32, stroke);
            painter.add(Shape::line(
                vec![
                    Pos2::new(center.x - r * 0.62, center.y + r * 0.66),
                    Pos2::new(center.x - r * 0.38, center.y + r * 0.22),
                    Pos2::new(center.x + r * 0.38, center.y + r * 0.22),
                    Pos2::new(center.x + r * 0.62, center.y + r * 0.66),
                ],
                stroke,
            ));
        }
        Icon::Genre => {
            let s = r * 0.36;
            for (dx, dy) in [(-0.42_f32, -0.42_f32), (0.42, -0.42), (-0.42, 0.42), (0.42, 0.42)] {
                let c = center + Vec2::new(dx * r, dy * r);
                painter.rect_stroke(
                    Rect::from_center_size(c, Vec2::splat(s * 1.6)),
                    CornerRadius::same(2),
                    stroke,
                    egui::StrokeKind::Inside,
                );
            }
        }
        Icon::Folder | Icon::FolderPlus => {
            let w = r * 1.56;
            let h = r * 1.12;
            let body = Rect::from_center_size(center + Vec2::new(0.0, r * 0.10), Vec2::new(w, h));
            painter.rect_stroke(body, CornerRadius::same(3), stroke, egui::StrokeKind::Inside);
            painter.line_segment(
                [Pos2::new(body.left() + 2.0, body.top() - r * 0.22), Pos2::new(body.left() + w * 0.42, body.top() - r * 0.22)],
                Stroke::new(sw * 1.2, color),
            );
            if icon == Icon::FolderPlus {
                let pc = body.center();
                painter.line_segment([pc - Vec2::new(r * 0.26, 0.0), pc + Vec2::new(r * 0.26, 0.0)], stroke);
                painter.line_segment([pc - Vec2::new(0.0, r * 0.26), pc + Vec2::new(0.0, r * 0.26)], stroke);
            }
        }
        Icon::FileAudio => {
            let rect = Rect::from_center_size(center, Vec2::new(r * 1.28, r * 1.56));
            painter.rect_stroke(rect, CornerRadius::same(3), stroke, egui::StrokeKind::Inside);
            painter.circle_filled(center + Vec2::new(-r * 0.10, r * 0.22), r * 0.18, color);
            painter.line_segment(
                [center + Vec2::new(r * 0.06, r * 0.22), center + Vec2::new(r * 0.06, -r * 0.32)],
                stroke,
            );
        }
        Icon::Refresh => {
            let mut arc_pts = Vec::with_capacity(16);
            for i in 0..15 {
                let ang = -0.6 + (i as f32 / 14.0) * 4.8;
                arc_pts.push(center + Vec2::new(ang.cos(), ang.sin()) * (r * 0.72));
            }
            if let Some(&tip) = arc_pts.last() {
                painter.add(Shape::line(arc_pts, stroke));
                painter.line_segment([tip, tip + Vec2::new(-r * 0.30, -r * 0.12)], stroke);
                painter.line_segment([tip, tip + Vec2::new(r * 0.08, -r * 0.32)], stroke);
            }
        }
        Icon::Plus => {
            painter.line_segment([center - Vec2::new(r * 0.56, 0.0), center + Vec2::new(r * 0.56, 0.0)], stroke);
            painter.line_segment([center - Vec2::new(0.0, r * 0.56), center + Vec2::new(0.0, r * 0.56)], stroke);
        }
        Icon::Search => {
            let c = center - Vec2::new(r * 0.14, r * 0.14);
            painter.circle_stroke(c, r * 0.52, stroke);
            painter.line_segment([c + Vec2::splat(r * 0.38), center + Vec2::splat(r * 0.66)], stroke);
        }
        Icon::Close => {
            let d = r * 0.50;
            painter.line_segment([center - Vec2::splat(d), center + Vec2::splat(d)], stroke);
            painter.line_segment(
                [Pos2::new(center.x - d, center.y + d), Pos2::new(center.x + d, center.y - d)],
                stroke,
            );
        }
        Icon::Minimize => {
            painter.line_segment(
                [Pos2::new(center.x - r * 0.52, center.y), Pos2::new(center.x + r * 0.52, center.y)],
                stroke,
            );
        }
        Icon::Maximize => {
            let rect = Rect::from_center_size(center, Vec2::splat(r * 0.98));
            painter.rect_stroke(rect, CornerRadius::same(2), stroke, egui::StrokeKind::Inside);
        }
        Icon::Restore => {
            let back = Rect::from_center_size(center + Vec2::new(r * 0.14, -r * 0.14), Vec2::splat(r * 0.80));
            let front = Rect::from_center_size(center + Vec2::new(-r * 0.14, r * 0.14), Vec2::splat(r * 0.80));
            painter.rect_stroke(back, CornerRadius::same(2), stroke, egui::StrokeKind::Inside);
            painter.rect_filled(front, CornerRadius::same(2), Color32::from_rgb(12, 12, 14));
            painter.rect_stroke(front, CornerRadius::same(2), stroke, egui::StrokeKind::Inside);
        }
        Icon::Equalizer => {
            // 3 vertical faders with staggered rounded knobs
            for (i, knob) in [0.30_f32, -0.38, 0.10].into_iter().enumerate() {
                let x = center.x + (i as f32 - 1.0) * r * 0.62;
                painter.line_segment(
                    [Pos2::new(x, center.y - r * 0.78), Pos2::new(x, center.y + r * 0.78)],
                    Stroke::new(sw * 0.85, color),
                );
                let ky = center.y + knob * r;
                painter.rect_filled(
                    Rect::from_center_size(Pos2::new(x, ky), Vec2::new(r * 0.46, r * 0.30)),
                    CornerRadius::same(2),
                    color,
                );
            }
        }
        Icon::Pin => {
            // Crisp minimalist thumbtack / pin icon
            let head_w = r * 0.84;
            painter.line_segment(
                [
                    Pos2::new(center.x - head_w * 0.5, center.y - r * 0.62),
                    Pos2::new(center.x + head_w * 0.5, center.y - r * 0.62),
                ],
                Stroke::new(sw * 1.15, color),
            );
            let body = vec![
                Pos2::new(center.x - r * 0.30, center.y - r * 0.60),
                Pos2::new(center.x + r * 0.30, center.y - r * 0.60),
                Pos2::new(center.x + r * 0.50, center.y + r * 0.08),
                Pos2::new(center.x - r * 0.50, center.y + r * 0.08),
            ];
            painter.add(Shape::convex_polygon(body, color, Stroke::NONE));
            painter.line_segment(
                [Pos2::new(center.x, center.y + r * 0.08), Pos2::new(center.x, center.y + r * 0.78)],
                Stroke::new(sw * 1.1, color),
            );
        }
    }
}
